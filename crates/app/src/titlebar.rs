//! 自绘的标题栏:主题的装饰、名字、同步状态、设置,以及窗口按钮。
//!
//! 不用组件库的标题栏:它的窗口按钮取正文色,在"外壳深、纸浅"的主题(宝石蓝、深潭青、信号绿)上看不清。

use std::sync::{Arc, LazyLock};

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::{Icon, Sizable as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use theme::Decoration;

use crate::theme_ui::icon_btn;
use crate::window::{MainWindow, Screen, Tab};

pub const APP_NAME: &str = "轻语清单";
pub(crate) const HEIGHT: Pixels = px(38.);
/// 程序的标志,由 tools/gen_icon.py 生成。颜色是固定的,不跟主题走
static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| Arc::new(Image::from_bytes(ImageFormat::Svg, include_bytes!("../../../docs/logo.svg").to_vec())));

/// 标题栏里能点的东西要挡住下面的拖动区,否则点击会被当成拖窗口
fn no_drag(el: impl IntoElement) -> Div {
    div().occlude().child(el)
}

impl MainWindow {
    pub(crate) fn render_titlebar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        let in_settings = matches!(self.screen, Screen::Settings(_));
        let deco = match look.theme.shape.decoration {
            Decoration::None => None,
            Decoration::SignalDot => Some(div().size(px(7.)).rounded_full().bg(look.accent).into_any_element()),
            Decoration::Flower => Some(div().text_size(px(14.)).text_color(look.accent).child("✿").into_any_element()),
        };
        let (icon, tip, warn) = self.sync_badge();
        let sync_color = if warn { look.accent } else { look.shell_muted };
        let syncing = self.sync_on();

        let control = |id: &'static str, icon: Lucide, area: WindowControlArea| {
            let close = area == WindowControlArea::Close;
            let hover = look.shell_hover;
            div()
                .id(id)
                .flex()
                .items_center()
                .justify_center()
                .w(px(44.))
                .h_full()
                .text_color(look.shell_text)
                .hover(move |s| if close { s.bg(rgb(0xC42B1C)).text_color(rgb(0xFFFFFF)) } else { s.bg(hover) })
                .window_control_area(area)
                .child(Icon::new(icon).with_size(px(14.)))
        };
        let zoomed = window.is_maximized();
        // 拖动区不能包住窗口按钮:系统问鼠标下面是什么时,先答的是外层,点按钮就成了拖窗口
        let drag = h_flex()
            .id("titlebar-drag")
            .flex_1()
            .min_w_0()
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(px(14.))
                    .gap(px(7.))
                    .items_center()
                    .when(in_settings, |el| {
                        el.child(no_drag(
                            icon_btn("leave-settings", Lucide::ArrowLeft, "返回", look.shell_text, look)
                                .on_click(cx.listener(|this, _, window, cx| this.leave_settings(window, cx))),
                        ))
                    })
                    .when(!in_settings, |el| el.child(img(LOGO.clone()).size(px(18.)).flex_shrink_0()))
                    .child(
                        div()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(look.shell_text)
                            .child(if in_settings { "设置" } else { APP_NAME }),
                    )
                    .children(deco),
            )
            .child(
                h_flex()
                    .h_full()
                    .gap(px(2.))
                    .pr(px(6.))
                    .items_center()
                    .when(!in_settings, |el| {
                        el.children(self.update_badge(cx).map(no_drag)).when(syncing, |el| {
                            el.child(no_drag(
                                icon_btn("sync-badge", icon, tip, sync_color, look)
                                    .on_click(cx.listener(|this, _, window, cx| this.open_settings(Tab::Sync, window, cx))),
                            ))
                        })
                        .child(no_drag(
                            icon_btn("open-settings", Lucide::Settings, "设置（Ctrl+,）", look.shell_muted, look)
                                .on_click(cx.listener(|this, _, window, cx| this.open_settings(Tab::General, window, cx))),
                        ))
                    }),
            );
        h_flex()
            .id("titlebar")
            .w_full()
            .h(HEIGHT)
            .flex_shrink_0()
            .bg(look.shell_bg)
            .child(drag)
            .child(control("win-min", Lucide::Minus, WindowControlArea::Min))
            .child(control("win-max", if zoomed { Lucide::Copy } else { Lucide::Square }, WindowControlArea::Max))
            .child(control("win-close", Lucide::X, WindowControlArea::Close))
    }
}
