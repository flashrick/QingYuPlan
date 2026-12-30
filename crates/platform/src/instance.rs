//! 单实例。
//!
//! 实例标识由数据目录算出,所以测试实例(各自的 `QINGYU_PLAN_DATA_DIR`)与用户的程序互不影响。

use std::path::Path;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE};
use windows::Win32::System::Threading::{CreateMutexW, OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW};
use windows::core::PCWSTR;

/// 实例标识:数据目录规范化后(`/` 换成 `\`、去掉末尾的 `\`、转小写)的 FNV-1a 64 位散列,16 位十六进制。
pub fn instance_key(config_dir: &Path) -> String {
    let s = config_dir.to_string_lossy().replace('/', "\\");
    let s = s.trim_end_matches('\\').to_lowercase();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// 本进程持有的实例锁。进程结束时由系统释放(崩溃也一样),所以不提供释放的方法。
pub struct InstanceLock(#[allow(dead_code)] HANDLE);

// 句柄只在创建它的进程里有意义,不在线程之间使用
unsafe impl Send for InstanceLock {}
unsafe impl Sync for InstanceLock {}

pub enum Acquire {
    /// 本进程是第一个实例
    First(InstanceLock),
    /// 已有实例在运行
    AlreadyRunning,
}

/// 取实例锁(`Local\QingYuPlan-<标识>` 互斥体)。
pub fn acquire(key: &str) -> Result<Acquire, String> {
    let name: Vec<u16> = format!("Local\\QingYuPlan-{key}").encode_utf16().chain(Some(0)).collect();
    // SAFETY: 名字以 0 结尾;返回的句柄由 InstanceLock 持有到进程结束。
    unsafe {
        let h = CreateMutexW(None, false, PCWSTR(name.as_ptr())).map_err(|e| format!("创建实例锁失败：{e}"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = windows::Win32::Foundation::CloseHandle(h);
            return Ok(Acquire::AlreadyRunning);
        }
        Ok(Acquire::First(InstanceLock(h)))
    }
}

/// 等进程 `pid` 结束,最多 `ms` 毫秒(更新后重新启动时,等旧的先退出)
pub fn wait_exit(pid: u32, ms: u32) {
    // SAFETY: 打不开(已经结束了)时直接返回;句柄用完就关。
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(h, ms);
            let _ = windows::Win32::Foundation::CloseHandle(h);
        }
    }
}

/// 把标题为 `title` 的窗口显示出来并带到前台(第二次启动时激活已有的窗口,它可能藏在托盘里)。
pub fn activate_window(title: &str) -> bool {
    let title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    // SAFETY: 标题以 0 结尾;句柄来自 FindWindowW。
    unsafe {
        let Ok(h) = FindWindowW(PCWSTR::null(), PCWSTR(title.as_ptr())) else { return false };
        crate::win::show(h.0 as isize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 同一目录的不同写法得到同一个标识,不同目录不同。
    #[test]
    fn key_normalization() {
        let k = instance_key(Path::new(r"C:\Users\Me\AppData\Roaming\QingYuPlan"));
        assert_eq!(k.len(), 16);
        for same in [
            r"c:\users\me\appdata\roaming\qingyuplan",
            r"C:\Users\Me\AppData\Roaming\QingYuPlan\",
            "C:/Users/Me/AppData/Roaming/QingYuPlan",
            r"C:/Users\Me/AppData\Roaming/QingYuPlan//",
        ] {
            assert_eq!(instance_key(Path::new(same)), k, "{same}");
        }
        assert_ne!(instance_key(Path::new(r"C:\Users\Me\AppData\Roaming\QingYuPlan2")), k);
        assert_ne!(instance_key(Path::new(r"E:\tmp\qy-test\config")), k);
        assert_ne!(instance_key(Path::new(r"E:\tmp\qy-test\config")), instance_key(Path::new(r"E:\tmp\qy-test2\config")));
    }

    #[test]
    fn mutex_detects_second_acquire() {
        let key = format!("unit-test-{}", std::process::id());
        let first = acquire(&key).unwrap();
        assert!(matches!(first, Acquire::First(_)));
        assert!(matches!(acquire(&key).unwrap(), Acquire::AlreadyRunning));
        let _keep = first;
    }
}
