//! 普通接口:只在本机(127.0.0.1)监听的 HTTP + JSON,`/mcp` 是给 AI 客户端的。
//!
//! 除了用法说明(`GET /api`),每个请求都要带令牌(`Authorization: Bearer …`)。网页上的脚本连不进来:来自网页的请求带着
//! `Origin`,用别的域名指到本机的请求 `Host` 不对,都不理。
//!
//! 地址和令牌写在数据目录的 `api.json`,这样换了端口也找得到。

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tiny_http::{Header, Method, Request, Response};

use super::mcp;
use super::ops::Fail;

const FILE: &str = "api.json";
/// 请求内容最多多少字节
const MAX_BODY: u64 = 1024 * 1024;
/// 同时处理几个请求
const WORKERS: usize = 4;
/// 端口被别的程序占了时,往后再试几个
const TRIES: u16 = 10;

/// 真正去做:操作的名字和参数
pub type Caller = Arc<dyn Fn(&str, Value) -> Result<Value, Fail> + Send + Sync>;

/// 运行中的接口,丢掉就停
pub struct Server {
    http: Arc<tiny_http::Server>,
    addr: SocketAddr,
    token: Arc<Mutex<String>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        for _ in 0..WORKERS {
            self.http.unblock();
        }
    }
}

impl Server {
    /// `port` 是 0 时由系统挑一个
    pub fn start(port: u16, token: String, call: Caller) -> Result<Server, String> {
        let http = Arc::new(listen(port)?);
        let addr = http.server_addr().to_ip().ok_or("接口没有地址")?;
        let token = Arc::new(Mutex::new(token));
        for i in 0..WORKERS {
            let (http, token, call) = (http.clone(), token.clone(), call.clone());
            let work = move || {
                while let Ok(req) = http.recv() {
                    let now = token.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    answer(req, addr.port(), &now, &*call);
                }
            };
            std::thread::Builder::new().name(format!("api-{i}")).spawn(work).map_err(|e| format!("接口没能启动：{e}"))?;
        }
        Ok(Server { http, addr, token })
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    pub fn set_token(&self, token: String) {
        *self.token.lock().unwrap_or_else(|e| e.into_inner()) = token;
    }
}

fn listen(port: u16) -> Result<tiny_http::Server, String> {
    let mut last = String::new();
    // 刚关掉又打开时,原来的端口要过一小会儿才空出来
    for (p, wait) in [(port, 0), (port, 60), (port, 60)].into_iter().chain((1..TRIES).filter(|_| port != 0).map(|i| (port.saturating_add(i), 0))) {
        std::thread::sleep(Duration::from_millis(wait));
        match tiny_http::Server::http((Ipv4Addr::LOCALHOST, p)) {
            Ok(s) => return Ok(s),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("接口没能启动，端口 {port} 用不了：{last}"))
}

// ---------------------------------------------------------------- api.json

/// 上次的令牌
pub fn saved_token(dir: &Path) -> Option<String> {
    let t = read(dir)?["token"].as_str()?.to_string();
    (t.len() >= 32 && t.bytes().all(|b| b.is_ascii_alphanumeric())).then_some(t)
}

fn read(dir: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(dir.join(FILE)).ok()?).ok()
}

/// `url` 是 `None`:接口关着
pub fn save(dir: &Path, url: Option<&str>, token: &str) -> Result<(), String> {
    let text = json!({ "url": url, "token": token }).to_string();
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, dir.join(FILE))).map_err(|e| format!("{FILE} 没能保存：{e}"))
}

/// 转给正在运行的轻语清单(MCP 的标准输入输出方式用)
pub fn forward(dir: &Path, name: &str, args: &Value) -> Result<Value, Fail> {
    let off = || Fail::Inner("轻语清单的接口没有打开。请用户在轻语清单的 设置 · 接口 里打开“允许 AI 和程序操作清单”".into());
    let gone = |_| Fail::Inner("连不上轻语清单，它可能没有在运行。请用户先打开它".into());
    let file = read(dir).ok_or_else(off)?;
    let (Some(url), Some(token)) = (file["url"].as_str(), file["token"].as_str()) else { return Err(off()) };
    let addr: SocketAddr = url.trim_start_matches("http://").parse().map_err(|_| off())?;
    if !addr.ip().is_loopback() {
        return Err(off());
    }
    let mut tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(gone)?;
    let lost = |e: std::io::Error| Fail::Inner(format!("和轻语清单的连接断了（{e}），不知道这次有没有写成，请先查一下"));
    tcp.set_read_timeout(Some(Duration::from_secs(60))).map_err(lost)?;
    let body = args.to_string();
    let head = format!(
        "POST /api/call/{name} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    tcp.write_all(head.as_bytes()).and_then(|_| tcp.write_all(body.as_bytes())).map_err(lost)?;
    let mut raw = Vec::new();
    tcp.read_to_end(&mut raw).map_err(lost)?;
    let odd = || Fail::Inner("轻语清单的回答看不懂".into());
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(odd)?;
    let status: u16 = std::str::from_utf8(&raw[..at]).ok().and_then(|h| h.split(' ').nth(1)?.parse().ok()).ok_or_else(odd)?;
    let v: Value = serde_json::from_slice(&raw[at + 4..]).map_err(|_| odd())?;
    if status < 300 {
        return Ok(v);
    }
    let text = v["error"]["message"].as_str().unwrap_or("轻语清单没有说原因").to_string();
    Err(match status {
        400 => Fail::Bad(text),
        404 => Fail::Missing(text),
        409 => Fail::Conflict(text),
        _ => Fail::Inner(text),
    })
}

// ---------------------------------------------------------------- 请求

struct Reply {
    status: u16,
    body: Option<Value>,
    header: Option<(&'static str, &'static str)>,
}

fn reply(status: u16, body: Value) -> Reply {
    Reply { status, body: Some(body), header: None }
}

fn refuse(status: u16, code: &str, text: &str) -> Reply {
    reply(status, json!({ "error": { "code": code, "message": text } }))
}

fn header(req: &Request, name: &'static str) -> Option<String> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string())
}

/// 比较所用的时间和内容无关
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |x, (a, b)| x | (a ^ b)) == 0
}

