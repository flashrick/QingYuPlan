//! 操作的规则,和真的从网络上连进来的样子。

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

use chrono::{Local, NaiveDateTime, NaiveTime};
use gpui_kit::TestAppContext;
use search::Index;
use serde_json::{Value, json};

use super::ops::{self, At, Fail};
use super::{http, mcp};
use crate::db::Db;
use crate::tests::Ui;
use crate::window::Tab;

struct Api {
    db: Db,
    index: Index,
    now: NaiveDateTime,
}

impl Api {
    fn new() -> Api {
        let now = NaiveDateTime::parse_from_str("2026-12-30T10:00", "%Y-%m-%dT%H:%M").unwrap();
        Api { db: Db::memory(), index: Index::default(), now }
    }

    fn call(&mut self, name: &str, args: Value) -> Result<Value, Fail> {
        let at = At { now: self.now, ms: self.now.and_local_timezone(Local).unwrap().timestamp_millis(), all_day: NaiveTime::from_hms_opt(9, 0, 0).unwrap() };
        self.index.update(&self.db.model_at(at.now, at.all_day).unwrap());
        ops::call(&self.db, at, &self.index, name, args).map(|r| r.0)
    }

    fn ok(&mut self, name: &str, args: Value) -> Value {
        self.call(name, args).unwrap_or_else(|e| panic!("{name}: {e:?}"))
    }

    fn id(&mut self, name: &str, args: Value) -> Value {
        self.ok(name, args)["id"].clone()
    }

    fn status(&mut self, name: &str, args: Value) -> u16 {
        self.call(name, args).unwrap_err().parts().0
    }

    fn titles(&mut self, args: Value) -> Vec<String> {
        self.ok("find_tasks", args)["tasks"].as_array().unwrap().iter().map(|t| t["title"].as_str().unwrap().to_string()).collect()
    }
}

#[test]
fn lists_and_folders() {
    let mut a = Api::new();
    let work = a.id("create_folder", json!({ "name": "工作" }));
    let l = a.ok("create_list", json!({ "name": " 读书  笔记 ", "emoji": "📚", "folder": "工作" }));
    assert_eq!((&l["name"], &l["emoji"], &l["folder"], &l["open"]), (&json!("读书 笔记"), &json!("📚"), &work, &json!(0)));
    let id = l["id"].clone();
    // 只改给出的
    let l = a.ok("update_list", json!({ "id": id, "name": "读书" }));
    assert_eq!((&l["name"], &l["emoji"], &l["folder"]), (&json!("读书"), &json!("📚"), &work));
    let l = a.ok("update_list", json!({ "id": id, "emoji": null, "folder": null }));
    assert_eq!((&l["emoji"], &l["folder"]), (&json!(""), &Value::Null));
    a.ok("update_list", json!({ "id": id, "folder": work }));
    a.ok("update_folder", json!({ "id": work, "name": "公司" }));
    // 删文件夹,清单还在;恢复后又在里面
    a.ok("delete_folder", json!({ "id": work }));
    assert_eq!(a.ok("get_list", json!({ "id": id }))["folder"], Value::Null);
    a.ok("restore", json!({ "id": work }));
    let all = a.ok("list_lists", json!({}));
    assert_eq!((&all["now"], &all["weekday"], &all["folders"]), (&json!("2026-12-30T10:00"), &json!("周三"), &json!([{ "id": work, "name": "公司" }])));
    assert_eq!(all["lists"].as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap()).collect::<Vec<_>>(), ["收集箱", "读书"]);
    assert_eq!(all["lists"][1]["folder"], work);
    // 不行的
    for (name, args, code) in [
        ("delete_list", json!({ "id": "inbox" }), 409),
        ("update_list", json!({ "id": "inbox", "name": "x" }), 409),
        ("delete_list", json!({ "id": "没有" }), 404),
        ("create_list", json!({ "name": "  " }), 400),
        ("create_list", json!({}), 400),
        ("create_list", json!({ "name": "字".repeat(1001) }), 400),
        ("create_list", json!({ "name": "x", "emoji": "不是头像" }), 400),
        ("create_list", json!({ "name": "x", "folder": "没有" }), 404),
        ("create_list", json!({ "name": "x", "colour": "red" }), 400),
        ("create_list", json!([1]), 400),
        ("drop_all", json!({}), 404),
    ] {
        assert_eq!(a.status(name, args.clone()), code, "{name} {args}");
    }
}

