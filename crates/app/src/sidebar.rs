//! 侧栏:搜索、智能视图、清单和文件夹。

use std::time::Duration;

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::FocusTrapElement as _;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use plan::view::View;
use plan::{Folder, INBOX, Kind, List, Model, Node as Item, Spot};
use theme::Selection;

use crate::tasks::{DragTask, Preview, danger_item, list_menu};
use crate::form::shade;
use crate::theme_ui::{BtnKind, Look, Node, focus_ring, icon_btn, text_btn};
use crate::window::MainWindow;

const WIDTH: Pixels = px(216.);
/// 拖着任务在收起的文件夹上停多久后展开它
const OPEN_AFTER: Duration = Duration::from_millis(500);

/// 拖动中的清单或文件夹
#[derive(Clone)]
struct DragItem {
    kind: Kind,
    id: String,
    name: SharedString,
}

/// 侧栏一行前面的图标,或清单的头像
pub(crate) enum Mark {
    Icon(Lucide),
    Emoji(SharedString),
}

impl From<Lucide> for Mark {
    fn from(i: Lucide) -> Mark {
        Mark::Icon(i)
    }
}

pub(crate) fn list_mark(l: &List) -> Mark {
    if l.emoji.is_empty() { Mark::Icon(Lucide::List) } else { Mark::Emoji(l.emoji.clone().into()) }
}

/// 侧栏的一行,按主题的方式画选中状态。设置页的分类也用它
pub(crate) fn nav_row(id: impl Into<ElementId>, icon: impl Into<Mark>, label: SharedString, count: usize, on: bool, look: &Look) -> Node {
    let sel = look.theme.shape.selection;
    let hover = look.shell_hover;
    let (bg, fg, icon_color, sub) = match (on, sel) {
        (false, _) => (None, look.shell_text, look.shell_muted, look.shell_muted),
        (true, Selection::Fill | Selection::SolidPill) => (Some(look.accent), look.accent_on, look.accent_on, look.accent_on),
        (true, Selection::SoftPill) => (Some(look.accent_soft), look.shell_text, look.accent, look.shell_muted),
        (true, Selection::Dot | Selection::BoldTrailingDot) => (None, look.shell_text, look.shell_text, look.shell_muted),
    };
    let bold = on && matches!(sel, Selection::Fill | Selection::SolidPill | Selection::BoldTrailingDot);
    let radius = if sel == Selection::SolidPill { px(17.) } else { look.radius };
    let dot = || div().size(px(6.)).flex_shrink_0().rounded_full().bg(look.accent);
    let el = div()
        .id(id)
        .test_support()
        .relative()
        .flex()
        .items_center()
        .gap(px(9.))
        .w_full()
        .h(px(34.))
        .px(px(9.))
        .border_2()
        .border_color(transparent_black())
        .rounded(radius)
        .text_size(px(14.))
        .text_color(fg)
        .cursor_pointer()
        .when(bold, |el| el.font_weight(FontWeight::BOLD))
        .when(on && sel == Selection::Dot, |el| el.child(dot().absolute().left(px(1.))))
        .child(
            // 图标和头像占一样宽,后面的字才对得齐
            div().w(px(18.)).flex_shrink_0().overflow_hidden().flex().items_center().justify_center().child(match icon.into() {
                Mark::Icon(i) => Icon::new(i).small().text_color(icon_color).into_any_element(),
                Mark::Emoji(e) => div().text_size(px(13.)).flex_shrink_0().child(e).into_any_element(),
            }),
        )
        .child(div().flex_1().min_w_0().truncate().child(label))
        .when(count > 0, |el| el.child(div().text_size(px(12.)).text_color(sub).child(count.to_string())))
        .when(on && sel == Selection::BoldTrailingDot, |el| el.child(dot()));
    let el = focus_ring(el, look.shell_text);
    match bg {
        Some(bg) => el.bg(bg),
        None => el.hover(move |s| s.bg(hover)),
    }
}

impl MainWindow {
    fn view_row(&self, id: SharedString, icon: impl Into<Mark>, view: View, cx: &mut Context<Self>) -> Node {
        let look = &self.look;
        let on = !self.searching(cx) && self.view == view;
        let soft = look.accent_soft;
        let el = nav_row(id, icon, view.title(&self.model).into(), view.count(&self.model, self.today), on, look).on_click(cx.listener({
            let view = view.clone();
            move |this, _, window, cx| this.show_view(view.clone(), window, cx)
        }));
        // 把任务拖到这里:今天、重要、某个清单
        if matches!(view, View::Today | View::Week | View::Important | View::List(_)) {
            el.drag_over::<DragTask>(move |s, _, _, _| s.bg(soft)).on_drop(cx.listener(move |this, d: &DragTask, _, cx| this.drop_on_view(&d.id, &view, cx)))
        } else {
            el
        }
    }

