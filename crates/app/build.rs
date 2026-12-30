//! 1. 把图标和版本信息编进 `qingyuplan.exe`。
//! 2. VC++ 运行库静态链接:干净的 Windows 没有 `VCRUNTIME140.dll`,拿到 exe 就能运行。

use std::path::{Path, PathBuf};

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        resources();
        static_vcruntime();
    }
}

/// 只影响本包的程序(`-bins`),不影响测试程序。
/// 不用 `RUSTFLAGS=+crt-static`:它会改变所有依赖的哈希,整棵依赖树都要重编。
fn static_vcruntime() {
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return;
    }
    for arg in [
        "/NODEFAULTLIB:msvcrt.lib",
        "/NODEFAULTLIB:msvcrtd.lib",
        "/NODEFAULTLIB:vcruntime.lib",
        "/NODEFAULTLIB:vcruntimed.lib",
        "/NODEFAULTLIB:libucrt.lib",
        "/NODEFAULTLIB:libucrtd.lib",
        "/DEFAULTLIB:libcmt.lib",
        "/DEFAULTLIB:libvcruntime.lib",
        "/DEFAULTLIB:ucrt.lib",
    ] {
        println!("cargo::rustc-link-arg-bins={arg}");
    }
}

fn resources() {
    let res = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("resources");
    let [template, icon, dark, light] = ["app.rc.in", "app.ico", "tray-dark.ico", "tray-light.ico"].map(|n| res.join(n));
    for p in [&template, &icon, &dark, &light] {
        println!("cargo::rerun-if-changed={}", p.display());
    }
    // .rc 里的字符串要把 `\` 写成 `\\`
    let rc_path = |p: &Path| p.display().to_string().replace('\\', "\\\\");
    let var = |k: &str| std::env::var(k).unwrap();
    let text = std::fs::read_to_string(&template)
        .unwrap()
        .replace("@ICON@", &rc_path(&icon))
        .replace("@TRAY_DARK@", &rc_path(&dark))
        .replace("@TRAY_LIGHT@", &rc_path(&light))
        .replace("@V1@", &var("CARGO_PKG_VERSION_MAJOR"))
        .replace("@V2@", &var("CARGO_PKG_VERSION_MINOR"))
        .replace("@V3@", &var("CARGO_PKG_VERSION_PATCH"))
        .replace("@VERSION@", &var("CARGO_PKG_VERSION"));
    let out = PathBuf::from(var("OUT_DIR")).join("app.rc");
    std::fs::write(&out, text).unwrap();
    // 编不出资源时让构建失败,而不是悄悄生成一个没有图标的程序
    if let Err(e) = embed_resource::compile(&out, embed_resource::NONE).manifest_required() {
        panic!("编译程序资源失败: {e}");
    }
}
