//! 把主题数据应用到 gpui 组件库,并给自绘界面提供颜色和常用的小部件。
//!
//! 界面代码里不写死颜色、字体、圆角,一律从这里取。

use std::collections::HashSet;
use std::sync::OnceLock;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::ObservedElement;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::menu::DropdownMenu;
use gpui_kit::component::{Icon, Selectable, Sizable as _, Theme as KitTheme};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use theme::{MUTED_MIN_CONTRAST, Rgb, Theme};

/// 带编号的小部件;测试时能按编号找到
pub type Node = ObservedElement<Stateful<Div>>;

pub fn hsla(c: Rgb) -> Hsla {
    rgb(c.0).into()
}

pub fn alpha(c: Rgb, a: f32) -> Hsla {
    let mut h = hsla(c);
    h.a = a;
    h
}

/// 出错、过期、删除用的红
const DANGER: Rgb = Rgb(0xD83A2E);

/// 自绘部分用到的颜色和尺寸,由主题算出。`shell_*` 用在标题栏和侧栏,`paper_*` 用在任务区。
#[derive(Clone)]
pub struct Look {
    pub theme: Theme,
    pub shell_bg: Hsla,
    pub shell_text: Hsla,
    pub shell_muted: Hsla,
    pub shell_line: Hsla,
    pub shell_hover: Hsla,
    pub paper_bg: Hsla,
    pub paper_text: Hsla,
    pub paper_muted: Hsla,
    pub paper_line: Hsla,
    /// 任务之间的细线:比 `paper_line` 淡(瑞士排版的线是正文的黑色,每行一条会太重)
    pub row_line: Hsla,
    pub paper_hover: Hsla,
    /// 侧栏上的强调色和它上面的文字
    pub accent: Hsla,
    pub accent_on: Hsla,
    pub accent_soft: Hsla,
    /// 任务区里的强调色:图形用
    pub mark: Hsla,
    /// 任务区里的强调色:文字用,保证看得清
    pub link: Hsla,
    pub mark_soft: Hsla,
    pub danger: Hsla,
    /// 红底上的字
    pub danger_on: Hsla,
    /// 没勾的勾选框的边:比弱化文字轻,但仍看得清
    pub check_line: Hsla,
    /// 对话框后面盖住窗口的一层
    pub overlay: Hsla,
    pub radius: Pixels,
    pub button_radius: Pixels,
    pub line: Pixels,
    pub font: SharedString,
    pub head_font: SharedString,
    pub head_weight: FontWeight,
}

fn danger(theme: &Theme) -> Rgb {
    let p = &theme.palette;
    DANGER.readable_on(p.paper_bg, p.paper_text, 4.5)
}

/// 纸的底色和字色里,在红底上更清楚的那个
fn danger_on(theme: &Theme) -> Rgb {
    let (p, d) = (&theme.palette, danger(theme));
    if d.contrast(p.paper_bg) >= d.contrast(p.paper_text) { p.paper_bg } else { p.paper_text }
}

impl Look {
    pub fn new(theme: &Theme) -> Self {
        let p = &theme.palette;
        let s = &theme.shape;
        Look {
            theme: theme.clone(),
            shell_bg: hsla(p.shell_bg),
            shell_text: hsla(p.shell_text),
            shell_muted: hsla(p.shell_muted.readable_on(p.shell_bg, p.shell_text, MUTED_MIN_CONTRAST)),
            shell_line: hsla(p.shell_line),
            shell_hover: alpha(p.shell_text, 0.07),
            paper_bg: hsla(p.paper_bg),
            paper_text: hsla(p.paper_text),
            paper_muted: hsla(p.paper_muted.readable_on(p.paper_bg, p.paper_text, MUTED_MIN_CONTRAST)),
            paper_line: hsla(p.paper_line),
            row_line: hsla(p.paper_bg.mix(p.paper_text, 0.13)),
            paper_hover: alpha(p.paper_text, 0.05),
            accent: hsla(p.accent),
            accent_on: hsla(p.accent_on),
            accent_soft: alpha(p.accent, 0.15),
            mark: hsla(p.accent_paper()),
            link: hsla(p.accent_paper().readable_on(p.paper_bg, p.paper_text, 4.5)),
            mark_soft: alpha(p.accent_paper(), 0.11),
            danger: hsla(danger(theme)),
            danger_on: hsla(danger_on(theme)),
            check_line: hsla(p.paper_bg.mix(p.paper_text, 0.2).readable_on(p.paper_bg, p.paper_text, 3.)),
            overlay: black().opacity(if p.paper_is_dark() { 0.55 } else { 0.35 }),
            radius: px(s.control_radius),
            button_radius: px(s.button_radius),
            line: px(s.line_width),
            font: pick_font(&s.ui_font).into(),
            head_font: pick_font(&s.head_font).into(),
            head_weight: FontWeight(s.head_weight as f32),
        }
    }