/// 恢复清单时,更早单独删掉的任务不跟着回来
#[test]
fn restore_list() {
    let mut a = Api::new();
    let l = a.id("create_list", json!({ "name": "旅行" }));
    let gone = a.id("create_task", json!({ "title": "早就不要的", "list": "旅行" }));
    a.ok("create_task", json!({ "title": "订酒店", "list": l }));
    let t = a.id("create_task", json!({ "title": "买票", "list": l }));
    a.ok("update_task", json!({ "id": t, "done": true }));
    a.ok("delete_task", json!({ "id": gone }));
    let r = a.ok("delete_list", json!({ "id": l }));
    assert_eq!((&r["name"], &r["tasks_deleted"]), (&json!("旅行"), &json!(2)));
    assert_eq!(a.titles(json!({ "done": "any" })), Vec::<String>::new());
    assert_eq!(a.status("get_task", json!({ "id": t })), 404);
    let r = a.ok("restore", json!({ "id": l }));
    assert_eq!((&r["tasks_restored"], &r["list"]["open"], &r["list"]["done"]), (&json!(2), &json!(1), &json!(1)));
    assert_eq!(a.status("restore", json!({ "id": l })), 404, "没有删掉的不能恢复");
    assert_eq!(a.ok("restore", json!({ "id": gone }))["task"]["list_name"], "旅行");
}

#[test]
fn tasks() {
    let mut a = Api::new();
    let t = a.ok(
        "create_task",
        json!({ "title": "交房租", "note": "转给房东", "due": "2026-12-31", "time": "09:30", "repeat": { "unit": "month" }, "remind": [30, 0, 30], "star": true, "steps": ["查账单", "转账"], "ordered": true }),
    );
    let id = t["id"].clone();
    assert_eq!((&t["list"], &t["list_name"], &t["due"], &t["time"], &t["note"]), (&json!("inbox"), &json!("收集箱"), &json!("2026-12-31"), &json!("09:30"), &json!("转给房东")));
    assert_eq!((&t["repeat"], &t["remind"], &t["star"], &t["ordered"], &t["done"]), (&json!({ "every": 1, "unit": "month", "text": "每月" }), &json!([0, 30]), &json!(true), &json!(true), &json!(false)));
    let steps: Vec<Value> = t["steps"].as_array().unwrap().iter().map(|s| s["id"].clone()).collect();
    assert_eq!((t["steps"][0]["title"].as_str(), t["steps"][1]["title"].as_str()), (Some("查账单"), Some("转账")));
    // 按顺序
    let e = a.call("update_step", json!({ "id": steps[1], "done": true })).unwrap_err();
    assert!(matches!(&e, Fail::Conflict(s) if s.contains("查账单")), "{e:?}");
    a.ok("update_step", json!({ "id": steps[0], "done": true, "title": "看账单" }));
    let t = a.ok("update_step", json!({ "id": steps[1], "done": true }));
    assert_eq!(t["steps"], json!([{ "id": steps[0], "title": "看账单", "done": true }, { "id": steps[1], "title": "转账", "done": true }]));
    // 同时改时间和完成:完成的是改过以后的那一次
    let t = a.ok("update_task", json!({ "id": id, "due": "2026-12-30", "done": true, "title": "交房租和水电" }));
    assert_eq!((&t["due"], &t["done"], &t["done_at"], &t["title"]), (&json!("2026-12-30"), &json!(true), &json!("2026-12-30T10:00"), &json!("交房租和水电")));
    // 到了下个月自己变回没完成
    a.now = NaiveDateTime::parse_from_str("2027-01-30T00:01", "%Y-%m-%dT%H:%M").unwrap();
    let t = a.ok("get_task", json!({ "id": id }));
    assert_eq!((&t["due"], &t["done"], &t["steps"][0]["done"]), (&json!("2027-01-30"), &json!(false), &json!(false)));
    // 只改一项时间,别的留着;去掉日期,别的一起去掉
    let t = a.ok("update_task", json!({ "id": id, "time": null, "remind": [] }));
    assert_eq!((&t["due"], &t["time"], &t["repeat"]["unit"], &t["remind"]), (&json!("2027-01-30"), &Value::Null, &json!("month"), &json!([])));
    let t = a.ok("update_task", json!({ "id": id, "due": null, "note": null, "star": false }));
    assert_eq!((&t["due"], &t["repeat"], &t["note"], &t["star"]), (&Value::Null, &Value::Null, &json!(""), &json!(false)));
    // 只有时间:日期是今天
    assert_eq!(a.ok("create_task", json!({ "title": "x", "time": "23:00" }))["due"], "2027-01-30");
    // 子任务
    let t = a.ok("add_step", json!({ "task": id, "title": "留收据" }));
    assert_eq!(t["steps"].as_array().unwrap().len(), 3);
    a.ok("delete_step", json!({ "id": steps[0] }));
    a.ok("restore", json!({ "id": steps[0] }));
    assert_eq!(a.ok("get_task", json!({ "id": id }))["steps"][0]["id"], steps[0]);
}

