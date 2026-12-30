//! 窗口的显示、隐藏和位置,以及提示音。窗口用句柄的数值表示。

use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::Win32::System::Diagnostics::Debug::MessageBeep;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetClientRect, GetWindowRect, HWND_TOPMOST, IsIconic, IsWindowVisible, MB_ICONASTERISK, SPI_GETWORKAREA, SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow,
    SetWindowPos, ShowWindow, SystemParametersInfoW,
};
use windows::core::PCWSTR;

fn h(hwnd: isize) -> HWND {
    HWND(hwnd as _)
}

/// 显示、还原并带到前台
pub fn show(hwnd: isize) -> bool {
    // SAFETY: 句柄无效时这些调用只是失败。
    unsafe {
        let how = if IsIconic(h(hwnd)).as_bool() { SW_RESTORE } else { SW_SHOW };
        let _ = ShowWindow(h(hwnd), how);
        SetForegroundWindow(h(hwnd)).as_bool()
    }
}

/// 藏起来:任务栏上也没有
pub fn hide(hwnd: isize) {
    // SAFETY: 同上。
    unsafe {
        let _ = ShowWindow(h(hwnd), SW_HIDE);
    }
}

pub fn visible(hwnd: isize) -> bool {
    // SAFETY: 同上。
    unsafe { IsWindowVisible(h(hwnd)).as_bool() }
}

/// 放到主屏幕的正中,不改变显示还是隐藏。尺寸是逻辑像素
pub fn center(hwnd: isize, width: f32, height: f32) {
    let mut r = RECT::default();
    // SAFETY: 同 `dock`。
    unsafe {
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut RECT as *mut _), Default::default()).is_err() {
            return;
        }
        let k = GetDpiForWindow(h(hwnd)).max(96) as f32 / 96.;
        let (w, t) = ((width * k) as i32, (height * k) as i32);
        let (x, y) = (r.left + (r.right - r.left - w).max(0) / 2, r.top + (r.bottom - r.top - t).max(0) / 2);
        let _ = SetWindowPos(h(hwnd), None, x, y, w, t, SWP_NOACTIVATE | SWP_NOZORDER);
    }
}

/// 放到主屏幕的右下角(任务栏之上),总在最前,不抢焦点。
/// 尺寸是窗口里面能画的部分,和边距一样是物理像素
pub fn dock(hwnd: isize, width: i32, height: i32, margin: i32) {
    let (mut r, mut outer, mut inner) = (RECT::default(), RECT::default(), RECT::default());
    // SAFETY: 输出到一个 RECT;句柄无效时只是失败。
    unsafe {
        if SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut RECT as *mut _), Default::default()).is_err() {
            return;
        }
        let _ = GetWindowRect(h(hwnd), &mut outer);
        let _ = GetClientRect(h(hwnd), &mut inner);
        // Windows 在四周留着看不见的边框,左右一样宽,下边不比左右宽
        let (w, t) = ((outer.right - outer.left - inner.right).max(0), (outer.bottom - outer.top - inner.bottom).max(0));
        let (side, below) = (w / 2, t.min(w / 2));
        let (x, y) = (r.right - width - margin - side, (r.bottom - height - margin - (t - below)).max(r.top));
        let _ = SetWindowPos(h(hwnd), Some(HWND_TOPMOST), x, y, width + w, height + t, SWP_NOACTIVATE);
    }
}

/// 圆角、系统的阴影(Windows 11;更早的版本没有这个设置,保持直角)
pub fn round_corners(hwnd: isize) {
    let how = DWMWCP_ROUND;
    // SAFETY: 传入一个 DWM_WINDOW_CORNER_PREFERENCE,大小如实。
    unsafe {
        let _ = DwmSetWindowAttribute(h(hwnd), DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const how).cast(), size_of_val(&how) as u32);
    }
}

/// 播放一段 WAV,立即返回;正在放的会被打断。没有声音设备时什么也不发生
pub fn play(wav: &'static [u8]) {
    // SAFETY: 带 SND_MEMORY 时第一个参数是内存里的 WAV;它是静态的,放完之前一直有效。
    unsafe {
        let _ = PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

/// 系统的提示音
pub fn chime() {
    // SAFETY: 没有参数要保证。
    unsafe {
        let _ = MessageBeep(MB_ICONASTERISK);
    }
}
