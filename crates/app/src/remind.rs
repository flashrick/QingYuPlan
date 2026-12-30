//! 到时间的提醒:屏幕右下角的弹窗、托盘、关掉窗口后留在后台。
//!
//! 有哪些提醒要弹是从数据推算的([`plan::Model::alerts`]),所以在弹窗里、主窗口里、
//! 甚至另一台电脑上处理掉,弹窗里的那一条都会自己消失。

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ElementExt as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use plan::time::Alert;
use plan::view::View;
use plan::{INBOX, Model};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::schedule::{LATER, moment_text};
use crate::settings::Settings;
use crate::theme_ui::{BtnKind, chip, icon_btn, text_btn};
use crate::titlebar::APP_NAME;
use crate::window::{MainWindow, NewTask, Screen, Sound};

const WIDTH: f32 = 372.;
/// 弹窗最高多少,再多就滚动
const MAX_HEIGHT: f32 = 560.;
/// 离屏幕边缘多远
const MARGIN: f32 = 12.;
/// 晚了多久以上算错过
const MISSED_MINUTES: i64 = 10;

/// 窗口的句柄;测试环境里没有
pub(crate) fn hwnd(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// 改窗口的位置、大小、显示,要等手头的事做完:系统会马上回头通知窗口,
/// 这时界面库还占着它,通知会丢,窗口就按旧的大小画
pub(crate) fn after(cx: &App, f: impl FnOnce() + 'static) {
    cx.spawn(async move |_| f()).detach();
}

/// 弹窗
pub(crate) struct Popup {
    main: Entity<MainWindow>,
    /// 正在选推迟多久的任务
    later: Option<String>,
    height: Option<Pixels>,
    _sub: Subscription,
}

impl MainWindow {
    /// 开始弹提醒(测试里不自动开)
    pub(crate) fn start_reminders(&mut self, cx: &mut Context<Self>) {
        self.reminding = true;
        self.check_alerts(cx);
    }

    /// 时间到了,或任务有变化
    pub(crate) fn check_alerts(&mut self, cx: &mut Context<Self>) {
        if !self.reminding {
            return;
        }
        let alerts = self.model.alerts(self.now, self.settings.now.all_day());
        let fresh = alerts.iter().any(|a| !self.alerts.contains(a));
        self.alerts = alerts;
        if fresh && self.settings.now.chime && !cfg!(test) {
            ::platform::win::chime();
        }
        if self.alerts.is_empty() {
            if let Some(p) = self.popup.take() {
                cx.defer(move |cx| {
                    let _ = p.update(cx, |_, window, _| window.remove_window());
                });
            }
        } else if self.popup.is_none() && !self.popup_opening {
            // 画弹窗时要读主窗口的数据,等手头的改动做完再开
            self.popup_opening = true;
            let main = cx.entity();
            cx.defer(move |cx| {
                let popup = if main.read(cx).alerts.is_empty() { None } else { open_popup(main.clone(), cx) };
                main.update(cx, |this, _| {
                    this.popup = popup;
                    this.popup_opening = false;
                });
            });
        }
        cx.notify();
    }

    /// 在提醒里点了"完成"
    pub(crate) fn finish_alert(&mut self, a: &Alert, cx: &mut Context<Self>) {
        let Some(t) = self.model.task(&a.task).cloned() else { return };
        let edits = self.model.finish(&a.task, Some(a.on), self.clock_ms());
        if self.edit_with_undo(edits, Model::restore(&t), self.done_text(&t, Some(a.on)), cx) {
            self.cheer(Sound::Task);
        }
    }

    /// 从提醒跳到任务:显示主窗口,打开它所在的清单和详情,滚动到它
    pub(crate) fn locate(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.model.task(id) else { return };
        let list = t.list.clone();
        let folder = self.model.list(&list).map(|l| l.folder.clone()).unwrap_or_default();
        self.form = None;
        self.asking = None;
        self.screen = Screen::Tasks;
        self.open_folder(&folder, cx);
        self.show_view(View::List(list), window, cx);
        self.open_task(id, window, cx);
        self.scroll_to = Some(id.to_string());
        self.edit(Model::dismiss(id, self.clock()), cx);
        self.reveal(window, cx);
    }

    /// 把主窗口显示出来(可能最小化了,或藏在托盘里)
    pub(crate) fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = hwnd(window) {
            window.activate_window();
            after(cx, move || {
                ::platform::win::show(h);
            });
        }
        cx.notify();
    }

    /// 点了关闭:留在托盘里继续提醒,返回 `false`;不留时返回 `true`,接着退出
    pub(crate) fn closing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // 先保存没保存的文字
        self.close_detail(cx);
        let Some(tray) = self.tray.as_ref().filter(|_| self.settings.now.keep_running) else { return true };
        let Some(h) = hwnd(window) else { return true };
        after(cx, move || ::platform::win::hide(h));
        if !self.settings.now.told_tray {
            tray.notify(APP_NAME, "还在后台运行，到时间会提醒你。点托盘图标打开，右键可以退出。");
            self.change_settings(cx, |s: &mut Settings| s.told_tray = true);
        }
        false
    }

    pub(crate) fn quit(&mut self, cx: &mut Context<Self>) {
        self.close_detail(cx);
        self.api.server = None;
        self.stop_sync();
        // 先去掉托盘图标,不然它会留到鼠标划过才消失
        self.tray = None;
        self.swap_on_quit();
        cx.quit();
    }

    /// 登记托盘图标。登记不了时关窗口就是退出,和没有托盘一样
    pub(crate) fn start_tray(&mut self, cx: &mut Context<Self>) {
        use ::platform::tray::{Tray, TrayEvent};
        let (tx, rx) = async_channel::unbounded();
        match Tray::start(APP_NAME, move |e| {
            let _ = tx.send_blocking(e);
        }) {
            Ok(t) => self.tray = Some(t),
            Err(e) => {
                eprintln!("{APP_NAME}:{e}");
                return;
            }
        }
        let window = self.window;
        cx.spawn(async move |this, cx| {
            while let Ok(e) = rx.recv().await {
                let Some(this) = this.upgrade() else { break };
                let _ = window.update(cx, |_, window, cx| {
                    this.update(cx, |this, cx| match e {
                        TrayEvent::Open => this.reveal(window, cx),
                        TrayEvent::Add => {
                            this.on_new(&NewTask, window, cx);
                            this.reveal(window, cx);
                        }
                        TrayEvent::Quit => this.quit(cx),
                    })
                });
            }
        })
        .detach();
    }
}