/// 每月 31 日的任务,在 2 月 28 日那次改了提醒,下个月还是 31 日
#[test]
fn month_end_stays() {
    let mut a = Api::new();
    let id = a.id("create_task", json!({ "title": "月底", "due": "2027-01-31", "repeat": { "unit": "month" } }));
    a.now = NaiveDateTime::parse_from_str("2027-02-28T10:00", "%Y-%m-%dT%H:%M").unwrap();
    assert_eq!(a.ok("update_task", json!({ "id": id, "remind": [0] }))["due"], "2027-02-28");
    a.now = NaiveDateTime::parse_from_str("2027-03-31T10:00", "%Y-%m-%dT%H:%M").unwrap();
    assert_eq!(a.ok("get_task", json!({ "id": id }))["due"], "2027-03-31");
}

/// 参数有一个不对,就什么都不写
#[test]
fn all_or_nothing() {
    let mut a = Api::new();
    let id = a.id("create_task", json!({ "title": "原来的" }));
    for args in [
        json!({ "due": "明天" }),
        json!({ "due": "2026-1-5" }),
        json!({ "due": "2026-02-30" }),
        json!({ "time": "9:00" }),
        json!({ "time": "24:00" }),
        json!({ "due": null, "time": "09:00" }),
        json!({ "repeat": { "unit": "fortnight" } }),
        json!({ "repeat": { "every": 0, "unit": "day" } }),
        json!({ "repeat": "每天" }),
        json!({ "remind": [-5] }),
        json!({ "remind": 5 }),
        json!({ "star": "yes" }),
        json!({ "title": "" }),
        json!({ "title": null }),
        json!({ "note": "字".repeat(20_001) }),
        json!({ "titel": "x" }),
    ] {
        let mut all = json!({ "id": id, "title": "改过的", "star": true });
        all.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
        assert_eq!(a.status("update_task", all), 400, "{args}");
        let mut new = json!({ "title": "新的" });
        new.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
        // 新建时 note、due 是 null 没关系,时间照样要对
        assert_eq!(a.status("create_task", new), 400, "{args}");
    }
    assert_eq!(a.status("update_task", json!({ "id": id, "title": "改过的", "list": "没有" })), 404);
    assert_eq!(a.titles(json!({ "done": "any" })), ["原来的"]);
}

#[test]
fn find() {
    let mut a = Api::new();
    a.ok("create_list", json!({ "name": "家" }));
    a.ok("create_list", json!({ "name": "同名" }));
    a.ok("create_list", json!({ "name": "同名" }));
    assert_eq!(a.status("find_tasks", json!({ "list": "同名" })), 409);
    a.ok("create_task", json!({ "title": "以后的", "due": "2027-02-01" }));
    a.ok("create_task", json!({ "title": "今天下午", "due": "2026-12-30", "time": "15:00", "list": "家" }));
    a.ok("create_task", json!({ "title": "过期的", "due": "2026-12-01", "star": true }));
    a.ok("create_task", json!({ "title": "续签护照", "note": "长".repeat(300) }));
    let done = a.id("create_task", json!({ "title": "做完的" }));
    a.ok("update_task", json!({ "id": done, "done": true }));
    assert_eq!(a.titles(json!({ "due_to": "2026-12-30" })), ["过期的", "今天下午"]);
    assert_eq!(a.titles(json!({ "due_from": "2026-12-30" })), ["今天下午", "以后的"]);
    assert_eq!(a.titles(json!({ "list": "家" })), ["今天下午"]);
    assert_eq!(a.titles(json!({ "star": true })), ["过期的"]);
    assert_eq!(a.titles(json!({ "done": true })), ["做完的"]);
    assert_eq!(a.titles(json!({ "done": "any" })).len(), 5);
    assert_eq!(a.titles(json!({ "q": "xqhz" })), ["续签护照"]);
    let r = a.ok("find_tasks", json!({ "limit": "1", "offset": "1" }));
    assert_eq!((&r["total"], r["tasks"].as_array().unwrap().len()), (&json!(4), 1));
    // 长备注只给开头,看一个任务时给全
    let t = a.ok("find_tasks", json!({ "q": "护照" }))["tasks"][0].clone();
    assert_eq!((t["note_start"].as_str().unwrap().chars().count(), t.get("note")), (200, None));
    assert_eq!(a.ok("get_task", json!({ "id": t["id"] }))["note"].as_str().unwrap().chars().count(), 300);
    assert_eq!(a.status("find_tasks", json!({ "limit": 9999 })), 400);
}

