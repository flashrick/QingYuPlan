//! 设置页:通用、外观、提醒、同步、接口、关于。

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::time_field::TimeField;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use theme::{PRESET_COUNT, Theme};

use crate::sidebar::nav_row;
use crate::theme_ui::{BtnKind, Look, text_btn};
use crate::window::{MainWindow, Screen, Sound, Tab};

const TABS: [(Tab, &str, Lucide, &str); 6] = [
    (Tab::General, "tab-general", Lucide::SlidersHorizontal, "通用"),
    (Tab::Look, "tab-look", Lucide::Palette, "外观"),
    (Tab::Remind, "tab-remind", Lucide::Bell, "提醒"),
    (Tab::Sync, "tab-sync", Lucide::Cloud, "同步"),
    (Tab::Api, "tab-api", Lucide::Plug, "接口"),
    (Tab::About, "tab-about", Lucide::Info, "关于"),
];

/// 主题的小样:外壳、纸、几行"任务"
fn swatch(t: &Theme) -> Div {
    let l = Look::new(t);
    let card = t.shape.paper_card.is_some();
    let r = px((t.shape.control_radius * 0.6).min(6.));
    let bar = |w: f32, c: Hsla| div().h(px(4.)).w(relative(w)).rounded(r).bg(c);
    let task = |w: f32, on: bool| {
        let dot = div().size(px(8.)).flex_shrink_0().border_1().border_color(if on { l.mark } else { l.paper_muted });
        let dot = if t.shape.control_radius > 0. { dot.rounded_full() } else { dot };
        h_flex().gap(px(5.)).items_center().child(dot.when(on, |d| d.bg(l.mark))).child(bar(w, if on { l.row_line } else { l.paper_text.opacity(0.6) }))
    };
    h_flex()
        .h(px(74.))
        .w_full()
        .items_start()
        .bg(l.shell_bg)
        .child(
            v_flex()
                .w(relative(0.32))
                .h_full()
                .p(px(7.))
                .gap(px(6.))
                .child(bar(0.8, l.shell_text.opacity(0.6)))
                .child(div().h(px(9.)).w_full().rounded(r).bg(l.accent))
                .child(bar(0.65, l.shell_text.opacity(0.35)))
                .child(bar(0.75, l.shell_text.opacity(0.35))),
        )
        .child(
            v_flex()
                .flex_1()
                .h_full()
                .when(card, |el| el.pt(px(5.)).pr(px(5.)).pb(px(5.)))
                .child(
                    v_flex()
                        .size_full()
                        .p(px(8.))
                        .gap(px(8.))
                        .bg(l.paper_bg)
                        .when(card, |el| el.rounded(r).border_1().border_color(l.paper_line))
                        .when(!card, |el| el.border_l_1().border_color(l.shell_line))
                        .child(bar(0.5, l.paper_text))
                        .child(task(0.6, true))
                        .child(task(0.75, false)),
                ),
        )
}

impl MainWindow {
    pub(crate) fn render_settings_nav(&self, tab: Tab, cx: &mut Context<Self>) -> impl IntoElement {
        let mut nav = v_flex().w(px(216.)).h_full().flex_shrink_0().px(px(8.)).pt(px(4.)).gap(px(1.));
        for (t, id, icon, name) in TABS {
            nav = nav.child(nav_row(id, icon, name.into(), 0, t == tab, &self.look).on_click(cx.listener(move |this, _, _, cx| {
                this.screen = Screen::Settings(t);
                cx.notify();
            })));
        }
        nav
    }

    pub(crate) fn render_settings(&self, tab: Tab, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let title = TABS.iter().find(|t| t.0 == tab).map_or("", |t| t.3);
        let content = match tab {
            Tab::General => self.render_general(cx).into_any_element(),
            Tab::Look => self.render_themes(cx).into_any_element(),
            Tab::Remind => self.render_remind_settings(cx).into_any_element(),
            Tab::Sync => self.render_sync(cx).into_any_element(),
            Tab::Api => self.render_api(cx).into_any_element(),
            Tab::About => self.render_about(cx).into_any_element(),
        };
        div().size_full().min_w_0().text_color(look.paper_text).child(
            div().size_full().overflow_y_scrollbar().child(
                v_flex()
                    .p(px(24.))
                    .gap(px(16.))
                    .child(
                        div()
                            .text_size(px((look.theme.shape.head_size * 0.72).clamp(22., 32.)))
                            .font_family(look.head_font.clone())
                            .font_weight(look.head_weight)
                            .child(title),
                    )
                    .child(content),
            ),
        )
    }