    /// 能拖动、也能接住别的清单和文件夹的一行
    fn movable(&self, row: Node, kind: Kind, id: &str, name: &str, cx: &mut Context<Self>) -> Node {
        let line = self.look.accent;
        let here = |after: bool| Spot::Beside { kind, id: id.to_string(), after };
        let into = Spot::Into(id.to_string());
        let spot = self.spot.as_ref().filter(|_| cx.has_active_drag());
        let edge = [false, true].into_iter().find(|a| spot == Some(&here(*a)));
        let is_into = kind == Kind::Folder && spot == Some(&into);
        let soft = self.look.accent_soft;
        let (before, after) = (here(false), here(true));
        row.on_drag(DragItem { kind, id: id.to_string(), name: name.to_string().into() }, |d, _, _, cx| cx.new(|cx| Preview::new(d.name.clone(), cx)))
            .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<DragItem>, _, cx| {
                let mine = [&before, &after, &into].into_iter().any(|s| this.spot.as_ref() == Some(s));
                let new = if e.bounds.contains(&e.event.position) {
                    let y = (e.event.position.y - e.bounds.top()) / e.bounds.size.height;
                    // 清单放到文件夹上:靠上的四分之一是放在它前面,其余是放进去
                    let inside = kind == Kind::Folder && e.drag(cx).kind == Kind::List;
                    Some(if inside && y >= 0.25 { into.clone() } else if y < if inside { 0.25 } else { 0.5 } { before.clone() } else { after.clone() })
                } else if mine {
                    None
                } else {
                    return;
                };
                if this.spot != new {
                    this.spot = new;
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, d: &DragItem, _, cx| this.drop_item(d, cx)))
            .when(is_into, |el| el.bg(soft))
            .when_some(edge, |el, after| {
                let bar = div().absolute().left(px(6.)).right(px(6.)).h(px(2.)).bg(line);
                el.child(if after { bar.bottom(px(-1.)) } else { bar.top(px(-1.)) })
            })
    }

    fn drop_item(&mut self, d: &DragItem, cx: &mut Context<Self>) {
        let Some(spot) = self.spot.take() else { return };
        let edits = self.model.place(d.kind, &d.id, &spot);
        if let (Kind::List, Spot::Into(f)) = (d.kind, &spot) {
            self.open_folder(f, cx);
        }
        self.edit(edits, cx);
        cx.notify();
    }

    fn render_list_row(&self, l: &List, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let id = l.id.clone();
        let me = cx.entity().downgrade();
        let row = self.view_row(format!("list-{id}").into(), list_mark(l), View::List(id.clone()), cx);
        let row = self.movable(row, Kind::List, &id, &self.model.list_label(&id), cx);
        let red = self.look.danger;
        row.context_menu(move |menu, _, _| list_menu(menu, me.clone(), id.clone(), red))
    }

    pub(crate) fn folder_is_open(&self, id: &str) -> bool {
        !self.settings.now.closed_folders.iter().any(|f| f == id)
    }

