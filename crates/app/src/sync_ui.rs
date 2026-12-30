//! 同步:把 `sync` crate 的引擎接到程序上(数据库、凭据管理器、浏览器),以及设置 · 同步 页。
//!
//! 授权码只在输入框和同步线程里经过,不写日志、不写盘;刷新令牌存在 Windows 凭据管理器。

use std::path::Path;
use std::sync::Arc;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use sync::engine::{self, Cmd, Config, Handle, Timing};
use sync::oauth::Endpoints;
use sync::round::Tuning;
use sync::status::{State, Status};

use crate::db::{Db, now_ms, random32};
use crate::settings::clean_app_key;
use crate::theme_ui::{BtnKind, rule, text_btn};
use crate::window::MainWindow;

/// 等用户确认的操作
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Confirm {
    Disconnect,
    /// 设备编号、名字
    Remove(String, String),
}

#[derive(Default)]
pub(crate) struct SyncUi {
    handle: Option<Handle>,
    pub status: Status,
    code: Option<(Entity<InputState>, Subscription)>,
    /// 填 App key 的输入框;`None` = 没在填
    key: Option<(Entity<InputState>, Subscription)>,
    key_error: Option<&'static str>,
    confirm: Option<Confirm>,
    /// 换 App key 会重开引擎;旧引擎迟到的状态不要
    epoch: u64,
}

fn computer_name() -> String {
    std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "这台电脑".into())
}

/// 本机标识:电脑名、用户名、数据目录。变了说明数据是从别处复制来的
pub(crate) fn fingerprint(root: &Path) -> String {
    sync::fingerprint(&[&computer_name(), &std::env::var("USERNAME").unwrap_or_default(), &root.display().to_string().to_lowercase()])
}

enum Event {
    Status(Box<Status>),
    /// 收到了别的电脑的改动
    Changed,
    Open(String),
}

/// 同步引擎看到的本机
pub(crate) struct AppHost {
    db: Arc<Db>,
    events: async_channel::Sender<Event>,
}

impl sync::round::Host for AppHost {
    fn db<R, F>(&self, f: F) -> Result<R, String>
    where
        R: Send + 'static,
        F: FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    {
        self.db.run(f)
    }
    fn changed(&self) {
        let _ = self.events.try_send(Event::Changed);
    }
    fn now_ms(&self) -> i64 {
        now_ms()
    }
    fn random(&self) -> [u8; 32] {
        random32()
    }
    fn secret_get(&self, name: &str) -> Option<String> {
        ::platform::secrets::get(name).ok().flatten()
    }
    fn secret_set(&self, name: &str, value: &str) -> Result<(), String> {
        ::platform::secrets::set(name, value)
    }
    fn computer_name(&self) -> String {
        computer_name()
    }
    fn open_url(&self, url: &str) {
        let _ = self.events.try_send(Event::Open(url.to_string()));
    }
    fn status(&self, s: Status) {
        let _ = self.events.try_send(Event::Status(Box::new(s)));
    }
}

/// 今天 14:05、昨天 09:30、12月3日 08:00、2025年12月3日
pub(crate) fn when_text(ms: i64) -> String {
    use chrono::{Local, TimeZone as _};
    let Some(t) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    let (d, today) = (t.date_naive(), Local::now().date_naive());
    let day = match (today - d).num_days() {
        0 => "今天".to_string(),
        1 => "昨天".to_string(),
        _ if t.format("%Y").to_string() == today.format("%Y").to_string() => t.format("%-m月%-d日").to_string(),
        _ => return t.format("%Y年%-m月%-d日").to_string(),
    };
    format!("{day} {}", t.format("%H:%M"))
}

impl MainWindow {
    fn app_key(&self) -> String {
        if sync::DROPBOX_APP_KEY.is_empty() { self.settings.now.dropbox_app_key.clone() } else { sync::DROPBOX_APP_KEY.into() }
    }

    pub(crate) fn sync_send(&self, c: Cmd) {
        if let Some(h) = &self.sync_ui.handle {
            h.send(c);
        }
    }

