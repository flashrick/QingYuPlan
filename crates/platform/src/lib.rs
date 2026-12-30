//! Windows 专用:凭据管理器、单实例、托盘、开机启动、窗口的显示和位置。其他 crate 不直接调用 Windows 接口。

pub mod autostart;
pub mod instance;
pub mod secrets;
pub mod tray;
pub mod win;

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// 模态的系统消息框(程序启动失败时用)。
pub fn message(title: &str, text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_OK, MB_SETFOREGROUND, MessageBoxW};
    use windows::core::PCWSTR;
    let (t, x) = (wide(title), wide(text));
    // SAFETY: 字符串在调用期间有效。
    unsafe {
        MessageBoxW(None, PCWSTR(x.as_ptr()), PCWSTR(t.as_ptr()), MB_OK | MB_ICONWARNING | MB_SETFOREGROUND);
    }
}