fn open_popup(main: Entity<MainWindow>, cx: &mut App) -> Option<AnyWindowHandle> {
    let area = cx.primary_display().map(|d| d.visible_bounds()).unwrap_or_default();
    // 先估一个高度,画出来后按内容改
    let size = size(px(WIDTH), px(170.));
    let origin = point(area.right() - size.width - px(MARGIN), area.bottom() - size.height - px(MARGIN));
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds { origin, size })),
        titlebar: None,
        // 不打断正在做的事
        focus: false,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    let opened = gpui_kit::open_window(options, cx, |_, cx| {
        cx.new(|cx| {
            let sub = cx.observe(&main, |_, _, cx| cx.notify());
            Popup { main: main.clone(), later: None, height: None, _sub: sub }
        })
    });
    match opened {
        Ok((window, _)) => {
            let _ = window.update(cx, |_, window, cx| {
                window.set_window_title("轻语清单提醒");
                if let (Some(h), true) = (hwnd(window), main.read(cx).look.radius > px(0.)) {
                    after(cx, move || ::platform::win::round_corners(h));
                }
                // 用 Alt+F4 之类的办法关:等于都点了"知道了"
                window.on_window_should_close(cx, move |_, cx| {
                    main.update(cx, |m, cx| {
                        let now = m.clock();
                        let all = m.alerts.iter().flat_map(|a| Model::dismiss(&a.task, now)).collect();
                        m.edit(all, cx);
                    });
                    false
                });
            });
            Some(window)
        }
        Err(e) => {
            eprintln!("{APP_NAME}：提醒窗口打不开：{e}");
            None
        }
    }
}

impl Popup {
    /// 内容的高度变了:窗口跟着变,仍然贴着右下角
    fn fit(&mut self, h: Pixels, window: &Window, cx: &App) {
        let h = h.min(px(MAX_HEIGHT));
        if self.height == Some(h) {
            return;
        }
        self.height = Some(h);
        if let Some(w) = hwnd(window) {
            let k = window.scale_factor();
            after(cx, move || ::platform::win::dock(w, (WIDTH * k).round() as i32, (f32::from(h) * k).ceil() as i32, (MARGIN * k) as i32));
        }
    }

