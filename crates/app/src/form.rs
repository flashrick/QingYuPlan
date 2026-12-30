//! 新建、编辑清单和文件夹的对话框:名字、emoji 头像、放在哪个文件夹。

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::Button;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::*;
use plan::view::View;
use plan::{Kind, Model};

use crate::db::new_id;
use crate::theme_ui::{BtnKind, Look, Node, focus_ring, text_btn};
use crate::window::MainWindow;

/// 能选的头像,按用途分组。不用 ❤ ☀ ✈ 这类也有黑白写法的符号:有的字体会画成黑色
const EMOJI: [(&str, &str); 7] = [
    ("常用", "⭐ 💖 🔥 ✅ 📌 🎯 💡 🚩 ⏰ 📅 📋 📝 📎 🔔 🔖 🗂️ 📦 🎁"),
    ("工作学习", "💼 💻 📊 📈 📞 📧 🖨️ 🏢 🤝 💰 🧾 📚 📖 🖍️ 🎓 🔬 🧪 🧮 🌐 🔩 🔧 🛠️ 🐞 🚀"),
    ("生活", "🏠 🛒 🧹 🧺 🛁 🛏️ 🔑 💊 🏥 🦷 👶 👨‍👩‍👧 💇 👗 👟 💄 💳 🏦 🚗 ⛽ 🔌 🪴 🎂 💍"),
    ("吃喝", "🍚 🍜 🍞 🍎 🥦 🥩 🥚 🥛 ☕ 🍵 🍺 🍰 🍳 🥗 🍲 🍓"),
    ("运动旅行", "🏃 🚴 🏊 🧘 💪 ⚽ 🏀 🏸 🛫 🚄 🧳 🗺️ 🏖️ 🏔️ 🏕️ 📷"),
    ("爱好", "🎮 🎬 🎵 🎸 🎨 🧩 🎲 📺 🎧 🎤 🧶 🎣"),
    ("自然", "🐱 🐶 🐟 🐦 🐼 🦊 🌸 🌻 🌲 🍀 🌞 🌙 🌧️ ⛄ 🌈 🌊"),
];

pub(crate) struct Form {
    kind: Kind,
    /// `None` = 新建
    id: Option<String>,
    pub input: Entity<InputState>,
    pub emoji: String,
    pub folder: String,
    /// 打开时的样子;没改过的点一下外面就关
    was: (String, String, String),
    /// 正在选头像
    picking: bool,
    focus: FocusHandle,
    _sub: Subscription,
}