// ---------------------------------------------------------------- 真的连一次

const TOKEN: &str = "0123456789abcdef0123456789abcdef";

fn serve() -> http::Server {
    let api = Mutex::new(Api::new());
    http::Server::start(0, TOKEN.into(), Arc::new(move |n: &str, a| api.lock().unwrap().call(n, a))).unwrap()
}

/// 发一个请求,返回状态码、响应头和内容
fn send(url: &str, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> (u16, String, Value) {
    let addr = url.trim_start_matches("http://");
    let mut s = TcpStream::connect(addr).unwrap();
    let mut head = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: {}\r\n", body.len());
    if !headers.iter().any(|h| h.0 == "Host") {
        head += &format!("Host: {addr}\r\n");
    }
    for (k, v) in headers.iter().filter(|h| !h.1.is_empty()) {
        head += &format!("{k}: {v}\r\n");
    }
    // 太大的请求会被提前拒绝,写不完没关系
    let _ = s.write_all(format!("{head}\r\n{body}").as_bytes());
    let mut raw = Vec::new();
    let _ = s.read_to_end(&mut raw);
    let raw = String::from_utf8(raw).unwrap();
    let (head, body) = raw.split_once("\r\n\r\n").unwrap();
    (head[9..12].parse().unwrap(), head.to_string(), serde_json::from_str(body).unwrap_or(Value::Null))
}

#[test]
fn over_http() {
    let s = serve();
    let url = s.url();
    let auth = format!("Bearer {TOKEN}");
    let go = |method: &str, path: &str, body: Value| {
        let (code, _, v) = send(&url, method, path, &[("Authorization", &auth)], &if body.is_null() { String::new() } else { body.to_string() });
        (code, v)
    };
    let (code, l) = go("POST", "/api/lists", json!({ "name": "买菜" }));
    assert_eq!(code, 201);
    let id = l["id"].as_str().unwrap().to_string();
    assert_eq!(go("PATCH", &format!("/api/lists/{id}"), json!({ "name": "买菜做饭", "id": "别的" })).1["name"], "买菜做饭", "以网址里的编号为准");
    let (_, t) = go("POST", "/api/tasks", json!({ "title": "鸡蛋", "list": "买菜做饭", "star": true }));
    let task = t["id"].as_str().unwrap().to_string();
    let (code, t) = go("POST", &format!("/api/tasks/{task}/steps"), json!({ "title": "看日期" }));
    assert_eq!(code, 201);
    let step = t["steps"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(go("PATCH", &format!("/api/steps/{step}"), json!({ "done": true })).1["steps"][0]["done"], true);
    // 网址里的中文和条件
    let (code, r) = go("GET", "/api/tasks?list=%E4%B9%B0%E8%8F%9C%E5%81%9A%E9%A5%AD&star=true&limit=5", Value::Null);
    assert_eq!((code, &r["total"]), (200, &json!(1)));
    assert_eq!(go("DELETE", &format!("/api/lists/{id}"), Value::Null).1["tasks_deleted"], 1);
    assert_eq!(go("GET", &format!("/api/tasks/{task}"), Value::Null).0, 404);
    assert_eq!(go("POST", &format!("/api/restore/{id}"), Value::Null).1["tasks_restored"], 1);
    assert_eq!(go("POST", "/api/call/list_lists", Value::Null).1["lists"][1]["open"], 1);
    assert!(go("GET", "/api", Value::Null).1["routes"].as_array().unwrap().len() > 10);
    // 错误
    let (code, e) = go("POST", "/api/tasks", json!({ "title": "x", "due": "明天" }));
    assert_eq!((code, &e["error"]["code"]), (400, &json!("bad_request")));
    assert_eq!(go("GET", "/api/nothing", Value::Null).0, 404);
    assert_eq!(go("PUT", "/api/lists", Value::Null).0, 405);
    assert_eq!(go("GET", "/mcp", Value::Null).0, 405);
    assert_eq!(send(&url, "POST", "/api/lists", &[("Authorization", &auth)], "{乱写").0, 400);
    assert_eq!(send(&url, "POST", "/api/lists", &[("Authorization", &auth)], &"x".repeat(1024 * 1024 + 10)).0, 413);
}

/// 没有令牌、从网页来、用别的域名,都进不来,也读不到东西
#[test]
fn strangers_stay_out() {
    let s = serve();
    let url = s.url();
    let auth = format!("Bearer {TOKEN}");
    let get = |h: &[(&str, &str)]| send(&url, "GET", "/api/lists", h, "");
    assert_eq!(get(&[("Authorization", &auth)]).0, 200);
    let (code, head, _) = get(&[]);
    assert!(code == 401 && head.contains("WWW-Authenticate: Bearer") && !head.contains("Access-Control"), "{head}");
    assert_eq!(get(&[("Authorization", "Bearer 0123456789abcdef0123456789abcdee")]).0, 401);
    assert_eq!(get(&[("Authorization", TOKEN)]).0, 401);
    assert_eq!(get(&[("Authorization", &auth), ("Origin", "https://evil.example")]).0, 403);
    assert_eq!(get(&[("Authorization", &auth), ("Origin", "null")]).0, 403);
    assert_eq!(get(&[("Authorization", &auth), ("Host", "evil.example")]).0, 403);
    assert_eq!(get(&[("Authorization", &auth), ("Host", "")]).0, 403);
    assert_eq!(send(&url, "OPTIONS", "/api/lists", &[("Origin", "https://evil.example")], "").0, 403);
    assert_eq!(send(&url, "POST", "/mcp", &[], "{}").0, 401);
    // 只有用法说明不用令牌
    let (code, _, v) = send(&url, "GET", "/api", &[], "");
    assert!(code == 200 && v["routes"].is_array());
    assert_eq!(send(&url, "GET", "/api", &[("Host", "evil.example")], "").0, 403);
    assert_eq!(send(&url, "GET", "/api/", &[], "").0, 401);
    // 换了令牌,旧的马上失效
    s.set_token("f".repeat(64));
    assert_eq!(get(&[("Authorization", &auth)]).0, 401);
}

#[test]
fn mcp_over_http() {
    let s = serve();
    let url = s.url();
    let auth = format!("Bearer {TOKEN}");
    let post = |h: &[(&str, &str)], v: Value| {
        let h: Vec<_> = [("Authorization", auth.as_str()), ("Accept", "application/json, text/event-stream")].into_iter().chain(h.iter().copied()).collect();
        let (code, head, v) = send(&url, "POST", "/mcp", &h, &v.to_string());
        assert!(head.contains("Content-Type: application/json"), "{head}");
        (code, v)
    };
    let (code, r) = post(&[], json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25","capabilities":{}}}));
    assert_eq!((code, &r["result"]["protocolVersion"]), (200, &json!("2025-11-25")));
    assert_eq!(post(&[("MCP-Protocol-Version", "2025-11-25")], json!({"jsonrpc":"2.0","method":"notifications/initialized"})), (202, Value::Null));
    let call = |name: &str| json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":{"name":"新的"},"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}});
    let h = [("MCP-Protocol-Version", "2026-07-28"), ("Mcp-Method", "tools/call"), ("Mcp-Name", "create_list")];
    let (code, r) = post(&h, call("create_list"));
    assert_eq!((code, &r["result"]["isError"], &r["result"]["resultType"]), (200, &json!(false), &json!("complete")));
    assert_eq!(post(&h, call("delete_list")).0, 400);
}

