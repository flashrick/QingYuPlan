//! 自动更新的界面一侧。检查、下载、换文件在 `update` 里。
//!
//! 自动更新开着时:启动 1 分钟后检查一次,之后每 6 小时一次;有新版本就在后台下载、校验,并试着运行一下。
//! 准备好以后不打断用户:窗口藏在托盘里、也没有提醒弹着时才换上并重新启动,退出程序时也会换上。
//! 等不及的话,标题栏和 设置 · 关于 里有"重启更新"。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::component::h_flex;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::*;
use update::net::Client;
use update::{Check, Release, Trust, Version, install, package};

use crate::theme_ui::{BtnKind, Node, text_btn};
use crate::window::{MainWindow, Tab};

/// 只打印版本号就退出
pub const VERSION_ARG: &str = "--version";
/// 更新后重新启动;后面跟着旧进程的编号
pub const UPDATED_ARG: &str = "--updated";

const FIRST: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(6 * 3600);
/// 没连上时过多久再试
const RETRY: Duration = Duration::from_secs(30 * 60);
const TICK: Duration = Duration::from_secs(60);
/// 窗口连续几次都藏着才换上:刚关掉可能马上又要打开
const QUIET_TICKS: u32 = 2;

/// 从哪里更新、当作现在是哪个版本
#[derive(Clone)]
pub(crate) struct Feed {
    pub url: String,
    pub trust: Trust,
    pub current: Version,
}

/// 开发版可以换成本机的假 GitHub 来试:`QINGYU_PLAN_UPDATE_FEED` 是地址,
/// `QINGYU_PLAN_UPDATE_AS` 是假装的版本。正式版里没有这一段
#[cfg(debug_assertions)]
const FEED_VAR: &str = "QINGYU_PLAN_UPDATE_FEED";
#[cfg(debug_assertions)]
const AS_VAR: &str = "QINGYU_PLAN_UPDATE_AS";

impl Default for Feed {
    fn default() -> Feed {
        let current = update::current_version();
        #[cfg(debug_assertions)]
        if let Ok(url) = std::env::var(FEED_VAR) {
            let current = std::env::var(AS_VAR).ok().and_then(|v| Version::parse(&v)).unwrap_or(current);
            return Feed { url, trust: Trust::Loopback, current };
        }
        Feed { url: update::LATEST_URL.into(), trust: Trust::GitHub, current }
    }
}