    /// 启动同步线程(换 App key 之后再调一次)
    pub(crate) fn start_sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_sync();
        self.sync_ui.epoch += 1;
        let epoch = self.sync_ui.epoch;
        let (tx, rx) = async_channel::unbounded();
        let cfg = Config {
            app_key: self.app_key(),
            // 测试模式不连 Dropbox:9 号端口上没有服务
            endpoints: if self.test_mode { Endpoints::single("http://127.0.0.1:9") } else { Endpoints::dropbox() },
            timing: Timing { quit_ms: 2_500, ..Timing::default() },
            tuning: Tuning { app_version: env!("CARGO_PKG_VERSION").into(), ..Tuning::default() },
        };
        let handle = engine::start(Arc::new(AppHost { db: self.db.clone(), events: tx }), cfg);
        if !self.settings.now.auto_sync {
            handle.send(Cmd::SetAuto(false));
        }
        self.sync_ui.handle = Some(handle);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(e) = rx.recv().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    if this.sync_ui.epoch == epoch {
                        match e {
                            Event::Status(s) => this.on_sync_status(*s, window, cx),
                            Event::Changed => this.reload(cx),
                            Event::Open(url) => cx.open_url(&url),
                        }
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// 停掉同步线程;有没传完的改动时最多等 2.5 秒
    pub(crate) fn stop_sync(&mut self) {
        if let Some(h) = self.sync_ui.handle.take() {
            h.quit();
        }
    }

    pub(crate) fn on_sync_status(&mut self, s: Status, window: &mut Window, cx: &mut Context<Self>) {
        if s.state == State::Authorizing {
            if self.sync_ui.code.is_none() {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("粘贴授权码"));
                let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| {
                    if let InputEvent::PressEnter { .. } = e {
                        this.submit_code(cx);
                    }
                });
                input.update(cx, |st, cx| st.focus(window, cx));
                self.sync_ui.code = Some((input, sub));
            }
            // 授权码不对:清空一次输入框
            let old = self.sync_ui.status.auth.as_ref().and_then(|a| a.error.clone());
            if let (Some(a), Some((input, _))) = (&s.auth, &self.sync_ui.code)
                && a.clear_input
                && a.error.is_some()
                && a.error != old
            {
                input.update(cx, |st, cx| st.set_value("", window, cx));
            }
        } else {
            self.sync_ui.code = None;
        }
        let stale = match &self.sync_ui.confirm {
            Some(Confirm::Remove(id, _)) => !s.devices.iter().any(|d| d.id == *id && !d.removed),
            Some(Confirm::Disconnect) => matches!(s.state, State::Disconnected),
            None => false,
        };
        if stale {
            self.sync_ui.confirm = None;
        }
        self.sync_ui.status = s;
        cx.notify();
    }

    /// 开着同步。没开时标题栏上不放云,那不是出了错
    pub(crate) fn sync_on(&self) -> bool {
        use State::*;
        !matches!(self.sync_ui.status.state, NotConfigured | Unavailable | Disconnected | Authorizing | AccountChoice)
    }

    /// 标题栏上的图标、说明、要不要用醒目的颜色
    pub(crate) fn sync_badge(&self) -> (Lucide, &'static str, bool) {
        match &self.sync_ui.status.state {
            State::NotConfigured | State::Unavailable | State::Disconnected | State::Authorizing | State::AccountChoice => {
                (Lucide::CloudOff, "没有开启同步", false)
            }
            State::Syncing | State::Merging => (Lucide::RefreshCw, "正在同步…", false),
            State::Idle => (Lucide::CloudCheck, "已同步", false),
            State::Offline { .. } => (Lucide::CloudOff, "没有网络，改动先存在本机", false),
            State::Waiting { .. } => (Lucide::Cloud, "稍后自动重试同步", false),
            State::Stopped { .. } | State::NeedsReauth { .. } => (Lucide::CloudAlert, "同步已停止，点这里查看", true),
        }
    }

    fn submit_code(&mut self, cx: &mut Context<Self>) {
        if let Some((input, _)) = &self.sync_ui.code {
            self.sync_send(Cmd::Code(input.read(cx).value().to_string(), None));
        }
    }

    // ------------------------------------------------------------ App key

    fn edit_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.settings.now.dropbox_app_key.clone();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("App key"));
        input.update(cx, |s, cx| {
            s.set_value(old, window, cx);
            s.focus(window, cx);
        });
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                this.save_key(window, cx);
            }
        });
        self.sync_ui.key = Some((input, sub));
        self.sync_ui.key_error = None;
        cx.notify();
    }

    fn save_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((input, _)) = &self.sync_ui.key else { return };
        let Some(key) = clean_app_key(&input.read(cx).value()) else {
            self.sync_ui.key_error = Some("App key 是一串小写字母和数字（约 15 个），在 Dropbox 应用页面的 Settings 里");
            cx.notify();
            return;
        };
        self.sync_ui.key = None;
        self.sync_ui.key_error = None;
        self.change_settings(cx, |s| s.dropbox_app_key = key);
        self.start_sync(window, cx);
    }

    // ------------------------------------------------------------ 页面

    pub(crate) fn render_sync(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let s = &self.sync_ui.status;
        let small = |t: &str| div().text_size(px(13.)).text_color(look.paper_muted).child(SharedString::from(t.to_string()));
        let intro = small("在几台电脑之间同步清单。数据存在你自己的 Dropbox 里（应用文件夹），轻语清单没有自己的服务器，也看不到你 Dropbox 里的其他文件。不要手动修改那个文件夹里的文件。");
        let page = v_flex().gap(px(12.));
        let bad = |t: String| div().text_size(px(13.)).text_color(look.danger).child(SharedString::from(t));
        if self.sync_ui.key.is_some() {
            return page.child(intro).child(self.render_key_form(cx));
        }
        match &s.state {
            State::NotConfigured => page
                .child(intro)
                .child(small("同步要用一个 Dropbox 应用。登记一次就够，几台电脑填同一个 App key。"))
                .child(h_flex().child(
                    text_btn("sync-key", "填写 App key", BtnKind::Primary, true, look).on_click(cx.listener(|this, _, window, cx| this.edit_key(window, cx))),
                )),
            State::Unavailable => page.child(intro).child(bad(sync::status::UNAVAILABLE.into())),
            State::Disconnected => page
                .child(intro)
                .children(s.notice.clone().map(|n| small(&n)))
                .child(
                    h_flex()
                        .gap(px(8.))
                        .child(
                            text_btn("sync-connect", "连接 Dropbox", BtnKind::Primary, true, look)
                                .on_click(cx.listener(|this, _, _, _| this.sync_send(Cmd::Connect))),
                        )
                        .when(sync::DROPBOX_APP_KEY.is_empty(), |el| {
                            el.child(
                                text_btn("sync-key", "更换 App key", BtnKind::Plain, true, look)
                                    .on_click(cx.listener(|this, _, window, cx| this.edit_key(window, cx))),
                            )
                        }),
                )
                .child(small("同步的是清单、任务和步骤；主题等设置留在每台电脑上。")),
            State::Authorizing => {
                let auth = s.auth.clone().unwrap_or_default();
                let url = auth.url.clone();
                let busy = auth.exchanging;
                page.child(div().text_size(px(14.)).child("1. 浏览器里已打开 Dropbox 的授权页。登录后点\"允许\"，页面上会显示一串授权码。"))
                    .child(div().text_size(px(14.)).child("2. 复制这串授权码，粘贴到下面，点\"连接\"。"))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .children(self.sync_ui.code.as_ref().map(|(i, _)| div().flex_1().child(Input::new(i).small().disabled(busy))))
                            .child(
                                text_btn("sync-code-ok", if busy { sync::status::CONNECTING } else { "连接" }, BtnKind::Primary, !busy, look)
                                    .when(!busy, |b| b.on_click(cx.listener(|this, _, _, cx| this.submit_code(cx)))),
                            ),
                    )
                    .children(auth.error.map(bad))
                    .child(
                        h_flex()
                            .gap(px(8.))
                            .items_center()
                            .child(small("浏览器没有打开？"))
                            .child(text_btn("sync-reopen", "重新打开授权页", BtnKind::Plain, !busy, look).when(!busy, |b| {
                                b.on_click(cx.listener(|this, _, _, _| {
                                    // 下一次收到状态时建一个新的空输入框
                                    this.sync_ui.code = None;
                                    this.sync_send(Cmd::Reopen);
                                }))
                            }))
                            .child(
                                text_btn("sync-copy", "复制授权链接", BtnKind::Plain, true, look)
                                    .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))),
                            )
                            .child(div().flex_1())
                            .child(text_btn("sync-cancel", "取消", BtnKind::Plain, true, look).on_click(cx.listener(|this, _, _, _| this.sync_send(Cmd::Cancel)))),
                    )
            }
            State::AccountChoice => page.child(self.confirm_row(
                "这是另一个 Dropbox 账户。本机的清单会合并进这个账户；原来那个账户里的数据不受影响。".into(),
                "合并",
                cx.listener(|this, _, _, _| this.sync_send(Cmd::AccountChoice(true))),
                cx.listener(|this, _, _, _| this.sync_send(Cmd::AccountChoice(false))),
            )),
            _ => self.render_connected(page, cx),
        }
    }

    fn render_key_form(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let step = |t: &'static str| div().text_size(px(13.5)).child(t);
        v_flex()
            .gap(px(8.))
            .child(
                h_flex().gap(px(10.)).items_center().child(step("1. 打开 Dropbox 的开发者页面，点 Create app。")).child(
                    text_btn("open-console", "打开页面", BtnKind::Plain, true, look).on_click(|_, _, cx| cx.open_url("https://www.dropbox.com/developers/apps")),
                ),
            )
            .child(step("2. 选 Scoped access 和 App folder，名字随意（要与别人的不同）。"))
            .child(step("3. 在 Permissions 里勾上 account_info.read、files.metadata.read、files.content.read、files.content.write，点 Submit。"))
            .child(step("4. 在 Settings 里确认 Allow public clients (Implicit Grant & PKCE) 是 Allow，复制 App key 粘贴到下面。不需要 App secret。"))
            .child(
                h_flex()
                    .pt(px(6.))
                    .gap(px(8.))
                    .children(self.sync_ui.key.as_ref().map(|(i, _)| div().flex_1().child(Input::new(i).small())))
                    .child(text_btn("key-save", "保存", BtnKind::Primary, true, look).on_click(cx.listener(|this, _, window, cx| this.save_key(window, cx))))
                    .child(text_btn("key-cancel", "取消", BtnKind::Plain, true, look).on_click(cx.listener(|this, _, _, cx| {
                        this.sync_ui.key = None;
                        cx.notify();
                    }))),
            )
            .children(self.sync_ui.key_error.map(|e| div().text_size(px(13.)).text_color(look.danger).child(e)))
    }

    fn confirm_row(
        &self,
        text: String,
        yes: &'static str,
        on_yes: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_no: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Div {
        let look = &self.look;
        h_flex()
            .px(px(12.))
            .py(px(8.))
            .gap(px(8.))
            .items_center()
            .rounded(look.radius)
            .bg(look.mark_soft)
            .text_size(px(13.))
            .child(div().flex_1().min_w_0().child(SharedString::from(text)))
            .child(text_btn("confirm-yes", yes, BtnKind::Primary, true, look).on_click(on_yes))
            .child(text_btn("confirm-no", "取消", BtnKind::Plain, true, look).on_click(on_no))
    }

    fn render_connected(&self, page: Div, cx: &mut Context<Self>) -> Div {
        let look = &self.look;
        let s = &self.sync_ui.status;
        let muted = look.paper_muted;
        let row = |label: &'static str| {
            h_flex().gap(px(12.)).min_h(px(30.)).items_center().text_size(px(13.5)).child(div().w(px(100.)).flex_shrink_0().text_color(muted).child(label))
        };
        let reauth = matches!(s.state, State::NeedsReauth { .. });
        let acct = s.account.as_ref().map(|a| format!("{} · {}", a.name, a.email)).unwrap_or_default();
        let account = row("Dropbox 账户").child(div().flex_1().min_w_0().truncate().child(SharedString::from(acct))).child(if reauth {
            text_btn("sync-reconnect", "重新连接", BtnKind::Primary, true, look).on_click(cx.listener(|this, _, _, _| this.sync_send(Cmd::Connect)))
        } else {
            text_btn("sync-disconnect", "断开连接", BtnKind::Plain, true, look).on_click(cx.listener(|this, _, _, cx| {
                this.sync_ui.confirm = Some(Confirm::Disconnect);
                cx.notify();
            }))
        });

        let last = s.last.as_ref();
        let (text, bad): (String, bool) = match &s.state {
            State::Syncing => (sync::status::SYNCING.into(), false),
            State::Merging => ("正在合并本机和云端的清单…".into(), false),
            State::Offline { retry_at_ms } => {
                (format!("{}（下一次自动重试 {}）", last.map(|l| l.message.clone()).unwrap_or_default(), when_text(*retry_at_ms)), false)
            }
            State::Waiting { retry_at_ms, reason } => (format!("{reason}（下一次自动重试 {}）", when_text(*retry_at_ms)), false),
            State::Stopped { reason } | State::NeedsReauth { reason } => (reason.clone(), true),
            _ => match (&s.merge, last) {
                (Some(m), _) => (sync::status::merged(m), false),
                (None, Some(l)) => (format!("{} · {}", when_text(l.started_ms), l.message), !l.ok),
                (None, None) => ("还没有同步过".into(), false),
            },
        };
        let can = !s.running && !reauth;
        let last_row = row("上次同步")
            .child(div().flex_1().min_w_0().text_color(if bad { look.danger } else { look.paper_text }).child(SharedString::from(text)))
            .child(
                text_btn("sync-now", "立即同步", BtnKind::Plain, can, look)
                    .when(can, |b| b.on_click(cx.listener(|this, _, _, _| this.sync_send(Cmd::SyncNow(None))))),
            );
        let auto = row("自动同步")
            .child(Switch::new("sync-auto").small().checked(s.auto).on_click(cx.listener(|this, on: &bool, _, cx| {
                let on = *on;
                this.sync_ui.status.auto = on;
                this.sync_send(Cmd::SetAuto(on));
                this.change_settings(cx, |s| s.auto_sync = on);
            })))
            .child(div().text_color(muted).child("启动时、改动后几秒、其他电脑有改动时"));

        let mut devices = v_flex().gap(px(2.));
        for (i, d) in s.devices.iter().enumerate() {
            let name = match (d.this, d.removed) {
                (true, _) => format!("{}（本机）", d.name),
                (_, true) => format!("{}（已移除）", d.name),
                _ => d.name.clone(),
            };
            let (id, dname) = (d.id.clone(), d.name.clone());
            devices = devices.child(
                h_flex()
                    .gap(px(12.))
                    .min_h(px(32.))
                    .items_center()
                    .text_size(px(13.5))
                    .child(div().flex_1().min_w_0().truncate().child(SharedString::from(name)))
                    .child(div().text_color(muted).child(SharedString::from(format!("最近同步 {}", when_text(d.last_seen_ms)))))
                    .when(!d.this && !d.removed, |el| {
                        el.child(text_btn(("sync-remove", i), "移除", BtnKind::Plain, true, look).on_click(cx.listener(move |this, _, _, cx| {
                            this.sync_ui.confirm = Some(Confirm::Remove(id.clone(), dname.clone()));
                            cx.notify();
                        })))
                    }),
            );
        }

        let cancel = |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
            this.sync_ui.confirm = None;
            cx.notify();
        };
        let confirm = match &self.sync_ui.confirm {
            Some(Confirm::Disconnect) => Some(self.confirm_row(
                "断开后这台电脑不再同步。Dropbox 里的数据不会删除；以后重新连接同一个账户时，断开期间的改动会补上。".into(),
                "断开",
                cx.listener(|this, _, _, cx| {
                    this.sync_ui.confirm = None;
                    this.sync_send(Cmd::Disconnect);
                    cx.notify();
                }),
                cx.listener(cancel),
            )),
            Some(Confirm::Remove(id, name)) => {
                let id = id.clone();
                Some(self.confirm_row(
                    format!("移除「{name}」？它已经同步的改动会保留；那台电脑以后再同步时会作为新设备重新加入。要阻止一台丢失的电脑访问，请在 Dropbox 网站的\"已连接的应用\"里撤销授权。"),
                    "移除",
                    cx.listener(move |this, _, _, cx| {
                        this.sync_ui.confirm = None;
                        this.sync_send(Cmd::RemoveDevice(id.clone()));
                        cx.notify();
                    }),
                    cx.listener(cancel),
                ))
            }
            None => None,
        };
        let note = |t: String| div().text_size(px(12.5)).text_color(muted).child(SharedString::from(t));
        page.child(account)
            .children(confirm)
            .child(last_row)
            .children(s.clock_skew_ms.and_then(sync::status::clock_skew).map(note))
            .children(s.notice.clone().map(note))
            .child(auto)
            .child(rule(look))
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("连接过的电脑"))
            .child(devices)
    }
}
