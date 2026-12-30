//! 自动更新:检查 GitHub Releases、下载并校验、换掉程序文件。不依赖界面,也不直接调 Windows 接口。
//!
//! 做法来自轻语词典,但轻语清单只有一个 exe,所以不用另起一个更新程序:Windows 允许给正在运行的 exe
//! 改名,把旧的挪开、新的放到原来的位置,再重新启动就行([`install::swap`])。
//!
//! 只信两样东西:`https://github.com`(和它的下载服务器),以及 GitHub 给附件算的 SHA-256。
//! 哪一步不对都停下,正在用的程序不动。

pub mod install;
pub mod net;
pub mod package;
pub mod release;
pub mod version;

pub use release::{Check, Release, Trust};
pub use version::Version;

/// 最新发布的接口
pub const LATEST_URL: &str = "https://api.github.com/repos/flashrick/QingYuPlan/releases/latest";
/// 自己下载的网页
pub const PAGE_URL: &str = "https://github.com/flashrick/QingYuPlan/releases/latest";
/// 程序的文件名;安装包里必须有它
pub const EXE_NAME: &str = "qingyuplan.exe";

/// 每个发布带的附件名,如 `QingYuPlan-v0.2.0-win-x64.zip`
pub fn asset_name(tag: &str) -> String {
    format!("QingYuPlan-{tag}-win-x64.zip")
}

/// 本程序的版本(工作区的版本号,所有 crate 相同)
pub fn current_version() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("工作区版本号是 X.Y.Z")
}
