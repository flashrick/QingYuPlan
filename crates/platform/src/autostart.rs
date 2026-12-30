//! 开机自动启动:`HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下名为 `QingYuPlan` 的值。
//! 注册表是唯一的真实来源,设置文件里不存。

use std::path::Path;

use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, WIN32_ERROR};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};
use windows::core::PCWSTR;

use crate::wide;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// 在"任务管理器 · 启动应用"里禁用过的,系统在这里记一个值;重新打开时删掉它
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const NAME: &str = "QingYuPlan";
/// 自动启动时带的参数:不显示窗口,只待在托盘里
pub const FLAG: &str = "--hidden";

fn command(exe: &Path) -> String {
    format!("\"{}\" {FLAG}", exe.display())
}

fn check(e: WIN32_ERROR) -> Result<(), String> {
    if e.is_ok() || e == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(format!("没能改注册表：{}", windows::core::Error::from(e.to_hresult()).message())) }
}

/// 开着,而且启动的是 `exe`
pub fn enabled(exe: &Path) -> bool {
    let (key, name) = (wide(RUN), wide(NAME));
    let mut buf = [0u16; 1024];
    let mut size = size_of_val(&buf) as u32;
    // SAFETY: 缓冲区大小如实传入(字节数);放不下时返回错误。
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size))
    };
    if r.is_err() {
        return false;
    }
    let n = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n]).eq_ignore_ascii_case(&command(exe))
}

pub fn set(on: bool, exe: &Path) -> Result<(), String> {
    let (run, approved, name) = (wide(RUN), wide(APPROVED), wide(NAME));
    // SAFETY: 字符串以 0 结尾,长度按字节如实传入。
    unsafe {
        check(RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(approved.as_ptr()), PCWSTR(name.as_ptr())))?;
        if on {
            let v = wide(&command(exe));
            check(RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(run.as_ptr()), PCWSTR(name.as_ptr()), REG_SZ.0, Some(v.as_ptr() as *const _), size_of_val(&v[..]) as u32))
        } else {
            check(RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(run.as_ptr()), PCWSTR(name.as_ptr())))
        }
    }
}