fn answer(mut req: Request, port: u16, token: &str, call: &dyn Fn(&str, Value) -> Result<Value, Fail>) {
    let r = decide(&mut req, port, token, call);
    let text = r.body.map(|b| b.to_string()).unwrap_or_default();
    // 长度总是写明,不分块
    let mut out = Response::from_string(text).with_status_code(r.status).with_chunked_threshold(usize::MAX);
    let headers = [("Content-Type", "application/json; charset=utf-8"), ("Cache-Control", "no-store"), ("X-Content-Type-Options", "nosniff")];
    for (k, v) in headers.into_iter().chain(r.header) {
        if let Ok(h) = Header::from_bytes(k, v) {
            out.add_header(h);
        }
    }
    let _ = req.respond(out);
}

fn decide(req: &mut Request, port: u16, token: &str, call: &dyn Fn(&str, Value) -> Result<Value, Fail>) -> Reply {
    let local = |s: &str| s == format!("127.0.0.1:{port}") || s == format!("localhost:{port}");
    if !header(req, "Host").is_some_and(|h| local(&h)) {
        return refuse(403, "forbidden", "只能用 127.0.0.1 或 localhost 访问");
    }
    if header(req, "Origin").is_some_and(|o| !o.strip_prefix("http://").is_some_and(local)) {
        return refuse(403, "forbidden", "不接受来自网页的请求");
    }
    // 用法说明里没有用户的数据,在浏览器里也能打开看
    if *req.method() == Method::Get && req.url() == "/api" {
        return reply(200, help());
    }
    let given = header(req, "Authorization").unwrap_or_default();
    if !given.split_once(' ').is_some_and(|(k, t)| k.eq_ignore_ascii_case("bearer") && same(t.trim(), token)) {
        let mut r = refuse(401, "unauthorized", "缺少令牌，或者令牌不对。在轻语清单的 设置 · 接口 里复制，放进请求头 Authorization: Bearer 令牌");
        r.header = Some(("WWW-Authenticate", "Bearer"));
        return r;
    }
    let mut raw = Vec::new();
    match req.as_reader().take(MAX_BODY + 1).read_to_end(&mut raw) {
        Err(_) => return refuse(400, "bad_request", "请求内容没有收全"),
        Ok(n) if n as u64 > MAX_BODY => return refuse(413, "too_large", "请求内容太大，最多 1 MB"),
        Ok(_) => {}
    }
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    if path == "/mcp" {
        return mcp_reply(req, &raw, call);
    }
    let parts: Vec<String> = path.split('/').filter(|s| !s.is_empty()).map(decode).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let (op, extra) = match route(req.method(), &parts) {
        Route::Op(op, extra) => (op, extra),
        Route::Help => return reply(200, help()),
        Route::Method(allow) => {
            let mut r = refuse(405, "method_not_allowed", &format!("这个地址只支持 {allow}"));
            r.header = Some(("Allow", allow));
            return r;
        }
        Route::None => return refuse(404, "not_found", "没有这个地址。GET /api 列出全部地址"),
    };
    let mut args = Map::new();
    for (k, v) in query.split('&').filter(|s| !s.is_empty()).map(|kv| kv.split_once('=').unwrap_or((kv, ""))) {
        args.insert(decode(k), decode(v).into());
    }
    if !raw.iter().all(u8::is_ascii_whitespace) {
        match serde_json::from_slice(&raw) {
            Ok(Value::Object(m)) => args.extend(m),
            _ => return refuse(400, "bad_request", "请求内容应该是一个 JSON 对象"),
        }
    }
    args.extend(extra.into_iter().map(|(k, v)| (k.to_string(), Value::from(v))));
    match call(op, args.into()) {
        Ok(v) => reply(if op.starts_with("create") || op == "add_step" { 201 } else { 200 }, v),
        Err(e) => {
            let (status, code, text) = e.parts();
            refuse(status, code, text)
        }
    }
}