/// `qingyuplan.exe mcp` 这一头:转给正在运行的程序,连不上时说清楚
#[test]
fn bridge() {
    let dir = std::env::temp_dir().join(format!("qyplan-bridge-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ask = |name: &str, args: Value| http::forward(&dir, name, &args);
    let why = |r: Result<Value, Fail>| r.unwrap_err().parts().2.to_string();
    assert!(why(ask("list_lists", json!({}))).contains("没有打开"));
    let s = serve();
    http::save(&dir, Some(&s.url()), TOKEN).unwrap();
    assert_eq!(http::saved_token(&dir).as_deref(), Some(TOKEN));
    let l = ask("create_list", json!({ "name": "转过来的\n名字" })).unwrap();
    assert_eq!(l["name"], "转过来的 名字");
    // 很长的回答也收得全
    for i in 0..60 {
        ask("create_task", json!({ "title": format!("{i}{}", "长".repeat(900)) })).unwrap();
    }
    assert_eq!(ask("find_tasks", json!({})).unwrap()["tasks"].as_array().unwrap().len(), 60);
    assert!(matches!(ask("get_task", json!({ "id": "x" })), Err(Fail::Missing(_))));
    let msg = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"delete_list","arguments":{"id":"inbox"}}});
    let r = mcp::handle(&msg, None, &|n, a| http::forward(&dir, n, &a)).1.unwrap();
    assert_eq!(r["result"]["isError"], true);
    // 不往别的电脑发
    http::save(&dir, Some("http://192.0.2.1:80"), TOKEN).unwrap();
    assert!(why(ask("list_lists", json!({}))).contains("没有打开"));
    let url = s.url();
    http::save(&dir, Some(&url), TOKEN).unwrap();
    drop(s);
    // 监听要过一小会儿才真正停下
    let mut last = String::new();
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(20));
        if TcpStream::connect(url.trim_start_matches("http://")).is_err() {
            last = why(ask("list_lists", json!({})));
            break;
        }
    }
    assert!(last.contains("没有在运行"), "{last}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// 界面上:开关、马上看到改动
#[gpui_kit::test]
fn in_the_window(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "api");
    ui.with(cx, |w, cx| {
        ui.main.update(cx, |m, cx| {
            m.settings.now.api_port = 0;
            m.api.jobs = Some(async_channel::unbounded().1);
            m.start_api(cx);
            assert!(m.api.server.is_none(), "默认关着");
            m.open_settings(Tab::Api, w, cx);
        })
    });
    let file = ui.main.read_with(cx, |m, _| m.settings.dir().join("api.json"));
    assert!(!file.exists() && !ui.see(cx, "api-token"));
    ui.click(cx, "set-api");
    assert!(ui.see(cx, "api-token") && ui.see(cx, "api-claude"));
    let saved: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let (url, token) = (saved["url"].as_str().unwrap().to_string(), saved["token"].as_str().unwrap().to_string());
    assert!(url.starts_with("http://127.0.0.1:") && token.len() == 64);
    let copied = |cx: &mut TestAppContext| cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
    ui.click(cx, "api-token");
    assert_eq!(copied(cx), token);
    ui.click(cx, "api-claude");
    assert!(copied(cx).starts_with("claude mcp add --scope user qingyuplan \"") && copied(cx).ends_with("\" mcp"));
    ui.click(cx, "api-config");
    assert_eq!(serde_json::from_str::<Value>(&copied(cx)).unwrap()["mcpServers"]["qingyuplan"]["args"], json!(["mcp"]));
    // 别的程序发来请求:界面线程去做,界面上的清单马上跟着变
    let dir = file.parent().unwrap().to_path_buf();
    let other = std::thread::spawn(move || http::forward(&dir, "create_list", &json!({ "name": "AI 建的" })));
    let jobs = ui.main.read_with(cx, |m, _| m.api.jobs.clone().unwrap());
    let job = jobs.recv_blocking().unwrap();
    ui.main.update(cx, |m, cx| {
        m.on_job(job, cx);
        assert_eq!(m.model.lists[0].name, "AI 建的");
        assert!(m.run_op("create_list", json!({}), cx).is_err());
    });
    assert_eq!(other.join().unwrap().unwrap()["name"], "AI 建的");
    ui.click(cx, "api-new-token");
    let now: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert!(now["token"] != token.as_str() && now["url"] == url.as_str());
    ui.click(cx, "set-api");
    assert!(!ui.see(cx, "api-token"));
    let off: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!((&off["url"], &off["token"]), (&Value::Null, &now["token"]), "关掉后令牌留着,下次打开还是它");
}
