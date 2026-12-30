//! 从安装包里取出程序。
//!
//! 只按名字取认识的两个文件,写到自己定的位置;包里别的东西(说明、许可)不碰,所以不怕奇怪的路径。

use std::io::Read;
use std::path::{Path, PathBuf};

use crate::EXE_NAME;

/// 第三方许可。程序旁边有它时一起换成新的
pub const NOTICES: &str = "THIRD-PARTY-NOTICES.txt";
const MAX_EXE: u64 = 500 * 1024 * 1024;
const MAX_NOTICES: u64 = 20 * 1024 * 1024;

/// 取出程序(和许可)放进 `dir`,返回程序的路径
pub fn unpack(zip: &Path, dir: &Path) -> Result<PathBuf, String> {
    let bad = |e: &dyn std::fmt::Display| format!("安装包有问题：{e}");
    let file = std::fs::File::open(zip).map_err(|e| bad(&e))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|e| bad(&e))?;
    std::fs::create_dir_all(dir).map_err(|e| bad(&e))?;
    for (name, max, must) in [(EXE_NAME, MAX_EXE, true), (NOTICES, MAX_NOTICES, false)] {
        let mut f = match zip.by_name(name) {
            Ok(f) => f,
            Err(_) if !must => continue,
            Err(_) => return Err(bad(&format!("里面没有 {name}"))),
        };
        let mut out = std::fs::File::create(dir.join(name)).map_err(|e| bad(&e))?;
        // 不信里面写的大小,实际解出来的也要限
        let n = std::io::copy(&mut (&mut f).take(max + 1), &mut out).map_err(|e| bad(&e))?;
        if n > max {
            return Err(bad(&"解压后太大"));
        }
    }
    Ok(dir.join(EXE_NAME))
}
