//! 清单的数据库和 Dropbox 同步。
//!
//! 每台电脑往 Dropbox 里自己的日志追加操作,别的电脑下载后应用;合并规则可交换、可重复。
//! 传输层(OAuth、列目录、长轮询、退避、快照压缩)来自轻语词典(QingYuDict),数据模型是清单自己的。

pub mod dropbox;
pub mod engine;
pub mod hlc;
pub mod layout;
pub mod oauth;
pub mod op;
pub mod remote;
pub mod round;
pub mod status;
pub mod store;

#[cfg(test)]
#[path = "../tests/fake_dropbox/mod.rs"]
mod fake_dropbox;

/// Dropbox 应用的 App key(公开客户端,PKCE;不是秘密)。
/// 空 = 还没有登记应用:设置页里可以自己填一个。不能用轻语词典的 App key:
/// 那是"应用文件夹"类型,两个程序会共用一个文件夹、互相覆盖 `/format.json`。
pub const DROPBOX_APP_KEY: &str = "";

/// 本机标识:几项拼起来的 SHA-256 的前 16 个十六进制字符。不同版本之间稳定
pub fn fingerprint(parts: &[&str]) -> String {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0u8]);
    }
    h.finalize()[..8].iter().map(|b| format!("{b:02x}")).collect()
}

/// Dropbox 里同步数据的格式版本(`format.json`)
pub const FORMAT: u32 = 1;