    pub fn dashed(&self) -> bool {
        self.theme.shape.line_dashed
    }
}

/// 本机已有的字体族(含打包注册的),启动时取一次
static AVAILABLE: OnceLock<HashSet<String>> = OnceLock::new();

/// 启动时调用一次(创建窗口之前):从内存注册打包的字体,记下本机有哪些字体。
pub fn register_fonts(cx: &mut App) {
    let data: Vec<std::borrow::Cow<'static, [u8]>> = theme::fonts::ALL.iter().map(|f| f.data.into()).collect();
    if let Err(e) = cx.text_system().add_fonts(data) {
        eprintln!("注册打包的字体失败: {e}");
    }
    let _ = AVAILABLE.set(cx.text_system().all_font_names().into_iter().map(|n| n.to_lowercase()).collect());
}

/// 字体列表里第一个本机有的;都没有时用 Segoe UI
fn pick_font(list: &str) -> String {
    let available = AVAILABLE.get();
    list.split(',')
        .map(str::trim)
        .find(|f| !f.is_empty() && available.is_some_and(|a| a.contains(&f.to_lowercase())))
        .unwrap_or("Segoe UI")
        .to_string()
}

/// 把主题应用到组件库的全局主题上。组件库的控件(输入框、日历、菜单)都放在"纸"上,用纸的颜色。
pub fn apply(theme: &Theme, cx: &mut App) {
    let look = Look::new(theme);
    let theme = theme.clone();
    // 必须走 `Theme::update`:组件库把颜色存了两份,直接改全局主题只会改到其中一份
    KitTheme::update(cx, move |t| edit(t, &theme, &look));
}

fn edit(t: &mut KitTheme, theme: &Theme, look: &Look) {
    let p = &theme.palette;
    t.font_family = look.font.clone();
    // 组件库的尺寸都按它的倍数算,16 才是它们设计时的大小。界面自己的文字在各窗口最外层另设
    t.font_size = px(16.);
    t.radius = look.radius;
    t.radius_lg = look.radius;
    t.shadow = false;
    let c = &mut t.colors;
    c.background = look.paper_bg;
    c.foreground = look.paper_text;
    c.muted = look.paper_hover;
    c.muted_foreground = look.paper_muted;
    c.border = look.row_line;
    c.input = look.row_line;
    c.ring = look.mark;
    c.caret = look.mark;
    c.selection = alpha(p.accent_paper(), 0.25);
    // 停留、按下时向字色靠一点,点了看得出来
    let mark = p.accent_paper();
    let (hover, active) = (hsla(mark.mix(p.paper_bg, 0.10)), hsla(mark.mix(p.paper_bg, 0.18)));
    c.primary = look.mark;
    c.primary_hover = hover;
    c.primary_active = active;
    let red = danger(theme);
    c.danger = look.danger;
    c.danger_hover = hsla(red.mix(danger_on(theme), 0.10));
    c.danger_active = hsla(red.mix(danger_on(theme), 0.18));
    c.danger_foreground = look.danger_on;
    c.button_danger = c.danger;
    c.button_danger_hover = c.danger_hover;
    c.button_danger_active = c.danger_active;
    c.button_danger_foreground = look.danger_on;
    c.overlay = look.overlay;
    c.primary_foreground = look.paper_bg;
    c.switch = alpha(p.paper_text, 0.25);
    c.accent = look.paper_hover;
    c.accent_foreground = look.paper_text;
    c.secondary = look.paper_bg;
    c.secondary_hover = look.paper_hover;
    c.secondary_active = alpha(p.paper_text, 0.1);
    c.secondary_foreground = look.paper_text;
    // 组件库的按钮(清单选择、日历里的翻页)有自己的一组颜色,不设就是默认的浅色主题
    for (bg, hover, active, fg) in [
        (&mut c.button, &mut c.button_hover, &mut c.button_active, &mut c.button_foreground),
        (&mut c.button_secondary, &mut c.button_secondary_hover, &mut c.button_secondary_active, &mut c.button_secondary_foreground),
    ] {
        (*bg, *hover, *active, *fg) = (look.paper_bg, look.paper_hover, alpha(p.paper_text, 0.1), look.paper_text);
    }
    c.button_primary = look.mark;
    c.button_primary_hover = hover;
    c.button_primary_active = active;
    c.button_primary_foreground = look.paper_bg;
    c.popover = look.paper_bg;
    c.popover_foreground = look.paper_text;
    c.scrollbar = alpha(p.paper_bg, 0.);
    c.scrollbar_thumb = alpha(p.paper_text, 0.2);
    c.scrollbar_thumb_hover = alpha(p.paper_text, 0.35);
    c.window_border = look.shell_line;
    c.link = look.link;
}