    fn render_themes(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let now = look.theme.number;
        let mut page = v_flex().gap(px(10.));
        let mut style = None;
        let mut row: Option<Div> = None;
        for n in 1..=PRESET_COUNT {
            let Some(t) = Theme::preset(n) else { continue };
            // 每种风格一行,四款配色
            if style != Some(t.shape.id) {
                page = page.children(row.take());
                page = page.child(div().pt(px(6.)).text_size(px(12.)).text_color(look.paper_muted).child(t.shape.name));
                style = Some(t.shape.id);
            }
            let on = n == now;
            let card = v_flex()
                .id(SharedString::from(format!("theme-{n}")))
                .test_support()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .rounded(look.radius)
                .border_2()
                .border_color(if on { look.mark } else { look.row_line })
                .cursor_pointer()
                .child(swatch(&t))
                .child(
                    h_flex()
                        .px(px(8.))
                        .py(px(5.))
                        .items_center()
                        .text_size(px(12.))
                        .child(div().flex_1().truncate().child(SharedString::from(t.display_name())))
                        .when(on, |el| el.child(Icon::new(Lucide::Check).with_size(px(13.)).text_color(look.mark))),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.set_theme(n, cx)));
            row = Some(row.take().unwrap_or_else(|| h_flex().gap(px(10.)).w_full()).child(card));
        }
        page.children(row)
    }

    /// 一行设置:左边标题和说明,右边是控件
    pub(crate) fn setting(&self, title: impl Into<SharedString>, about: impl Into<SharedString>, control: impl IntoElement) -> Div {
        let look = &self.look;
        h_flex()
            .max_w(px(640.))
            .min_h(px(56.))
            .py(px(8.))
            .gap(px(24.))
            .items_center()
            .border_b_1()
            .border_color(look.row_line)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(div().text_size(px(14.)).child(title.into()))
                    .child(div().text_size(px(12.)).text_color(look.paper_muted).child(about.into())),
            )
            .child(control)
    }

    /// 能开关的一行:点哪里都行
    pub(crate) fn toggle(&self, id: &'static str, on: bool, title: &'static str, about: &'static str, cx: &mut Context<Self>, flip: fn(&mut Self, &mut Context<Self>)) -> impl IntoElement {
        let switch = Switch::new(SharedString::from(format!("{id}-switch"))).checked(on).accessibility_label(title).on_click(cx.listener(move |this, _: &bool, _, cx| {
            cx.stop_propagation();
            flip(this, cx);
        }));
        self.setting(title, about, switch).id(id).test_support().cursor_pointer().on_click(cx.listener(move |this, _, _, cx| flip(this, cx)))
    }

    fn render_general(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let s = &self.settings.now;
        v_flex()
            .child(self.toggle("set-cheer", s.cheer, "完成任务时播放音效", "勾掉任务和子任务时响一声，打开时会试听", cx, |this, cx| {
                this.change_settings(cx, |s| s.cheer = !s.cheer);
                this.cheer(Sound::Task);
            }))
            .child(self.toggle("set-keep", s.keep_running, "关闭窗口后留在托盘", "继续按时提醒。右键托盘图标可以退出，退出后就不会提醒了", cx, |this, cx| {
                this.change_settings(cx, |s| s.keep_running = !s.keep_running)
            }))
            .child(self.toggle("set-autostart", self.autostart, "开机时在后台启动", "不显示窗口，只待在托盘里，不用记得打开它", cx, Self::toggle_autostart))
            .child(self.toggle("set-auto-update", s.auto_update, "自动更新", "每 6 小时到 GitHub 看一次，有新版本就下载好，等你关掉窗口后换上。只发送程序的版本号", cx, |this, cx| {
                this.change_settings(cx, |s| s.auto_update = !s.auto_update)
            }))
            .child(self.setting(
                "一直显示托盘图标",
                "Windows 会把新图标收进任务栏右边的 ^ 里。在“其他系统托盘图标”中打开轻语清单，它就会一直显示",
                text_btn("open-taskbar", "打开任务栏设置", BtnKind::Plain, true, look).on_click(|_, _, cx| cx.open_url("ms-settings:taskbar")),
            ))
    }

    fn render_remind_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let s = &self.settings.now;
        v_flex()
            .child(self.setting(
                "全天任务的提醒时间",
                "只有日期、没有具体时间的任务，按这个时间提醒",
                div().id("remind-at").test_support().w(px(84.)).child(TimeField::new(&self.remind_at).w_full()),
            ))
            .child(self.toggle("set-chime", s.chime, "提醒时播放提示音", "用 Windows 的提示音", cx, |this, cx| this.change_settings(cx, |s| s.chime = !s.chime)))
    }

    fn toggle_autostart(&mut self, cx: &mut Context<Self>) {
        let on = !self.autostart;
        // 测试模式不碰注册表
        let done = if self.test_mode {
            Ok(())
        } else {
            std::env::current_exe().map_err(|e| e.to_string()).and_then(|exe| ::platform::autostart::set(on, &exe))
        };
        match done {
            Ok(()) => self.autostart = on,
            Err(e) => self.error = Some(e.into()),
        }
        cx.notify();
    }

    fn render_about(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let p = |s: String| div().text_size(px(13.)).text_color(look.paper_muted).child(SharedString::from(s));
        let key = |k: &'static str, what: &'static str| {
            h_flex().h(px(26.)).items_center().gap(px(12.)).text_size(px(13.)).child(
                h_flex().w(px(110.)).child(
                    div().px(px(7.)).py(px(1.)).rounded(px(4.)).border_1().border_color(look.row_line).bg(look.paper_hover).text_size(px(12.)).child(k),
                ),
            ).child(what)
        };
        v_flex()
            .gap(px(8.))
            .child(self.render_update(cx))
            .child(p("使用 MIT 许可。".into()))
            .child(p(format!("数据保存在 {}", self.data_dir())))
            .child(p("主题的配色和同步方式来自轻语词典。界面字体 Inter、Nunito 使用 SIL OFL 1.1 许可。".into()))
            .child(p("搜索在本机运行，任务内容不会为此上传。语义模型 bge-small-zh-v1.5 来自北京智源研究院（BAAI），MIT 许可。".into()))
            .child(div().pt(px(12.)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("快捷键"))
            .child(key("Ctrl + N", "添加任务"))
            .child(key("Ctrl + F", "搜索"))
            .child(key("Ctrl + D", "给选中的任务选日期"))
            .child(key("Ctrl + Z", "撤销上一步"))
            .child(key("↑  ↓", "在列表里移动"))
            .child(key("空格", "完成选中的任务"))
            .child(key("Enter", "打开详情"))
            .child(key("Delete", "删除选中的任务"))
            .child(key("Ctrl + ,", "设置"))
            .child(key("Esc", "关闭详情、清空搜索、离开设置"))
    }

    fn data_dir(&self) -> String {
        self.settings.dir().display().to_string()
    }
}