impl MainWindow {
    /// 新建(`id` 是 `None`)或编辑。`folder`:新建的清单放在哪里
    pub(crate) fn open_form(&mut self, kind: Kind, id: Option<String>, folder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (name, emoji, folder) = match (&id, kind) {
            (Some(id), Kind::List) => self.model.list(id).map(|l| (l.name.clone(), l.emoji.clone(), l.folder.clone())).unwrap_or_default(),
            (Some(id), Kind::Folder) => (self.model.folder(id).map(|f| f.name.clone()).unwrap_or_default(), String::new(), String::new()),
            (None, _) => (String::new(), String::new(), folder.to_string()),
        };
        let hint = if kind == Kind::List { "清单名称" } else { "文件夹名称" };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let was = (name.clone(), emoji.clone(), folder.clone());
        input.update(cx, |s, cx| {
            s.set_value(name, window, cx);
            s.focus(window, cx);
        });
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                this.save_form(window, cx);
            }
        });
        self.form = Some(Form { kind, id, input, emoji, folder, was, picking: false, focus: cx.focus_handle(), _sub: sub });
        cx.notify();
    }

    pub(crate) fn save_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &self.form else { return };
        // 名字空着:留在对话框里
        let Some(name) = plan::clean_title(&f.input.read(cx).value()) else { return };
        let Some(f) = self.form.take() else { return };
        cx.notify();
        match (f.kind, f.id) {
            (Kind::List, Some(id)) => {
                let edits = self.model.change_list(&id, &name, &f.emoji, &f.folder);
                self.edit(edits, cx);
                self.focus_root(window, cx);
            }
            (Kind::List, None) => {
                let id = new_id();
                let edits = self.model.add_list(&id, &name, &f.emoji, &f.folder, self.clock_ms());
                self.edit(edits, cx);
                self.open_folder(&f.folder, cx);
                self.show_view(View::List(id), window, cx);
                self.add.update(cx, |s, cx| s.focus(window, cx));
            }
            (Kind::Folder, Some(id)) => {
                self.edit(Model::rename_folder(&id, &name), cx);
                self.focus_root(window, cx);
            }
            (Kind::Folder, None) => {
                let edits = self.model.add_folder(&new_id(), &name, self.clock_ms());
                self.edit(edits, cx);
                self.focus_root(window, cx);
            }
        }
    }

    pub(crate) fn close_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = None;
        self.focus_root(window, cx);
        cx.notify();
    }

    pub(crate) fn render_form(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let look = &self.look;
        let f = self.form.as_ref()?;
        let title = match (f.kind, f.id.is_some()) {
            (Kind::List, false) => "新建清单",
            (Kind::List, true) => "编辑清单",
            (Kind::Folder, false) => "新建文件夹",
            (Kind::Folder, true) => "重命名文件夹",
        };
        let avatar = (f.kind == Kind::List).then(|| {
            let me = cx.entity().downgrade();
            let emoji = f.emoji.clone();
            let face = if emoji.is_empty() {
                Icon::new(Lucide::List).with_size(px(18.)).text_color(look.paper_muted).into_any_element()
            } else {
                div().text_size(px(20.)).child(emoji.clone()).into_any_element()
            };
            Popover::new("form-avatar-pick")
                .open(f.picking)
                .on_open_change({
                    let me = me.clone();
                    move |open, _, cx| {
                        let _ = me.update(cx, |this, cx| this.pick_avatar(*open, cx));
                    }
                })
                .trigger(Button::new("form-avatar").outline().size(px(36.)).p_0().tooltip("选头像").child(face))
                .content(move |_, _, _| emoji_grid(&me, &emoji))
        });
        let mut card = v_flex()
            .id("form")
            .occlude()
            .w(px(380.))
            .p(px(20.))
            .gap(px(16.))
            .bg(look.paper_bg)
            .text_color(look.paper_text)
            .border(look.line.max(px(1.)))
            .border_color(look.paper_line)
            .rounded(look.radius)
            .shadow_lg()
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(h_flex().gap(px(8.)).items_center().children(avatar).child(div().flex_1().min_w_0().child(Input::new(&f.input).h(px(36.)))));
        if f.kind == Kind::List && !self.model.folders.is_empty() {
            let mut all = vec![(String::new(), "不放进文件夹".to_string())];
            all.extend(self.model.folders.iter().map(|f| (f.id.clone(), f.name.clone())));
            let now = f.folder.clone();
            let name = all.iter().find(|(id, _)| *id == now).unwrap_or(&all[0]).1.clone();
            let me = cx.entity().downgrade();
            card = card.child(
                h_flex().gap(px(10.)).items_center().child(div().text_size(px(13.)).text_color(look.paper_muted).child("放在")).child(
                    Button::new("form-folder").outline().h(px(32.)).text_size(px(13.)).icon(Icon::new(Lucide::Folder)).label(name).dropdown_caret(true).dropdown_menu(
                        move |mut menu, _, _| {
                            for (id, name) in &all {
                                let (me, id2) = (me.clone(), id.clone());
                                menu = menu.item(PopupMenuItem::new(name.clone()).checked(*id == now).on_click(move |_, _, cx| {
                                    let _ = me.update(cx, |this, cx| {
                                        if let Some(f) = &mut this.form {
                                            f.folder = id2.clone();
                                            cx.notify();
                                        }
                                    });
                                }));
                            }
                            menu
                        },
                    ),
                ),
            );
        }
        let ok = !f.input.read(cx).value().trim().is_empty();
        let yes = if f.id.is_some() { "保存" } else { "创建" };
        let card = card
            .child(
                h_flex()
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        text_btn("form-no", "取消", BtnKind::Plain, true, look).h(px(32.)).on_click(cx.listener(|this, _, window, cx| this.close_form(window, cx))),
                    )
                    .child(text_btn("form-yes", yes, BtnKind::Primary, ok, look).h(px(32.)).on_click(cx.listener(|this, _, window, cx| this.save_form(window, cx)))),
            )
            .focus_trap("form-trap", &f.focus);
        // 盖住后面。点外面:没改过的就关,改过的不动,免得误关丢了
        Some(
            shade("form-back", look)
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                    if this.form.as_ref().is_some_and(|f| f.was == (f.input.read(cx).value().to_string(), f.emoji.clone(), f.folder.clone())) {
                        this.close_form(window, cx);
                    }
                }))
                .child(div().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(card)),
        )
    }

    fn pick_avatar(&mut self, open: bool, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.form {
            f.picking = open;
            cx.notify();
        }
    }

    /// 选好就收起
    fn pick_emoji(&mut self, e: &str, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.form {
            f.emoji = e.to_string();
            f.picking = false;
            cx.notify();
        }
    }
}

/// 对话框后面的遮罩。标题栏不盖:最小化、关闭窗口随时能点
pub(crate) fn shade(id: &'static str, look: &Look) -> Node {
    div().id(id).test_support().absolute().top(crate::titlebar::HEIGHT).left_0().right_0().bottom_0().occlude().flex().items_center().justify_center().bg(look.overlay)
}

/// 头像列表
fn emoji_grid(me: &WeakEntity<MainWindow>, now: &str) -> AnyElement {
    let cell = |id: String, e: &'static str| Cell { id: id.into(), emoji: e, on: now == e, me: me.clone() };
    let mut grid = v_flex().gap(px(4.)).pr(px(8.)).child(h_flex().gap(px(8.)).items_center().child(cell("emoji-none".into(), "")).child(Label("不用头像")));
    for (group, all) in EMOJI {
        let mut row = h_flex().flex_wrap();
        for e in all.split(' ') {
            row = row.child(cell(format!("emoji-{e}"), e));
        }
        grid = grid.child(div().pt(px(6.)).child(Label(group))).child(row);
    }
    div().h(px(300.)).w(px(344.)).child(div().size_full().overflow_y_scrollbar().child(grid)).into_any_element()
}

#[derive(IntoElement)]
struct Label(&'static str);

impl RenderOnce for Label {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child(self.0)
    }
}

/// 头像的一格;`emoji` 空着是"不用头像"
#[derive(IntoElement)]
struct Cell {
    id: SharedString,
    emoji: &'static str,
    on: bool,
    me: WeakEntity<MainWindow>,
}

impl RenderOnce for Cell {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (hover, mark, e, me) = (cx.theme().muted, cx.theme().primary, self.emoji, self.me);
        let el = div()
            .id(self.id)
            .test_support()
            .flex()
            .items_center()
            .justify_center()
            .size(px(37.))
            .rounded(cx.theme().radius)
            .border_2()
            .border_color(if self.on { mark } else { transparent_black() })
            .text_size(px(20.))
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .child(if e.is_empty() { Icon::new(Lucide::List).with_size(px(18.)).into_any_element() } else { e.into_any_element() });
        focus_ring(el, mark).on_click(move |_, _, cx| {
            let _ = me.update(cx, |this, cx| this.pick_emoji(e, cx));
        })
    }
}