// ---------------------------------------------------------------- 小部件

/// 分隔线;可爱风是虚线。
/// 实线用有尺寸的色块画:只有边框、没有内容的元素,gpui 画出来的线会变细甚至看不见
pub fn rule(look: &Look) -> Div {
    let d = div().w_full().flex_shrink_0().h(look.line);
    if look.dashed() { d.border_t(look.line).border_color(look.paper_line).border_dashed() } else { d.bg(look.paper_line) }
}

/// 竖的分隔线
pub fn vrule(look: &Look) -> Div {
    let d = div().h_full().flex_shrink_0().w(look.line);
    if look.dashed() { d.border_l(look.line).border_color(look.paper_line).border_dashed() } else { d.bg(look.paper_line) }
}

/// 键盘走到它时画一圈边。都用 2px 的边占好位置,出现时不会挪动内容
pub fn focus_ring<E: InteractiveElement + Styled>(el: E, color: Hsla) -> E {
    el.tab_index(0).focus_visible(move |s| s.border_color(color))
}

/// 只有图标的按钮。`color`:图标的颜色,鼠标停留时底色是它的淡色
pub fn icon_btn(id: impl Into<ElementId>, icon: Lucide, tip: &'static str, color: Hsla, look: &Look) -> Node {
    let (mut hover, mut active) = (color, color);
    hover.a = 0.12;
    active.a = 0.22;
    let el = div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(tip)
        .flex()
        .items_center()
        .justify_center()
        .size(px(28.))
        .flex_shrink_0()
        .rounded(look.radius)
        .border_2()
        .border_color(transparent_black())
        .text_color(color)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .active(move |s| s.bg(active))
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .child(Icon::new(icon).with_size(px(16.)));
    focus_ring(el, color)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BtnKind {
    Primary,
    Plain,
    /// 没有边框的红字:清除
    Danger,
    /// 红底:确认删除
    Delete,
}

/// 文字按钮(放在"纸"上)
pub fn text_btn(id: impl Into<ElementId>, label: impl Into<SharedString>, kind: BtnKind, enabled: bool, look: &Look) -> Node {
    let (bg, fg, border) = match kind {
        BtnKind::Primary => (look.mark, look.paper_bg, look.mark),
        BtnKind::Plain => (look.paper_bg, look.paper_text, look.paper_muted.opacity(0.45)),
        BtnKind::Danger => (transparent_black(), look.danger, transparent_black()),
        BtnKind::Delete => (look.danger, look.danger_on, look.danger),
    };
    let label: SharedString = label.into();
    let el = div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label.clone())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .px(px(12.))
        .h(px(28.))
        .text_size(px(13.))
        .rounded(look.button_radius)
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .child(label);
    if !enabled {
        return el.opacity(0.45);
    }
    let ring = if kind == BtnKind::Primary { look.paper_text } else { look.mark };
    let el = focus_ring(el, ring).cursor_pointer();
    match kind {
        BtnKind::Plain => {
            let (h, a) = (look.paper_hover, look.paper_text.opacity(0.1));
            el.hover(move |s| s.bg(h)).active(move |s| s.bg(a))
        }
        BtnKind::Danger => {
            let (h, a) = (look.danger.opacity(0.1), look.danger.opacity(0.18));
            el.hover(move |s| s.bg(h)).active(move |s| s.bg(a))
        }
        BtnKind::Primary | BtnKind::Delete => el.hover(|s| s.opacity(0.88)).active(|s| s.opacity(0.75)),
    }
}