    fn act(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut MainWindow, &mut Context<MainWindow>)) {
        self.main.update(cx, f);
    }

    fn open(&self, id: &str, cx: &mut Context<Self>) {
        let (main, id) = (self.main.clone(), id.to_string());
        let window = main.read(cx).window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| main.update(cx, |m, cx| m.locate(&id, window, cx)));
        });
    }

    fn card(&self, m: &MainWindow, a: &Alert, first: bool, cx: &Context<Self>) -> Option<Div> {
        let look = &m.look;
        let t = m.model.task(&a.task)?;
        let id = t.id.clone();
        let when = if t.time.is_some() { moment_text(a.on, m.today) } else { plan::view::due_text(a.on.date(), m.today) };
        let mut head = vec![when];
        head.extend(t.repeat.map(|r| r.text()));
        if t.list != INBOX {
            head.push(m.model.list_label(&t.list));
        }
        let missed = (m.now - a.fired).num_minutes() > MISSED_MINUTES;
        let note: String = t.note.lines().map(str::trim).filter(|l| !l.is_empty()).take(3).collect::<Vec<_>>().join("\n");
        let step = t.steps.iter().find(|s| !s.done).map(|s| {
            let (a, b) = t.progress();
            format!("子任务 {a}/{b}，接下来：{}", s.title)
        });
        let hover = look.paper_hover;
        let key = |s: &str| SharedString::from(format!("{s}-{id}"));
        let choosing = self.later.as_ref() == Some(&id);
        // 循环的任务可以只跳过这一次
        let skip = t.repeat.map(|r| match (a.on.date() - m.today).num_days() {
            0 if !r.unit.within_day() => "今天不做",
            1 if !r.unit.within_day() => "明天不做",
            _ => "跳过这次",
        });

        let text = v_flex()
            .id(key("alert-open"))
            .test_support()
            .flex_1()
            .min_w_0()
            .gap(px(3.))
            .px(px(6.))
            .py(px(4.))
            .rounded(look.radius)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(div().text_size(px(12.)).text_color(if missed { look.danger } else { look.paper_muted }).truncate().child(if missed {
                format!("{} · 错过了 {} 的提醒", head.join(" · "), moment_text(a.fired, m.today))
            } else {
                head.join(" · ")
            }))
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(t.title.clone()))
            .children(step.map(|s| div().text_size(px(12.5)).text_color(look.paper_muted).truncate().child(s)))
            .when(!note.is_empty(), |el| el.child(div().text_size(px(12.5)).text_color(look.paper_muted).line_clamp(3).child(note)))
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| this.open(&id, cx)
            }));

        let mut buttons = h_flex().px(px(6.)).gap(px(6.)).child(text_btn(key("alert-done"), "完成", BtnKind::Primary, true, look).on_click(cx.listener({
            let a = a.clone();
            move |this, _, _, cx| this.act(cx, |m, cx| m.finish_alert(&a, cx))
        })));
        buttons = buttons.child(text_btn(key("alert-later"), if choosing { "推迟多久？" } else { "推迟" }, BtnKind::Plain, true, look).on_click(cx.listener({
            let id = id.clone();
            move |this, _, _, cx| {
                this.later = if this.later.as_ref() == Some(&id) { None } else { Some(id.clone()) };
                cx.notify();
            }
        })));
        if let Some(label) = skip {
            let a = a.clone();
            buttons = buttons.child(
                text_btn(key("alert-skip"), label, BtnKind::Plain, true, look)
                    .on_click(cx.listener(move |this, _, _, cx| this.act(cx, |m, cx| m.skip(&a.task, Some(a.on), cx)))),
            );
        }
        let mut card = v_flex()
            .w_full()
            .p(px(10.))
            .gap(px(8.))
            .when(!first, |el| el.border_t_1().border_color(look.row_line))
            .child(
                h_flex()
                    .items_start()
                    .gap(px(4.))
                    .child(text)
                    .child(icon_btn(key("alert-close"), Lucide::X, "知道了", look.paper_muted, look).on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            this.act(cx, |m, cx| {
                                m.edit(Model::dismiss(&id, m.clock()), cx);
                            })
                        }
                    }))),
            )
            .child(buttons);
        if choosing {
            let mut row = h_flex().px(px(6.)).gap(px(5.)).flex_wrap();
            for (later, name, text) in LATER {
                let id = id.clone();
                row = row.child(chip(key(name), text, false, look).on_click(cx.listener(move |this, _, _, cx| {
                    this.later = None;
                    this.act(cx, |m, cx| m.remind_later(&id, later, cx));
                })));
            }
            card = card.child(row);
        }
        Some(card)
    }
}

impl Render for Popup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let me = cx.entity().downgrade();
        let m = self.main.read(cx);
        let look = m.look.clone();
        let n = m.alerts.len();
        let cards: Vec<Div> = m.alerts.iter().enumerate().filter_map(|(i, a)| self.card(m, a, i == 0, cx)).collect();
        let list = v_flex()
            .w_full()
            .flex_shrink_0()
            .child(
                h_flex()
                    .px(px(16.))
                    .pt(px(10.))
                    .gap(px(5.))
                    .items_center()
                    .text_size(px(12.))
                    .text_color(look.link)
                    .child(Icon::new(Lucide::Bell).with_size(px(13.)))
                    .child(if n > 1 { format!("{n} 个提醒") } else { "提醒".to_string() }),
            )
            .children(cards)
            .on_prepaint(move |b, window, cx| {
                // 加上下的边框
                let h = b.size.height + px(2.);
                window.defer(cx, move |window, cx| {
                    let _ = me.update(cx, |this, cx| this.fit(h, window, cx));
                });
            });
        div()
            .relative()
            .size_full()
            .bg(look.paper_bg)
            .text_color(look.paper_text)
            .font_family(look.font.clone())
            .text_size(px(14.))
            .border_1()
            .border_color(look.paper_line)
            .child(div().size_full().overflow_y_scrollbar().child(list))
            .child(div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(look.mark))
    }
}
