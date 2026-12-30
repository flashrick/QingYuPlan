//! 本机的假 GitHub:检查、下载、取出、替换。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use sha2::{Digest, Sha256};
use update::net::Client;
use update::{Check, EXE_NAME, Release, Trust, Version, install, package};

const CUR: Version = Version::new(0, 1, 0);

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("qyplan-update-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b).iter().map(|b| format!("{b:02x}")).collect()
}

fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (n, b) in files {
        w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(b).unwrap();
    }
    w.finish().unwrap().into_inner()
}

struct Fake {
    base: String,
    seen: Arc<Mutex<Vec<String>>>,
}

/// `asset`:附件的地址;`digest`、`size` 是接口里说的
fn serve(asset: &str, digest: String, size: usize, zip: Vec<u8>) -> Fake {
    let s = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let base = format!("http://{}", s.server_addr().to_ip().unwrap());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (b, log, asset) = (base.clone(), seen.clone(), asset.to_string());
    std::thread::spawn(move || {
        for req in s.incoming_requests() {
            let agent = req.headers().iter().find(|h| h.field.equiv("User-Agent")).map(|h| h.value.to_string()).unwrap_or_default();
            log.lock().unwrap().push(format!("{} {agent}", req.url()));
            let to = |url: String| tiny_http::Response::from_string("").with_status_code(302).with_header(tiny_http::Header::from_bytes("Location", url).unwrap()).boxed();
            let r = match req.url() {
                "/latest" => {
                    let a = serde_json::json!({ "name": update::asset_name("v0.2.0"), "browser_download_url": format!("{b}{asset}"), "size": size, "digest": format!("sha256:{digest}") });
                    tiny_http::Response::from_string(serde_json::json!({ "tag_name": "v0.2.0", "assets": [a] }).to_string()).boxed()
                }
                "/zip" => tiny_http::Response::from_data(zip.clone()).boxed(),
                "/moved" => to(format!("{b}/zip")),
                "/evil" => to("http://example.invalid/zip".into()),
                _ => tiny_http::Response::empty(404).boxed(),
            };
            let _ = req.respond(r);
        }
    });
    Fake { base, seen }
}

fn found(f: &Fake) -> (Client, Release) {
    let c = Client::new(&format!("{}/latest", f.base), Trust::Loopback, CUR).unwrap();
    let Check::Available(r) = c.check(CUR).unwrap() else { panic!() };
    (c, r)
}

