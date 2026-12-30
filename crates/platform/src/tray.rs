//! 托盘图标(做法来自轻语词典)。
//!
//! 图标属于一个隐藏的顶层窗口,窗口和它的消息循环在一个专用线程上:右键菜单 `TrackPopupMenuEx`
//! 是阻塞的,放在界面线程上会卡住界面。不用纯消息窗口(`HWND_MESSAGE`):那种窗口收不到
//! 资源管理器重启时广播的 `TaskbarCreated`。
//!
//! 回调在托盘线程上被调用,必须立即返回(往通道里发一条消息)。

use std::cell::RefCell;
use std::sync::{Mutex, mpsc};
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
use windows::Win32::UI::Controls::{LIM_LARGE, LIM_SMALL, LoadIconMetric};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_INFO, NIIF_LARGE_ICON, NIIF_NOSOUND, NIIF_RESPECT_QUIET_TIME, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NIM_SETVERSION, NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DispatchMessageW, GetMessageW, HICON, IDI_APPLICATION, MF_SEPARATOR, MF_STRING, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow, SetMenuDefaultItem, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenuEx, TranslateMessage, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_NULL, WM_SETTINGCHANGE, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

/// 图标的回调消息(第 4 版:低 16 位是事件,`wParam` 是锚点坐标)
const WM_CALLBACK: u32 = WM_APP + 1;
/// 弹出 `NOTICE` 里的系统通知
const WM_NOTICE: u32 = WM_APP + 2;
/// 用键盘选中图标后回车(shellapi.h:`NIN_SELECT | NINF_KEY`)
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;
/// 点了通知(shellapi.h:`WM_USER + 5`)
const NIN_BALLOONUSERCLICK: u32 = 0x0400 + 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayEvent {
    Open,
    /// 添加任务
    Add,
    Quit,
}

pub struct Tray {
    hwnd: isize,
    thread: Option<JoinHandle<()>>,
}

struct State {
    tooltip: String,
    on_event: Box<dyn Fn(TrayEvent)>,
    taskbar_created: u32,
    icon: HICON,
}

/// 等着弹出的通知(标题, 正文)
static NOTICE: Mutex<Option<(String, String)>> = Mutex::new(None);

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