/// 圆的(瑞士排版是方的)勾选框
pub fn check(id: impl Into<ElementId>, done: bool, size: f32, look: &Look) -> Node {
    let mark = look.mark;
    let id: ElementId = id.into();
    let el = div()
        .id(id.clone())
        .test_support()
        .role(Role::CheckBox)
        .group("check")
        .flex()
        .items_center()
        .justify_center()
        .flex_shrink_0()
        .size(px(size))
        .border(px(1.5))
        .cursor_pointer();
    let el = if look.radius == px(0.) { el } else { el.rounded_full() };
    let tick = Icon::new(Lucide::Check).with_size(px(size - 6.));
    if done {
        el.bg(mark).border_color(mark).text_color(look.paper_bg).child(tick)
    } else {
        // 停留时先淡淡地显出勾,表示点下去就是完成
        el.border_color(look.check_line)
            .hover(move |s| s.border_color(mark))
            .child(div().invisible().group_hover("check", |s| s.visible()).text_color(mark.opacity(0.45)).child(tick))
    }
}

/// 可以点的小标签(推迟多久等)
pub fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, look: &Look) -> Node {
    let el = div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .px(px(10.))
        .h(px(28.))
        .text_size(px(13.))
        .rounded(look.button_radius)
        .border_1()
        .cursor_pointer()
        .child(label.into());
    if on {
        focus_ring(el.border_color(look.mark).bg(look.mark_soft).text_color(look.link), look.paper_text)
    } else {
        let h = look.paper_hover;
        focus_ring(el.border_color(look.row_line).hover(move |s| s.bg(h)), look.mark)
    }
}

/// 详情里的一行属性:图标加现在的值,整行都能点。用作弹层和菜单的触发器
#[derive(IntoElement)]
pub struct PropRow {
    base: Stateful<Div>,
    open: bool,
    hover: Hsla,
}

impl PropRow {
    pub fn new(id: &'static str, icon: Lucide, text: impl Into<SharedString>, color: Hsla, look: &Look) -> Self {
        let base = div()
            .id(id)
            .role(Role::Button)
            .flex()
            .items_center()
            .w_full()
            .h(px(32.))
            .pl(px(6.))
            .pr(px(34.))
            .gap(px(10.))
            .rounded(look.radius)
            .border_2()
            .border_color(transparent_black())
            .text_size(px(13.))
            .text_color(color)
            .cursor_pointer()
            .child(Icon::new(icon).with_size(px(16.)).flex_shrink_0())
            .child(div().flex_1().min_w_0().truncate().child(text.into()));
        PropRow { base: focus_ring(base, look.mark), open: false, hover: look.paper_hover }
    }
}

impl Styled for PropRow {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl InteractiveElement for PropRow {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl Selectable for PropRow {
    fn selected(mut self, on: bool) -> Self {
        self.open = on;
        self
    }
    fn is_selected(&self) -> bool {
        self.open
    }
}

impl DropdownMenu for PropRow {}

impl RenderOnce for PropRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let hover = self.hover;
        self.base.test_support().hover(move |s| s.bg(hover)).when(self.open, |el| el.bg(hover))
    }
}