    pub(crate) fn open_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        if !id.is_empty() && !self.folder_is_open(id) {
            self.change_settings(cx, |s| s.closed_folders.retain(|f| f != id));
        }
    }

    fn toggle_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.folder_is_open(id) {
            let gone: Vec<String> = self.settings.now.closed_folders.iter().filter(|f| self.model.folder(f).is_none()).cloned().collect();
            self.change_settings(cx, |s| {
                s.closed_folders.retain(|f| !gone.contains(f));
                s.closed_folders.push(id.to_string());
            });
        } else {
            self.open_folder(id, cx);
        }
    }

    fn render_folder(&self, f: &Folder, lists: &[&List], cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = &self.look;
        let id = f.id.clone();
        let open = self.folder_is_open(&id);
        let me = cx.entity().downgrade();
        // 收起时才显示总数,展开后每个清单各有自己的
        let n = if open { 0 } else { lists.iter().map(|l| View::List(l.id.clone()).count(&self.model, self.today)).sum() };
        let row = nav_row(SharedString::from(format!("folder-{id}")), if open { Lucide::FolderOpen } else { Lucide::Folder }, f.name.clone().into(), n, false, look)
            .child(Icon::new(if open { Lucide::ChevronDown } else { Lucide::ChevronRight }).xsmall().text_color(look.shell_muted))
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, _, cx| this.toggle_folder(&id, cx)
            }))
            .on_drag_move(cx.listener({
                let id = id.clone();
                move |this, e: &DragMoveEvent<DragTask>, _, cx| {
                    let over = e.bounds.contains(&e.event.position) && !this.folder_is_open(&id);
                    if over && this.hover_folder.as_ref() != Some(&id) {
                        this.hover_folder = Some(id.clone());
                        this.open_after_hover(id.clone(), cx);
                    } else if !over && this.hover_folder.as_ref() == Some(&id) {
                        this.hover_folder = None;
                    }
                }
            }));
        let red = look.danger;
        let row = self.movable(row, Kind::Folder, &id, &f.name, cx).context_menu({
            let id = id.clone();
            move |menu, _, _| {
                let item = |item: PopupMenuItem, act: fn(&mut MainWindow, &str, &mut Window, &mut Context<MainWindow>)| {
                    let (me, id) = (me.clone(), id.clone());
                    item.on_click(move |_, window, cx| {
                        let _ = me.update(cx, |this, cx| act(this, &id, window, cx));
                    })
                };
                menu.item(item(PopupMenuItem::new("在里面新建清单").icon(Icon::new(Lucide::Plus)), |this, id, window, cx| this.open_form(Kind::List, None, id, window, cx)))
                    .item(item(PopupMenuItem::new("重命名").icon(Icon::new(Lucide::Pencil)), |this, id, window, cx| this.open_form(Kind::Folder, Some(id.into()), "", window, cx)))
                    .separator()
                    .item(item(danger_item("删除文件夹（清单留着）", red), |this, id, _, cx| this.delete_folder(id, cx)))
            }
        });
        let mut el = v_flex().gap(px(2.)).child(row);
        if open {
            let mut inside = v_flex().gap(px(2.)).pl(px(16.));
            for l in lists {
                inside = inside.child(self.render_list_row(l, cx));
            }
            if lists.is_empty() {
                inside = inside.child(div().px(px(11.)).py(px(6.)).text_size(px(12.)).text_color(look.shell_muted).child("把清单拖到文件夹上放进来"));
            }
            el = el.child(inside);
        }
        el
    }

    fn open_after_hover(&mut self, id: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(OPEN_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                if this.hover_folder.as_ref() == Some(&id) && cx.has_active_drag() {
                    this.open_folder(&id, cx);
                }
                this.hover_folder = None;
            });
        })
        .detach();
    }

    fn delete_folder(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(name) = self.model.folder(id).map(|f| f.name.clone()) else { return };
        self.edit_undoable(Model::delete_folder(id), format!("已删除文件夹「{name}」，里面的清单还在"), cx);
    }

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = &self.look;
        let smart = [
            ("view-today", Lucide::Sun, View::Today),
            ("view-week", Lucide::CalendarRange, View::Week),
            ("view-planned", Lucide::CalendarDays, View::Planned),
            ("view-important", Lucide::Star, View::Important),
            ("view-all", Lucide::Layers, View::All),
            ("view-done", Lucide::CircleCheck, View::Done),
        ];
        let mut top = v_flex().gap(px(2.));
        for (id, icon, view) in smart {
            top = top.child(self.view_row(id.into(), icon, view, cx));
        }
        let mut lists = v_flex().min_h_full().gap(px(2.)).child(self.view_row("list-inbox".into(), Lucide::Inbox, View::List(INBOX.into()), cx));
        for n in self.model.tree() {
            lists = match n {
                Item::List(l) => lists.child(self.render_list_row(l, cx)),
                Item::Folder(f, inside) => lists.child(self.render_folder(f, &inside, cx)),
            };
        }
        // 下面的空白:放到最外层的最后
        let end = Spot::Into(String::new());
        let on_end = cx.has_active_drag() && self.spot.as_ref() == Some(&end);
        lists = lists.child(
            div()
                .id("lists-end")
                .test_support()
                .flex_1()
                .min_h(px(28.))
                .when(on_end, |el| el.border_t_2().border_color(look.accent))
                .on_drag_move(cx.listener(move |this, e: &DragMoveEvent<DragItem>, _, cx| {
                    let over = e.bounds.contains(&e.event.position);
                    if over != (this.spot.as_ref() == Some(&end)) && (over || this.spot.as_ref() == Some(&end)) {
                        this.spot = over.then(|| end.clone());
                        cx.notify();
                    }
                }))
                .on_drop(cx.listener(|this, d: &DragItem, _, cx| this.drop_item(d, cx))),
        );
        v_flex()
            .w(WIDTH)
            .h_full()
            .flex_shrink_0()
            .px(px(8.))
            .pt(px(if look.theme.shape.titlebar_rule > 0. { 10. } else { 2. }))
            .pb(px(8.))
            .gap(px(10.))
            .child(
                // 输入框的底色是纸的颜色,字也要用纸上的颜色,不能跟着深色侧栏
                div().text_color(look.paper_text).child(
                    Input::new(&self.search)
                        .text_size(px(14.))
                        .cleanable(true)
                        .prefix(Icon::new(Lucide::Search).small().text_color(look.paper_muted)),
                ),
            )
            .child(top)
            .child(
                h_flex()
                    .pl(px(11.))
                    .items_center()
                    .child(div().flex_1().text_size(px(12.)).text_color(look.shell_muted).child("清单"))
                    .child(
                        icon_btn("add-folder", Lucide::FolderPlus, "新建文件夹", look.shell_muted, look)
                            .on_click(cx.listener(|this, _, window, cx| this.open_form(Kind::Folder, None, "", window, cx))),
                    )
                    .child(
                        icon_btn("add-list", Lucide::Plus, "新建清单", look.shell_muted, look)
                            .on_click(cx.listener(|this, _, window, cx| this.open_form(Kind::List, None, "", window, cx))),
                    ),
            )
            .child(div().id("lists").flex_1().min_h_0().overflow_y_scroll().child(lists))
    }

    /// 空的清单直接删;有任务时先问一下
    pub(crate) fn ask_delete_list(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.model.tasks.iter().filter(|t| t.list == id).count();
        if n == 0 {
            return self.delete_list(id, window, cx);
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.asking = Some((id.into(), focus));
        cx.notify();
    }

    /// 回答删不删
    fn answer(&mut self, yes: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, _)) = self.asking.take() else { return };
        if yes {
            self.delete_list(&id, window, cx);
        }
        self.focus_root(window, cx);
        cx.notify();
    }

    pub(crate) fn render_ask(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let look = &self.look;
        let (id, focus) = self.asking.as_ref()?;
        let n = self.model.tasks.iter().filter(|t| t.list == *id).count();
        let card = v_flex()
            .id("ask")
            .role(Role::AlertDialog)
            .w(px(380.))
            .p(px(20.))
            .gap(px(10.))
            .bg(look.paper_bg)
            .text_color(look.paper_text)
            .border(look.line.max(px(1.)))
            .border_color(look.paper_line)
            .rounded(look.radius)
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // 焦点在按钮上时,回车是按那个按钮
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "enter" && this.asking.as_ref().is_some_and(|(_, f)| f.is_focused(window)) {
                    this.answer(true, window, cx);
                }
            }))
            .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(format!("删除清单「{}」？", self.model.list_name(id))))
            .child(div().text_size(px(13.)).text_color(look.paper_muted).child(format!("里面的 {n} 个任务也会一起删除。删除后 10 秒内可以撤销。")))
            .child(
                h_flex()
                    .pt(px(8.))
                    .gap(px(8.))
                    .justify_end()
                    .child(text_btn("ask-no", "取消", BtnKind::Plain, true, look).h(px(32.)).on_click(cx.listener(|this, _, window, cx| this.answer(false, window, cx))))
                    .child(text_btn("ask-yes", "删除", BtnKind::Delete, true, look).h(px(32.)).on_click(cx.listener(|this, _, window, cx| this.answer(true, window, cx)))),
            )
            .focus_trap("ask-trap", focus);
        Some(shade("ask-back", look).on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.answer(false, window, cx))).child(card))
    }

    pub(crate) fn delete_list(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.model.list(id).map(|l| l.name.clone()) else { return };
        let edits = self.model.delete_list(id);
        self.edit_undoable(edits, format!("已删除清单「{name}」"), cx);
        // 删的是正看着的才换地方
        if self.view == View::List(id.into()) {
            self.show_view(View::List(INBOX.into()), window, cx);
        }
    }

    /// 任务拖到侧栏的一项上
    fn drop_on_view(&mut self, id: &str, view: &View, cx: &mut Context<Self>) {
        let edits = match view {
            // 已经在 7 天内的不动它的日期
            View::Week if self.model.task(id).is_some_and(|t| t.due.is_some_and(|d| d >= self.today && d < self.today + chrono::Days::new(7))) => return,
            View::Today | View::Week => self.model.set_day(id, Some(self.today), self.clock()),
            View::Important => Model::set_star(id, true),
            View::List(l) => return self.move_to_list(id, l, cx),
            _ => return,
        };
        self.edit(edits, cx);
    }

    /// 任务换一个清单,下面可以撤销
    pub(crate) fn move_to_list(&mut self, id: &str, list: &str, cx: &mut Context<Self>) {
        let Some(t) = self.model.task(id).filter(|t| t.list != list).cloned() else { return };
        let text = format!("「{}」已移到「{}」", t.title, self.model.list_label(list));
        self.edit_with_undo(Model::set_list(id, list), Model::set_list(id, &t.list), text, cx);
    }
}