impl Feed {
    fn fake(&self) -> bool {
        self.trust != Trust::GitHub
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Phase {
    Idle,
    Checking,
    UpToDate,
    /// 有新版本,等用户决定(自动更新关着)
    Found(Release),
    /// 有新版本,但在这里换不了
    Blocked(Version, &'static str),
    Downloading(Release),
    /// 准备好了,换上就行
    Ready(Version, PathBuf),
    Failed(String),
}

pub(crate) struct UpdateUi {
    pub phase: Phase,
    pub feed: Feed,
    /// 正在运行的程序文件。换掉之后再问系统,答案可能不一样,所以启动时就记下
    pub exe: Option<PathBuf>,
    /// 新版本在这台电脑上能不能运行
    pub probe: fn(&Path, Version) -> Result<(), String>,
    updated: bool,
    got: Arc<AtomicU64>,
    next: Option<Instant>,
    quiet: u32,
    /// 测试时不真的重新启动,只记下来:要不要藏着启动
    #[cfg(test)]
    pub restarted: Option<bool>,
}

impl Default for UpdateUi {
    fn default() -> Self {
        UpdateUi {
            phase: Phase::Idle,
            feed: Feed::default(),
            exe: std::env::current_exe().ok(),
            probe,
            updated: false,
            got: Arc::default(),
            next: None,
            quiet: 0,
            #[cfg(test)]
            restarted: None,
        }
    }
}

impl UpdateUi {
    fn busy(&self) -> bool {
        matches!(self.phase, Phase::Checking | Phase::Downloading(_) | Phase::Ready(..))
    }

    /// 在这里换不了的原因
    fn blocked(&self) -> Option<&'static str> {
        match &self.exe {
            Some(e) if install::from_source(e) => Some("现在运行的是从源码编译的，不能自动更新"),
            Some(e) if install::writable(e) => None,
            _ => Some("程序所在的文件夹不能写，要自己下载"),
        }
    }
}

/// 让新版本打印自己的版本号:缺少系统组件、被安全软件拦下、下错了文件,这里都会发现
fn probe(exe: &Path, version: Version) -> Result<(), String> {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let no = |why: String| format!("新版本在这台电脑上运行不了：{why}");
    let mut c = Command::new(exe);
    c.arg(VERSION_ARG).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW);
    let mut p = c.spawn().map_err(|e| no(e.to_string()))?;
    for _ in 0..400 {
        if p.try_wait().map_err(|e| no(e.to_string()))?.is_some() {
            let out = p.wait_with_output().map_err(|e| no(e.to_string()))?;
            let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
            return if out.status.success() && said == version.to_string() { Ok(()) } else { Err(no(format!("它说自己的版本是“{said}”，不是 {version}"))) };
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = p.kill();
    Err(no("20 秒没有反应".into()))
}

impl MainWindow {
    /// `updated`:刚刚更新完重新启动的
    pub(crate) fn start_update(&mut self, updated: bool, cx: &mut Context<Self>) {
        self.update.updated = updated;
        if let Some(exe) = self.update.exe.as_ref().filter(|e| !install::from_source(e)) {
            install::cleanup(exe);
        }
        if updated {
            let _ = std::fs::remove_dir_all(self.updates_dir());
        }
        let fake = self.update.feed.fake();
        // 测试模式不连 GitHub;从源码编译的不自动更新
        if !fake && (self.test_mode || self.update.exe.as_ref().is_none_or(|e| install::from_source(e))) {
            return;
        }
        let (first, tick) = if fake { (Duration::from_secs(3), Duration::from_secs(1)) } else { (FIRST, TICK) };
        self.update.next = Some(Instant::now() + first);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(tick).await;
                if this.update(cx, |this, cx| this.update_tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    fn updates_dir(&self) -> PathBuf {
        self.settings.dir().join("updates")
    }

    fn update_tick(&mut self, cx: &mut Context<Self>) {
        if !self.settings.now.auto_update {
            return;
        }
        if !self.update.busy() && self.update.next.is_some_and(|t| t <= Instant::now()) {
            self.check_update(cx);
        }
        let ready = matches!(self.update.phase, Phase::Ready(..));
        let window = self.window;
        // 问窗口藏没藏要先拿到窗口,等手头的事做完
        let me = cx.entity().downgrade();
        cx.defer(move |cx| {
            let hidden = window.update(cx, |_, w, _| crate::remind::hwnd(w).is_some_and(|h| !::platform::win::visible(h))).unwrap_or(false);
            let _ = me.update(cx, |this, cx| {
                this.update.quiet = if ready && hidden && this.popup.is_none() && !this.popup_opening { this.update.quiet + 1 } else { 0 };
                if this.update.quiet >= QUIET_TICKS {
                    this.update.quiet = 0;
                    this.restart_updated(true, cx);
                }
            });
        });
    }

    /// 检查有没有新版本;自动更新开着时接着下载
    pub(crate) fn check_update(&mut self, cx: &mut Context<Self>) {
        if self.update.busy() {
            return;
        }
        self.update.phase = Phase::Checking;
        cx.notify();
        let f = self.update.feed.clone();
        let work = cx.background_spawn(async move { Client::new(&f.url, f.trust, f.current)?.check(f.current) });
        cx.spawn(async move |this, cx| {
            let r = work.await;
            let _ = this.update(cx, |this, cx| this.on_checked(r, cx));
        })
        .detach();
    }

    fn on_checked(&mut self, r: Result<Check, String>, cx: &mut Context<Self>) {
        let ok = r.is_ok();
        self.update.phase = match r {
            Ok(Check::UpToDate) => Phase::UpToDate,
            Ok(Check::Rejected(why)) | Err(why) => Phase::Failed(why),
            Ok(Check::Available(r)) => match self.update.blocked() {
                Some(why) => Phase::Blocked(r.version, why),
                None => Phase::Found(r),
            },
        };
        if self.update.next.is_some() {
            self.update.next = Some(Instant::now() + if ok { EVERY } else { RETRY });
        }
        if self.settings.now.auto_update {
            self.download_update(false, cx);
        }
        cx.notify();
    }

    /// 下载、校验、试运行。`restart`:好了以后马上换上(用户点的)
    pub(crate) fn download_update(&mut self, restart: bool, cx: &mut Context<Self>) {
        let Phase::Found(r) = &self.update.phase else { return };
        let r = r.clone();
        self.update.phase = Phase::Downloading(r.clone());
        self.update.got.store(0, Ordering::Relaxed);
        cx.notify();
        let (f, dir, got, probe, version) = (self.update.feed.clone(), self.updates_dir(), self.update.got.clone(), self.update.probe, r.version);
        let work = cx.background_spawn(async move {
            let zip = Client::new(&f.url, f.trust, f.current)?.download(&r, &dir, &|n| got.store(n, Ordering::Relaxed))?;
            let exe = package::unpack(&zip, &dir.join(format!("v{version}")))?;
            probe(&exe, version)?;
            Ok::<_, String>(exe)
        });
        // 下载时刷新进度
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(300)).await;
                let going = this.update(cx, |this, cx| {
                    cx.notify();
                    matches!(this.update.phase, Phase::Downloading(_))
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |this, cx| {
            let done = work.await;
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(exe) => {
                        this.update.phase = Phase::Ready(version, exe);
                        if restart {
                            this.restart_updated(false, cx);
                        }
                    }
                    Err(e) => {
                        this.update.phase = Phase::Failed(e);
                        if this.update.next.is_some() {
                            this.update.next = Some(Instant::now() + RETRY);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 换掉程序文件。返回程序在哪里
    fn swap_exe(&mut self) -> Option<PathBuf> {
        let Phase::Ready(_, new) = std::mem::replace(&mut self.update.phase, Phase::Idle) else { return None };
        let exe = self.update.exe.clone()?;
        match install::swap(&new, &exe) {
            Ok(()) => Some(exe),
            Err(e) => {
                self.update.phase = Phase::Failed(e);
                None
            }
        }
    }

    /// 退出程序时顺便换上,下次打开就是新的
    pub(crate) fn swap_on_quit(&mut self) {
        if self.settings.now.auto_update {
            self.swap_exe();
        }
    }

    /// 换上新版本,重新启动。`hidden`:藏在托盘里启动
    pub(crate) fn restart_updated(&mut self, hidden: bool, cx: &mut Context<Self>) {
        let Some(exe) = self.swap_exe() else {
            cx.notify();
            return;
        };
        #[cfg(test)]
        {
            let _ = exe;
            self.update.restarted = Some(hidden);
        }
        #[cfg(not(test))]
        {
            use std::process::Stdio;
            let mut c = std::process::Command::new(exe);
            c.arg(UPDATED_ARG).arg(std::process::id().to_string()).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            if hidden {
                c.arg(::platform::autostart::FLAG);
            }
            #[cfg(debug_assertions)]
            c.env_remove(AS_VAR);
            match c.spawn() {
                Ok(_) => self.quit(cx),
                Err(e) => {
                    self.update.phase = Phase::Failed(format!("新版本已经换上，但没能重新启动（{e}）。请退出后再打开"));
                    cx.notify();
                }
            }
        }
    }

    // ------------------------------------------------------------ 界面

    fn update_text(&self) -> String {
        let mb = |b: u64| b as f64 / 1024. / 1024.;
        match &self.update.phase {
            Phase::Idle if self.update.updated => "刚刚更新到这个版本".into(),
            Phase::Idle if self.update.next.is_none() => "没有自动检查".into(),
            Phase::Idle if self.settings.now.auto_update => "会自动检查更新".into(),
            Phase::Idle => "自动更新关着，在 设置 · 通用 里打开".into(),
            Phase::Checking => "正在检查…".into(),
            Phase::UpToDate => "已经是最新的".into(),
            Phase::Found(r) => format!("有新版本 {}，大小 {:.0} MB", r.version, mb(r.size)),
            Phase::Blocked(v, why) => format!("有新版本 {v}。{why}"),
            Phase::Downloading(r) => match self.update.got.load(Ordering::Relaxed) {
                n if n >= r.size => format!("正在检查 {} 的安装包…", r.version),
                n => format!("正在下载 {}：{:.1} / {:.1} MB", r.version, mb(n), mb(r.size)),
            },
            Phase::Ready(v, _) if self.settings.now.auto_update => format!("{v} 已经下载好。现在重启，或者等你关掉窗口后自动换上"),
            Phase::Ready(v, _) => format!("{v} 已经下载好，重启后换上"),
            Phase::Failed(e) => e.clone(),
        }
    }

    /// 设置 · 关于 里的版本和更新
    pub(crate) fn render_update(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let page = || text_btn("update-page", "打开下载页", BtnKind::Plain, true, look).on_click(|_, _, cx| cx.open_url(update::PAGE_URL));
        let check = |on: bool, cx: &mut Context<Self>| {
            let b = text_btn("update-check", "检查更新", BtnKind::Plain, on, look);
            if on { b.on_click(cx.listener(|this, _, _, cx| this.check_update(cx))) } else { b }
        };
        let row = h_flex().gap(px(8.));
        let row = match &self.update.phase {
            Phase::Idle | Phase::UpToDate => row.child(check(true, cx)),
            Phase::Checking | Phase::Downloading(_) => row.child(check(false, cx)),
            Phase::Found(r) => row.child(
                text_btn("update-now", format!("更新到 {}", r.version), BtnKind::Primary, true, look).on_click(cx.listener(|this, _, _, cx| this.download_update(true, cx))),
            ),
            Phase::Ready(..) => {
                row.child(text_btn("update-restart", "重启更新", BtnKind::Primary, true, look).on_click(cx.listener(|this, _, _, cx| this.restart_updated(false, cx))))
            }
            Phase::Blocked(..) => row.child(check(true, cx)).child(page()),
            Phase::Failed(_) => row.child(check(true, cx)).child(page()),
        };
        self.setting(format!("轻语清单 {}", self.update.feed.current), self.update_text(), row)
    }

    /// 标题栏上的提示:新版本准备好了,或者要自己下载
    pub(crate) fn update_badge(&self, cx: &mut Context<Self>) -> Option<Node> {
        let (label, tip) = match &self.update.phase {
            Phase::Ready(v, _) => ("重启更新", format!("{v} 已经下载好，重启就换上")),
            Phase::Blocked(v, _) if self.settings.now.auto_update && self.update.next.is_some() => ("有新版本", format!("{v} 要自己下载")),
            _ => return None,
        };
        let ready = matches!(self.update.phase, Phase::Ready(..));
        let b = text_btn("update-badge", label, BtnKind::Primary, true, &self.look).h(px(24.)).px(px(9.)).text_size(px(12.)).mr(px(4.));
        Some(b.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)).on_click(cx.listener(move |this, _, window, cx| {
            if ready { this.restart_updated(false, cx) } else { this.open_settings(Tab::About, window, cx) }
        })))
    }
}

#[cfg(test)]
mod tests {
    // 不写明的话,`use super::*` 会带进来 gpui 的同名宏
    use core::prelude::v1::test;
    use std::io::Write as _;

    use gpui_kit::TestAppContext;
    use sha2::{Digest as _, Sha256};

    use super::*;
    use crate::tests::Ui;

    /// 本机的假 GitHub,最新的是 0.2.0。返回地址
    fn serve(good: bool) -> String {
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        w.start_file(update::EXE_NAME, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(b"new exe").unwrap();
        let pack = w.finish().unwrap().into_inner();
        let sha: String = Sha256::digest(if good { &pack[..] } else { b"" }).iter().map(|b| format!("{b:02x}")).collect();
        let s = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let base = format!("http://{}", s.server_addr().to_ip().unwrap());
        let latest = serde_json::json!({ "tag_name": "v0.2.0", "assets": [{
            "name": update::asset_name("v0.2.0"), "browser_download_url": format!("{base}/zip"), "size": pack.len(), "digest": format!("sha256:{sha}"),
        }] });
        std::thread::spawn(move || {
            for r in s.incoming_requests() {
                let body = if r.url() == "/zip" { pack.clone() } else { latest.to_string().into_bytes() };
                let _ = r.respond(tiny_http::Response::from_data(body));
            }
        });
        format!("{base}/latest")
    }

    /// 打开 关于 页,程序文件换成一个假的
    fn open(cx: &mut TestAppContext, name: &str, good: bool, auto: bool) -> (Ui, PathBuf) {
        let ui = Ui::open(cx, name);
        let url = serve(good);
        let exe = ui.with(cx, |w, cx| {
            ui.main.update(cx, |m, cx| {
                let exe = m.settings.dir().join(update::EXE_NAME);
                std::fs::write(&exe, b"old exe").unwrap();
                m.update.exe = Some(exe.clone());
                m.update.feed = Feed { url, trust: Trust::Loopback, current: Version::new(0, 1, 0) };
                m.update.probe = |_, _| Ok(());
                m.settings.now.auto_update = auto;
                m.open_settings(Tab::About, w, cx);
                exe
            })
        });
        (ui, exe)
    }

    /// 自动更新关着:检查到以后等用户点,点了就下载、换上、重启
    #[gpui_kit::test]
    fn by_hand(cx: &mut TestAppContext) {
        let (ui, exe) = open(cx, "update-hand", true, false);
        ui.click(cx, "update-check");
        assert!(ui.see(cx, "update-now"));
        assert_eq!(std::fs::read(&exe).unwrap(), b"old exe");
        ui.click(cx, "update-now");
        assert_eq!(ui.main.read_with(cx, |m, _| m.update.restarted), Some(false));
        assert_eq!(std::fs::read(&exe).unwrap(), b"new exe");
    }

    /// 自动更新开着:下载好以后不打断,等用户点标题栏上的,或者退出时换上
    #[gpui_kit::test]
    fn by_itself(cx: &mut TestAppContext) {
        let (ui, exe) = open(cx, "update-auto", true, true);
        ui.main.update(cx, |m, cx| m.check_update(cx));
        cx.run_until_parked();
        assert!(ui.see(cx, "update-restart"));
        assert_eq!((ui.main.read_with(cx, |m, _| m.update.restarted), std::fs::read(&exe).unwrap()), (None, b"old exe".to_vec()));
        ui.with(cx, |w, cx| ui.main.update(cx, |m, cx| m.leave_settings(w, cx)));
        assert!(ui.see(cx, "update-badge"));
        ui.main.update(cx, |m, _| m.swap_on_quit());
        assert_eq!((ui.main.read_with(cx, |m, _| m.update.restarted), std::fs::read(&exe).unwrap()), (None, b"new exe".to_vec()));
        assert!(!ui.see(cx, "update-badge"));
    }

    /// 校验不对、新版本运行不了、放在不能换的地方:原来的程序不动,说明原因
    #[gpui_kit::test]
    fn stays_put(cx: &mut TestAppContext) {
        let (ui, exe) = open(cx, "update-bad", false, true);
        ui.click(cx, "update-check");
        assert!(ui.see(cx, "update-page"));
        let phase = |cx: &mut TestAppContext| ui.main.read_with(cx, |m, _| m.update.phase.clone());
        assert!(matches!(phase(cx), Phase::Failed(e) if e.contains("校验")));
        ui.main.update(cx, |m, _| {
            m.update.feed.url = serve(true);
            m.update.probe = |_, _| Err("运行不了".into());
        });
        ui.click(cx, "update-check");
        assert_eq!(phase(cx), Phase::Failed("运行不了".into()));
        ui.main.update(cx, |m, _| m.update.exe = Some(r"E:\x\target\release\qingyuplan.exe".into()));
        ui.click(cx, "update-check");
        assert!(matches!(phase(cx), Phase::Blocked(..)));
        assert_eq!(std::fs::read(&exe).unwrap(), b"old exe");
    }

    /// 真的去运行一下:不是程序的、版本不对的都不行
    #[test]
    fn probing() {
        let d = std::env::temp_dir().join(format!("qyplan-probe-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.exe"), b"not a program").unwrap();
        assert!(probe(&d.join("a.exe"), Version::new(0, 1, 0)).is_err());
        let hostname = Path::new(&std::env::var("SystemRoot").unwrap()).join(r"System32\hostname.exe");
        assert!(probe(&hostname, Version::new(0, 1, 0)).is_err());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