fn files(d: &Path) -> Vec<String> {
    let mut v: Vec<_> = std::fs::read_dir(d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    v.sort();
    v
}

#[test]
fn whole_way() {
    let d = temp("whole");
    let pack = zip(&[("README.txt", b"hi"), (EXE_NAME, b"new exe"), (package::NOTICES, b"new notices"), ("../evil.txt", b"x")]);
    let f = serve("/moved", sha(&pack), pack.len(), pack.clone());
    let (c, r) = found(&f);
    assert_eq!(r.version, Version::new(0, 2, 0));
    let got = std::cell::Cell::new(0);
    let z = c.download(&r, &d.join("dl"), &|n| got.set(n)).unwrap();
    assert_eq!(got.get(), pack.len() as u64);
    // 下好了的不再下
    c.download(&r, &d.join("dl"), &|_| {}).unwrap();
    assert_eq!(*f.seen.lock().unwrap(), ["/latest QingYuPlan/0.1.0", "/moved QingYuPlan/0.1.0", "/zip QingYuPlan/0.1.0"]);
    let new = package::unpack(&z, &d.join("out")).unwrap();
    assert_eq!(files(&d.join("out")), [package::NOTICES, EXE_NAME], "只取认识的");
    assert_eq!(files(&d), ["dl", "out"]);

    let app = d.join("app");
    std::fs::create_dir_all(&app).unwrap();
    let exe = app.join(EXE_NAME);
    std::fs::write(&exe, b"old exe").unwrap();
    std::fs::write(app.join(package::NOTICES), b"old notices").unwrap();
    assert!(install::writable(&exe) && files(&app).len() == 2);
    install::swap(&new, &exe).unwrap();
    assert_eq!((std::fs::read(&exe).unwrap(), std::fs::read(app.join(package::NOTICES)).unwrap()), (b"new exe".to_vec(), b"new notices".to_vec()));
    assert_eq!(std::fs::read(app.join(format!("{EXE_NAME}.old0"))).unwrap(), b"old exe");
    install::cleanup(&exe);
    assert_eq!(files(&app), [package::NOTICES, EXE_NAME]);
    std::fs::remove_dir_all(d).unwrap();
}

/// 内容不对、超长、跳到外面:都不留下文件
#[test]
fn bad_downloads() {
    let pack = zip(&[(EXE_NAME, b"new exe")]);
    for (name, asset, digest, size) in [
        ("hash", "/zip", sha(b"other"), pack.len()),
        ("long", "/zip", sha(&pack), pack.len() - 1),
        ("evil", "/evil", sha(&pack), pack.len()),
        ("gone", "/nothing", sha(&pack), pack.len()),
    ] {
        let d = temp(name);
        let f = serve(asset, digest, size, pack.clone());
        let (c, r) = found(&f);
        let e = c.download(&r, &d, &|_| {}).unwrap_err();
        assert!(files(&d).is_empty(), "{name}: {e}");
        assert!(name != "evil" || e.contains("不可信"), "{e}");
        std::fs::remove_dir_all(d).unwrap();
    }
    assert!(Client::new("https://example.com/latest", Trust::GitHub, CUR).is_err());
}

#[test]
fn bad_packages() {
    let d = temp("packages");
    std::fs::write(d.join("a.zip"), b"not a zip").unwrap();
    assert!(package::unpack(&d.join("a.zip"), &d.join("a")).is_err());
    std::fs::write(d.join("b.zip"), zip(&[("sub/qingyuplan.exe", b"x")])).unwrap();
    assert!(package::unpack(&d.join("b.zip"), &d.join("b")).unwrap_err().contains(EXE_NAME));
    std::fs::remove_dir_all(d).unwrap();
}

/// 正在运行的程序也能换;换不成时原来的还在
#[test]
fn running_exe() {
    let d = temp("running");
    let exe = d.join("app.exe");
    // 一个会一直运行到输入关闭的系统程序
    std::fs::copy(Path::new(&std::env::var("SystemRoot").unwrap()).join("System32").join("sort.exe"), &exe).unwrap();
    let mut p = std::process::Command::new(&exe).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
    let was = std::fs::read(&exe).unwrap();
    assert!(install::swap(&d.join("没有"), &exe).is_err());
    assert_eq!((std::fs::read(&exe).unwrap(), files(&d)), (was, vec!["app.exe".to_string()]));
    std::fs::write(d.join("new"), b"new").unwrap();
    install::swap(&d.join("new"), &exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"new");
    // 旧的还开着:删不掉,再换一次也不受影响
    install::cleanup(&exe);
    assert!(d.join("app.exe.old0").exists());
    std::fs::write(d.join("new"), b"newer").unwrap();
    install::swap(&d.join("new"), &exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"newer");
    drop(p.stdin.take());
    p.wait().unwrap();
    install::cleanup(&exe);
    assert_eq!(files(&d), ["app.exe", "new"]);
    std::fs::remove_dir_all(d).unwrap();
}

#[test]
fn source_builds() {
    for (p, yes) in [(r"E:\w\QingYuPlan\target\release\qingyuplan.exe", true), (r"E:/w/target/debug/deps/x.exe", true), (r"D:\Apps\qingyuplan.exe", false), (r"D:\target\qingyuplan.exe", false)] {
        assert_eq!(install::from_source(Path::new(p)), yes, "{p}");
    }
}
