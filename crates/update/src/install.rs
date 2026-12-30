//! 换掉程序文件。
//!
//! 正在运行的 exe 不能覆盖、不能删,但可以改名。所以:新的先复制到旁边 → 旧的改名挪开 → 新的改成原来的
//! 名字。后一步失败就把旧的改回来。挪开的旧文件下次启动后再删([`cleanup`])。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::net::sha256_file;
use crate::package::NOTICES;

fn beside(exe: &Path, tail: &str) -> PathBuf {
    let mut n: OsString = exe.file_name().unwrap_or_default().into();
    n.push(tail);
    exe.with_file_name(n)
}

/// 程序所在的文件夹能不能写(装在 Program Files 里就不能)
pub fn writable(exe: &Path) -> bool {
    let probe = beside(exe, ".try");
    let ok = std::fs::write(&probe, b"").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

/// 从源码编译出来的(在 `target` 里):不更新它
pub fn from_source(exe: &Path) -> bool {
    let p = exe.to_string_lossy().to_lowercase().replace('/', "\\");
    p.contains("\\target\\debug\\") || p.contains("\\target\\release\\")
}

/// 用 `new` 换掉 `exe`。出错时 `exe` 还是原来的
pub fn swap(new: &Path, exe: &Path) -> Result<(), String> {
    let e = |e: std::io::Error| format!("程序文件换不了：{e}");
    let next = beside(exe, ".new");
    std::fs::copy(new, &next).map_err(e)?;
    let whole = sha256_file(&next).and_then(|a| Ok(a == sha256_file(new)?)).map_err(e)?;
    if !whole {
        let _ = std::fs::remove_file(&next);
        return Err("程序文件没有复制完整".into());
    }
    let r = replace(&next, exe).map_err(e);
    if r.is_err() {
        let _ = std::fs::remove_file(&next);
        return r;
    }
    let (from, to) = (new.with_file_name(NOTICES), exe.with_file_name(NOTICES));
    if from.exists() && to.exists() {
        let _ = std::fs::copy(from, to);
    }
    Ok(())
}

fn replace(next: &Path, exe: &Path) -> std::io::Result<()> {
    // 更早挪开的可能还开着(比如 AI 客户端启动的那个),换一个名字
    let old = (0..100).map(|i| beside(exe, &format!(".old{i}"))).find(|p| !p.exists() || std::fs::remove_file(p).is_ok());
    let old = old.ok_or_else(|| std::io::Error::other("旧版本的文件太多，删不掉"))?;
    std::fs::rename(exe, &old)?;
    std::fs::rename(next, exe).inspect_err(|_| {
        let _ = std::fs::rename(&old, exe);
    })
}

/// 删掉以前更新时挪开的旧版本。还开着的删不掉,下次再说
pub fn cleanup(exe: &Path) {
    let _ = std::fs::remove_file(beside(exe, ".new"));
    for i in 0..100 {
        let _ = std::fs::remove_file(beside(exe, &format!(".old{i}")));
    }
}