impl Tray {
    pub fn start(tooltip: &str, on_event: impl Fn(TrayEvent) + Send + 'static) -> Result<Tray, String> {
        let (tx, rx) = mpsc::channel();
        let tooltip = tooltip.to_string();
        let thread = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || run(tooltip, Box::new(on_event), tx))
            .map_err(|e| format!("启动托盘线程失败：{e}"))?;
        let hwnd = rx.recv().map_err(|_| "托盘线程意外退出".to_string())??;
        Ok(Tray { hwnd, thread: Some(thread) })
    }

    /// 弹出一条系统通知(不带声音,勿扰时段不弹)
    pub fn notify(&self, title: &str, text: &str) {
        *NOTICE.lock().unwrap_or_else(|e| e.into_inner()) = Some((title.to_string(), text.to_string()));
        // SAFETY: 向自己创建的窗口投递消息。
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_NOTICE, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // WM_CLOSE → DestroyWindow → WM_DESTROY 里删除图标、结束消息循环
        // SAFETY: 向自己创建的窗口投递消息。
        unsafe {
            let _ = PostMessageW(Some(HWND(self.hwnd as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// 把字符串复制进定长的 UTF-16 数组,超长时截断,保证以 0 结尾
fn fill<const N: usize>(dst: &mut [u16; N], s: &str) {
    let mut i = 0;
    for u in s.encode_utf16().take(N - 1) {
        dst[i] = u;
        i += 1;
    }
    dst[i] = 0;
}

fn run(tooltip: String, on_event: Box<dyn Fn(TrayEvent)>, ready: mpsc::Sender<Result<isize, String>>) {
    // SAFETY: 标准的窗口类注册、窗口创建和消息循环;`wnd_proc` 的签名符合 WNDPROC。
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("QingYuPlan.Tray");
        let wc = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&wc);
        STATE.with(|s| *s.borrow_mut() = Some(State { tooltip, on_event, taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")), icon: load_icon() }));
        // 标题不能和主窗口相同:第二个实例按标题找主窗口
        let made = CreateWindowExW(WS_EX_TOOLWINDOW, class, w!("QingYuPlan.Tray"), WS_OVERLAPPED, 0, 0, 0, 0, None, None, Some(module.into()), None);
        match made {
            Ok(h) if add_icon(h) => {
                let _ = ready.send(Ok(h.0 as isize));
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            Ok(_) => {
                let _ = ready.send(Err("登记托盘图标失败".into()));
            }
            Err(e) => {
                let _ = ready.send(Err(format!("创建托盘窗口失败：{e}")));
            }
        }
        if let Some(s) = STATE.with(|s| s.borrow_mut().take())
            && !s.icon.is_invalid()
        {
            let _ = DestroyIcon(s.icon);
        }
    }
}

/// 任务栏是不是浅色。读不到时按深色
fn light_taskbar() -> bool {
    let (mut value, mut size) = (0u32, size_of::<u32>() as u32);
    // SAFETY: 输出到一个 u32,大小如实传入。
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut value as *mut u32 as *mut _),
            Some(&mut size),
        )
    };
    r.is_ok() && value == 1
}

/// 按任务栏的深浅取图标(程序资源的编号 2、3);取不到时用系统的通用图标,不留一块空白
fn load_icon() -> HICON {
    let id = if light_taskbar() { 3 } else { 2 };
    // SAFETY: 编号当指针传就是 MAKEINTRESOURCE。
    unsafe {
        let module = GetModuleHandleW(None).unwrap_or_default();
        LoadIconMetric(Some(module.into()), PCWSTR(std::ptr::without_provenance(id)), LIM_SMALL)
            .or_else(|_| LoadIconMetric(None, IDI_APPLICATION, LIM_SMALL))
            .unwrap_or_default()
    }
}

fn data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

/// 启动和资源管理器重启后都走这里
fn add_icon(hwnd: HWND) -> bool {
    STATE.with(|s| {
        let s = s.borrow();
        let Some(s) = s.as_ref() else { return false };
        let mut d = data(hwnd);
        d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = WM_CALLBACK;
        d.hIcon = s.icon;
        fill(&mut d.szTip, &s.tooltip);
        // SAFETY: 结构体按要求填写了 cbSize、hWnd、uID。
        unsafe {
            let ok = Shell_NotifyIconW(NIM_ADD, &d).as_bool();
            if ok {
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
            }
            ok
        }
    })
}

fn emit(e: TrayEvent) {
    STATE.with(|s| {
        if let Some(s) = s.borrow().as_ref() {
            (s.on_event)(e);
        }
    });
}

fn show_menu(hwnd: HWND, x: i32, y: i32) {
    // SAFETY: 菜单由本函数创建和销毁。
    unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, 1, w!("打开轻语清单"));
        let _ = AppendMenuW(menu, MF_STRING, 3, w!("添加任务"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        let _ = AppendMenuW(menu, MF_STRING, 2, w!("退出"));
        let _ = SetMenuDefaultItem(menu, 1, 0);
        // 先把托盘窗口设为前台,否则点菜单外的地方菜单不消失;结束后发一个 WM_NULL(微软知识库的做法)
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenuEx(menu, (TPM_RETURNCMD | TPM_RIGHTBUTTON).0, x, y, hwnd, None);
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        match cmd.0 {
            1 => emit(TrayEvent::Open),
            2 => emit(TrayEvent::Quit),
            3 => emit(TrayEvent::Add),
            _ => {}
        }
    }
}

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_CALLBACK => match (lparam.0 as u32) & 0xFFFF {
            NIN_SELECT | NIN_KEYSELECT | NIN_BALLOONUSERCLICK => emit(TrayEvent::Open),
            // wParam 的低、高 16 位是锚点的屏幕坐标(有符号)
            WM_CONTEXTMENU => show_menu(hwnd, (wparam.0 & 0xFFFF) as u16 as i16 as i32, ((wparam.0 >> 16) & 0xFFFF) as u16 as i16 as i32),
            _ => {}
        },
        WM_NOTICE => {
            let Some((title, text)) = NOTICE.lock().unwrap_or_else(|e| e.into_inner()).take() else { return LRESULT(0) };
            let mut d = data(hwnd);
            d.uFlags = NIF_INFO;
            fill(&mut d.szInfoTitle, &title);
            fill(&mut d.szInfo, &text);
            // 用自己的图标(程序资源的编号 1),取不到时用系统的
            // SAFETY: 同 load_icon。
            let icon = unsafe { LoadIconMetric(Some(GetModuleHandleW(None).unwrap_or_default().into()), PCWSTR(std::ptr::without_provenance(1)), LIM_LARGE) };
            let kind = match icon {
                Ok(i) => {
                    d.hBalloonIcon = i;
                    NIIF_USER | NIIF_LARGE_ICON
                }
                Err(_) => NIIF_INFO,
            };
            d.dwInfoFlags = kind | NIIF_NOSOUND | NIIF_RESPECT_QUIET_TIME;
            // SAFETY: 同 add_icon。图标交出去以后系统有自己的一份。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
                if let Ok(i) = icon {
                    let _ = DestroyIcon(i);
                }
            }
        }
        // 任务栏的深浅变了:换图标。lParam 为 0 或指向以 0 结尾的字符串
        // SAFETY: 同上。
        WM_SETTINGCHANGE if lparam.0 != 0 && unsafe { PCWSTR(lparam.0 as *const u16).to_string() }.is_ok_and(|s| s == "ImmersiveColorSet") => {
            let icon = load_icon();
            let old = STATE.with(|s| s.borrow_mut().as_mut().map(|s| std::mem::replace(&mut s.icon, icon)));
            let mut d = data(hwnd);
            d.uFlags = NIF_ICON;
            d.hIcon = icon;
            // SAFETY: 旧图标归我们所有,换掉以后不再使用。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &d);
                if let Some(old) = old.filter(|i| !i.is_invalid()) {
                    let _ = DestroyIcon(old);
                }
            }
        }
        WM_DESTROY => {
            // SAFETY: 删除本窗口登记的图标;已不存在时只是失败。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
                PostQuitMessage(0);
            }
        }
        m if m != 0 && STATE.with(|s| s.try_borrow().is_ok_and(|s| s.as_ref().is_some_and(|s| s.taskbar_created == m))) => {
            // 资源管理器重启了:图标还在时直接添加会失败,先删一次
            // SAFETY: 同上。
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data(hwnd));
            }
            add_icon(hwnd);
        }
        // SAFETY: 其余消息交给默认处理(WM_CLOSE 由它调用 DestroyWindow)。
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_truncates_and_terminates() {
        let mut a = [1u16; 5];
        fill(&mut a, "轻语清单图标");
        assert_eq!((String::from_utf16_lossy(&a[..4]), a[4]), ("轻语清单".into(), 0));
        let mut b = [1u16; 8];
        fill(&mut b, "ab");
        assert_eq!(&b[..3], &[b'a' as u16, b'b' as u16, 0]);
    }
}