fn mcp_reply(req: &Request, raw: &[u8], call: mcp::Call) -> Reply {
    if *req.method() != Method::Post {
        let mut r = refuse(405, "method_not_allowed", "这个地址只支持 POST");
        r.header = Some(("Allow", "POST"));
        return r;
    }
    let Ok(msg) = serde_json::from_slice(raw) else {
        return reply(400, json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "不是合法的 JSON" } }));
    };
    let headers = mcp::Headers { version: header(req, "MCP-Protocol-Version"), method: header(req, "Mcp-Method"), name: header(req, "Mcp-Name") };
    let (status, body) = mcp::handle(&msg, Some(&headers), call);
    Reply { status, body, header: None }
}

enum Route<'a> {
    Op(&'a str, Vec<(&'static str, &'a str)>),
    Help,
    /// 有这个地址,但不支持这个方法
    Method(&'static str),
    None,
}

/// 说明里列的也是这一份
const ROUTES: [(&str, &str, &str, &str); 19] = [
    ("GET", "/api/lists", "list_lists", "全部清单和文件夹，以及现在的时间"),
    ("POST", "/api/lists", "create_list", "新建清单：name，可选 emoji、folder"),
    ("GET", "/api/lists/{id}", "get_list", "一个清单"),
    ("PATCH", "/api/lists/{id}", "update_list", "改清单：name、emoji、folder"),
    ("DELETE", "/api/lists/{id}", "delete_list", "删除清单和里面的任务"),
    ("POST", "/api/folders", "create_folder", "新建文件夹：name"),
    ("PATCH", "/api/folders/{id}", "update_folder", "改文件夹：name"),
    ("DELETE", "/api/folders/{id}", "delete_folder", "删除文件夹，里面的清单回到最外层"),
    ("GET", "/api/tasks", "find_tasks", "查找任务：q、list、due_from、due_to、star、done（false、true、any）、limit、offset"),
    ("POST", "/api/tasks", "create_task", "添加任务：title，可选 list、note、due、time、repeat、remind、star、steps、ordered"),
    ("GET", "/api/tasks/{id}", "get_task", "一个任务的全部内容"),
    ("PATCH", "/api/tasks/{id}", "update_task", "改任务：title、list、note、due、time、repeat、remind、star、done、ordered"),
    ("DELETE", "/api/tasks/{id}", "delete_task", "删除任务"),
    ("POST", "/api/tasks/{task}/steps", "add_step", "添加子任务：title"),
    ("PATCH", "/api/steps/{id}", "update_step", "改子任务：title、done"),
    ("DELETE", "/api/steps/{id}", "delete_step", "删除子任务"),
    ("POST", "/api/restore/{id}", "restore", "恢复删掉的清单、文件夹、任务或子任务"),
    ("POST", "/api/call/{op}", "", "按名字调用，参数全放在内容里（MCP 的工具就是这些名字）"),
    ("POST", "/mcp", "", "MCP（Streamable HTTP）"),
];

fn help() -> Value {
    json!({
        "name": "轻语清单",
        "version": env!("CARGO_PKG_VERSION"),
        "routes": ROUTES.iter().map(|(method, path, _, about)| json!({ "method": method, "path": path, "about": about })).collect::<Vec<_>>(),
    })
}

fn route<'a>(method: &Method, parts: &[&'a str]) -> Route<'a> {
    let get = *method == Method::Get;
    match parts {
        ["api"] if get => return Route::Help,
        ["api"] => return Route::Method("GET"),
        ["api", "call", op] if *method == Method::Post => return Route::Op(op, vec![]),
        _ => {}
    }
    let mut allow = Vec::new();
    for (m, path, op, _) in ROUTES {
        let want: Vec<&'static str> = path.split('/').filter(|s| !s.is_empty()).collect();
        if want.len() != parts.len() || !want.iter().zip(parts).all(|(w, p)| w.starts_with('{') || w == p) {
            continue;
        }
        if method.as_str() == m && !op.is_empty() {
            let extra = want.iter().zip(parts).filter(|(w, _)| w.starts_with('{')).map(|(w, p)| (w.trim_matches(['{', '}']), *p)).collect();
            return Route::Op(op, extra);
        }
        allow.push(m);
    }
    match allow[..] {
        [] => Route::None,
        ["GET", "POST"] => Route::Method("GET, POST"),
        ["GET", "PATCH", "DELETE"] => Route::Method("GET, PATCH, DELETE"),
        ["PATCH", "DELETE"] => Route::Method("PATCH, DELETE"),
        _ => Route::Method("POST"),
    }
}

/// 网址里的 `%E6%9D…` 和 `+`
fn decode(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let hex = |i: usize| s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (b[i], hex(i)) {
            (b'%', Some(x)) => {
                out.push(x);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
