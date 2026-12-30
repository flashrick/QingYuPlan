//! 中间的任务区:标题、新建、任务列表、已完成。

use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::input::Input;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ElementExt as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use plan::view::{self, Page, View};
use plan::{INBOX, INBOX_NAME, Kind, Model, Task};

use crate::db::new_id;
use crate::theme_ui::{BtnKind, check, focus_ring, icon_btn, rule, text_btn};
use crate::window::{LIST_CONTEXT, MainWindow};

/// 拖动中的任务
#[derive(Clone)]
pub(crate) struct DragTask {
    pub id: String,
    title: SharedString,
}

/// 拖动时跟着鼠标的小卡片
pub(crate) struct Preview {
    text: SharedString,
    colors: (Hsla, Hsla, Hsla),
}

impl Preview {
    pub fn new(text: SharedString, cx: &App) -> Preview {
        let t = gpui_kit::component::Theme::global(cx);
        Preview { text, colors: (t.popover, t.popover_foreground, t.ring) }
    }
}

impl Render for Preview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (bg, fg, line) = self.colors;
        div()
            .px(px(12.))
            .py(px(6.))
            .max_w(px(320.))
            .truncate()
            .bg(bg)
            .text_color(fg)
            .text_size(px(14.))
            .border_1()
            .border_color(line)
            .rounded(px(4.))
            .shadow_md()
            .child(self.text.clone())
    }
}

/// 空的时候:图标(和侧栏一致)、标题、说明
fn empty_text(view: &View) -> (Lucide, &'static str, &'static str) {
    match view {
        View::Today => (Lucide::Sun, "今天没有要做的事", "今天到期和已过期的任务会出现在这里"),
        View::Week => (Lucide::CalendarRange, "7 天内没有要做的事", "今天起 7 天内到期的任务会按天排在这里"),
        View::Planned => (Lucide::CalendarDays, "还没有安排日期的任务", "给任务设一个日期，就会按时间排在这里"),
        View::Important => (Lucide::Star, "没有重要的任务", "点任务右边的星标，把它标为重要"),
        View::All => (Lucide::Layers, "没有未完成的任务", "所有清单里没做完的任务都在这里"),
        View::Done => (Lucide::CircleCheck, "还没有完成的任务", "勾掉一个任务后会出现在这里"),
        View::List(_) => (Lucide::ListTodo, "这个清单是空的", "在上面输入任务，按回车添加"),
    }
}

/// 菜单里红色的一项
pub(crate) fn danger_item(label: &'static str, red: Hsla) -> PopupMenuItem {
    PopupMenuItem::element(move |_, _| div().text_color(red).child(label)).icon(Icon::new(Lucide::Trash).text_color(red))
}

/// 清单的菜单:标题旁的"更多"和侧栏的右键都是它
pub(crate) fn list_menu(menu: PopupMenu, me: WeakEntity<MainWindow>, id: String, red: Hsla) -> PopupMenu {
    let (a, b, ida) = (me.clone(), me, id.clone());
    menu.min_w(px(150.))
        .item(PopupMenuItem::new("编辑清单").icon(Icon::new(Lucide::Pencil)).on_click(move |_, window, cx| {
            let _ = a.update(cx, |this, cx| this.open_form(Kind::List, Some(ida.clone()), "", window, cx));
        }))
        .separator()
        .item(danger_item("删除清单", red).on_click(move |_, window, cx| {
            let _ = b.update(cx, |this, cx| this.ask_delete_list(&id, window, cx));
        }))
}

/// 勾掉时从勾选框散开的一圈
fn burst(id: &str, color: Hsla) -> impl IntoElement {
    div().absolute().rounded_full().border(px(1.5)).border_color(color).with_animation(
        SharedString::from(format!("burst-{id}")),
        Animation::new(std::time::Duration::from_millis(320)).with_easing(ease_out_quint()),
        |el, k| {
            let d = 18. + 14. * k;
            el.size(px(d)).left(px((28. - d) / 2.)).top(px((28. - d) / 2.)).opacity(1. - k)
        },
    )
}

impl MainWindow {
    /// 当前显示的内容(搜索时是搜索结果)
    pub(crate) fn page(&self, cx: &App) -> Page {
        if self.searching(cx) { self.finder.page() } else { view::page(&self.model, &self.view, self.today) }
    }

    /// 画出来的内容:刚勾掉的还留在原位
    pub(crate) fn shown_page(&self, cx: &App) -> Page {
        let Some(l) = &self.leaving else { return self.page(cx) };
        let mut page = l.page.clone();
        for g in &mut page.groups {
            g.tasks.retain(|id| self.model.task(id).is_some());
        }
        page.groups.retain(|g| !g.tasks.is_empty());
        page.done.retain(|id| self.model.task(id).is_some());
        page
    }

    /// 从上到下看得见的任务
    pub(crate) fn shown_ids(&self, cx: &App) -> Vec<String> {
        let page = self.shown_page(cx);
        let done = if self.settings.now.show_done { page.done } else { Vec::new() };
        page.groups.into_iter().flat_map(|g| g.tasks).chain(done).collect()
    }

    pub(crate) fn render_tasks(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = &self.look;
        // 用键盘走到的那一行画一圈边
        let ring = self.cursor.clone().filter(|_| self.list_focus.is_focused(window) && window.last_input_was_keyboard());
        let page = self.shown_page(cx);
        let searching = self.searching(cx);
        let title: SharedString = match &self.view {
            _ if searching => "搜索".into(),
            View::List(id) => self.model.list_label(id).into(),
            v => v.title(&self.model).into(),
        };
        let n = self.page(cx).open_count();
        let sub: SharedString = match (&self.view, searching) {
            (_, true) if self.finder.left > 0 => format!("找到 {n} 个 · 正在理解任务的意思，还剩 {} 条", self.finder.left).into(),
            (_, true) if self.finder.results.sure_total > self.finder.results.sure.len() => {
                format!("名字对得上的有 {} 个，只列出最像的 {} 个", self.finder.results.sure_total, self.finder.results.sure.len()).into()
            }
            (_, true) => format!("找到 {n} 个").into(),
            (View::Today, _) => {
                use chrono::Datelike as _;
                format!("{}月{}日 {}", self.today.month(), self.today.day(), view::weekday(self.today)).into()
            }
            (View::Done, _) => format!("{n} 个").into(),
            _ if n == 0 => "".into(),
            _ => format!("{n} 个未完成").into(),
        };
        let own_list = match &self.view {
            View::List(id) if id != INBOX && !searching => Some(id.clone()),
            _ => None,
        };
        let head_size = (look.theme.shape.head_size * 0.72).clamp(22., 32.);

        let head = h_flex()
            .items_end()
            .gap(px(12.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(head_size))
                    .line_height(relative(1.25))
                    .font_family(look.head_font.clone())
                    .font_weight(look.head_weight)
                    .child(title),
            )
            .child(div().flex_1().pb(px(4.)).text_size(px(13.)).text_color(look.paper_muted).child(sub))
            .when_some(own_list, |el, id| {
                let (me, red) = (cx.entity().downgrade(), look.danger);
                el.child(
                    Button::new("list-more")
                        .ghost()
                        .with_size(px(28.))
                        .icon(Icon::new(Lucide::Ellipsis).with_size(px(16.)))
                        .tooltip("编辑、删除清单")
                        .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| list_menu(menu, me.clone(), id.clone(), red)),
                )
            });

        let mut list = v_flex().w_full().px(px(14.)).pb(px(76.));
        for g in &page.groups {
            if !g.title.is_empty() {
                let late = g.title == "已过期";
                list = list.child(
                    div()
                        .px(px(10.))
                        .pt(px(16.))
                        .pb(px(4.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(if late { look.danger } else { look.paper_muted })
                        .child(SharedString::from(g.title.clone())),
                );
            }
            for id in &g.tasks {
                list = list.children(self.model.task(id).map(|t| self.render_row(t, &g.tasks, &g.title, ring.as_ref() == Some(&t.id), cx)));
            }
        }
        if !page.done.is_empty() {
            let open = self.settings.now.show_done;
            list = list.child(
                focus_ring(h_flex()
                    .id("toggle-done")
                    .test_support()
                    .mt(px(14.))
                    .h(px(28.))
                    .px(px(8.))
                    .gap(px(4.))
                    .rounded(look.radius)
                    .border_2()
                    .border_color(transparent_black())
                    .items_center()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(look.paper_muted)
                    .child(Icon::new(if open { Lucide::ChevronDown } else { Lucide::ChevronRight }).xsmall())
                    .child(SharedString::from(format!("已完成 {}", page.done.len()))), look.mark)
                    .on_click(cx.listener(|this, _, _, cx| this.change_settings(cx, |s| s.show_done = !s.show_done))),
            );
            if open {
                for id in &page.done {
                    list = list.children(self.model.task(id).map(|t| self.render_row(t, &page.done, "", ring.as_ref() == Some(&t.id), cx)));
                }
            }
        }
        if page.groups.is_empty() && page.done.is_empty() {
            let (icon, a, b): (_, SharedString, _) = if searching {
                (Lucide::Search, format!("没有找到「{}」", self.search.read(cx).value().trim()).into(), "换个说法试试：它是关于什么的、大概什么时候加的")
            } else {
                let (i, a, b) = empty_text(&self.view);
                (i, a.into(), b)
            };
            let add = !searching && matches!(self.view, View::Today | View::Week | View::List(_));
            list = list.child(
                v_flex()
                    .pt(px(72.))
                    .gap(px(6.))
                    .items_center()
                    .child(Icon::new(icon).with_size(px(34.)).text_color(look.mark))
                    .child(div().pt(px(6.)).max_w(px(360.)).truncate().text_size(px(15.)).font_weight(FontWeight::MEDIUM).child(a))
                    .child(div().text_size(px(13.)).text_color(look.paper_muted).child(b))
                    .when(add, |el| {
                        el.child(div().pt(px(10.)).child(
                            text_btn("empty-add", "添加任务", BtnKind::Plain, true, look)
                                .on_click(cx.listener(|this, _, window, cx| this.add.update(cx, |s, cx| s.focus(window, cx)))),
                        ))
                    }),
            );
        }

        let can_add = !searching && self.view != View::Done;
        v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .text_color(look.paper_text)
            .child(
                v_flex()
                    .flex_shrink_0()
                    .px(px(24.))
                    .pt(px(18.))
                    .pb(px(10.))
                    .gap(px(12.))
                    .child(head)
                    .when(can_add, |el| {
                        el.child(Input::new(&self.add).prefix(Icon::new(Lucide::Plus).small().text_color(look.mark)))
                    })
                    .when(!can_add, |el| el.child(rule(look))),
            )
            .child(
                div()
                    .id("task-list")
                    .key_context(LIST_CONTEXT)
                    .track_focus(&self.list_focus)
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .vertical_scrollbar(&self.scroll)
                    .child(div().id("tasks").size_full().overflow_y_scroll().track_scroll(&self.scroll).child(list)),
            )
    }

    fn render_row(&self, t: &Task, shown: &[String], group: &str, ring: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let look = &self.look;
        let id = t.id.clone();
        // 重复的任务勾掉以后可能马上换成下一次,停留的时候仍然画成勾上的
        let leaving = self.leaving.as_ref().is_some_and(|l| l.ids.contains(&t.id));
        let done = t.is_done() || leaving;
        let selected = self.detail.as_ref().is_some_and(|d| d.id == id) || (ring && self.detail.is_none());
        let searching = self.searching(cx);
        let found = if searching { self.finder.found(&t.id) } else { None };
        let reorder = !searching && !done && self.view.reorderable();

        // 第二行:日期、重复、提醒、子任务、备注、清单。越靠后越先被截断
        let mut meta: Vec<AnyElement> = Vec::new();
        let small = |icon: Lucide, text: String, color: Option<Hsla>| {
            h_flex()
                .gap(px(3.))
                .items_center()
                .when_some(color, |el, c| el.text_color(c))
                .child(Icon::new(icon).with_size(px(12.)))
                .child(SharedString::from(text))
                .into_any_element()
        };
        // 组名已经说了是哪天的,只写钟点
        let same_day = !searching && t.due == Some(self.today) && (self.view == View::Today || group.starts_with("今天"))
            || !searching && (group.starts_with("明天") || (self.view == View::Week && !group.is_empty() && group != "已过期"));
        if let Some(due) = t.due {
            let clock = t.time.map(|t| t.format("%H:%M").to_string());
            if t.is_late(self.now) && !done {
                let text = view::late_text(due, self.today);
                meta.push(small(Lucide::CalendarX, clock.map_or(text.clone(), |c| format!("{text} · {c}")), Some(look.danger)));
            } else if same_day {
                meta.extend(clock.map(|c| small(Lucide::Clock, c, (!done && due == self.today).then_some(look.link))));
            } else {
                let text = view::when_text(t, self.today).unwrap_or_default();
                meta.push(small(Lucide::Calendar, text, (!done && due == self.today).then_some(look.link)));
            }
        }
        if let Some(r) = t.repeat {
            meta.push(small(Lucide::Repeat, r.text(), None));
        }
        if !t.remind.is_empty() && !done {
            meta.push(Icon::new(Lucide::Bell).with_size(px(12.)).into_any_element());
        }
        let (a, b) = t.progress();
        if b > 0 {
            meta.push(small(Lucide::ListChecks, format!("{a}/{b}"), None));
        }
        if let Some(s) = found.and_then(|f| f.snippet.clone()) {
            // 是备注或步骤对上了:直接显示那一段
            meta.push(
                h_flex()
                    .min_w_0()
                    .gap(px(3.))
                    .items_center()
                    .text_color(look.link)
                    .child(Icon::new(Lucide::TextSearch).with_size(px(12.)))
                    .child(div().min_w_0().truncate().child(SharedString::from(s)))
                    .into_any_element(),
            );
        } else if !t.note.trim().is_empty() {
            meta.push(Icon::new(Lucide::StickyNote).with_size(px(12.)).into_any_element());
        }
        let grouped_by_list = !searching && matches!(self.view, View::All);
        let in_list = !searching && matches!(self.view, View::List(_));
        if !grouped_by_list && !in_list {
            meta.push(div().min_w_0().max_w(px(180.)).truncate().child(SharedString::from(self.model.list_label(&t.list))).into_any_element());
        }

        let mark = HighlightStyle { color: Some(look.link), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        let marks: Vec<_> = found.map(|f| f.marks.iter().map(|r| (r.clone(), mark)).collect()).unwrap_or_default();

        let hover = look.paper_hover;
        let line = look.mark;
        let me = cx.entity().downgrade();
        // 从提醒跳过来的:画出来后滚动到看得见的地方
        let scroll = (self.scroll_to.as_ref() == Some(&id)).then(|| (self.scroll.clone(), me.clone()));
        let row = div()
            .id(SharedString::from(format!("task-{id}")))
            .test_support()
            .relative()
            .when_some(scroll, |el, (scroll, me)| {
                el.on_prepaint(move |row, window, cx| {
                    window.defer(cx, move |_, cx| {
                        let area = scroll.bounds();
                        let mut at = scroll.offset();
                        if row.top() < area.top() {
                            at.y += area.top() - row.top();
                        } else if row.bottom() > area.bottom() {
                            at.y -= row.bottom() - area.bottom() + px(24.);
                        }
                        scroll.set_offset(at);
                        let _ = me.update(cx, |this, cx| {
                            this.scroll_to = None;
                            cx.notify();
                        });
                    });
                })
            })
            .flex()
            .items_center()
            .group("task")
            .gap(px(6.))
            .w_full()
            .h(px(if meta.is_empty() { 44. } else { 56. }))
            .pl(px(3.))
            .pr(px(6.))
            .rounded(look.radius)
            .border_2()
            .border_color(if ring { look.mark } else { transparent_black() })
            .cursor_pointer()
            .when(selected, |el| el.bg(look.mark_soft))
            .when(!selected, |el| {
                // 分隔线从文字开始画,不占高度
                let rule = div().absolute().left(px(37.)).right(px(6.)).bottom(px(-2.)).h(px(1.));
                let rule = if look.dashed() { rule.border_t_1().border_dashed().border_color(look.row_line) } else { rule.bg(look.row_line) };
                el.child(rule).hover(move |s| s.bg(hover))
            })
            .child(
                div()
                    .relative()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(28.))
                    .flex_shrink_0()
                    .when(leaving && !cx.reduce_motion(), |el| el.child(burst(&id, look.mark)))
                    .child(check(SharedString::from(format!("check-{id}")), done, 18., look).on_click(cx.listener({
                        let id = id.clone();
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.set_done(&id, !done, cx);
                        }
                    }))),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .truncate()
                            .h(px(22.))
                            .line_height(px(22.))
                            .text_size(px(14.))
                            .when(done, |el| el.line_through().text_color(look.paper_muted))
                            .child(StyledText::new(t.title.clone()).with_highlights(marks)),
                    )
                    .when(!meta.is_empty(), |el| {
                        el.child(h_flex().min_w_0().h(px(18.)).gap(px(8.)).items_center().text_size(px(12.)).text_color(look.paper_muted).children(meta))
                    }),
            )
            .child({
                let (icon, color) = if t.star { (Lucide::StarFill, look.mark) } else { (Lucide::Star, look.paper_muted) };
                let (id, star) = (id.clone(), t.star);
                let btn = icon_btn(SharedString::from(format!("star-{id}")), icon, if star { "取消重要" } else { "标为重要" }, color, look).tab_stop(false).on_click(
                    cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.edit(Model::set_star(&id, !star), cx);
                    }),
                );
                // 没加星的平时不显示,位置一直留着
                div().child(btn).when(!star && !selected, |el| el.opacity(0.).group_hover("task", |s| s.opacity(1.)))
            })
            .on_click(cx.listener({
                let id = id.clone();
                move |this, _, window, cx| {
                    this.cursor = Some(id.clone());
                    this.open_task(&id, window, cx);
                }
            }))
            .on_drag(DragTask { id: id.clone(), title: t.title.clone().into() }, |d, _, _, cx| cx.new(|cx| Preview::new(d.title.clone(), cx)))
            .when(reorder, |el| {
                let (id, shown) = (id.clone(), shown.to_vec());
                el.drag_over::<DragTask>(move |s, _, _, _| s.border_color(line)).on_drop(cx.listener(move |this, d: &DragTask, _, cx| {
                    let edits = this.model.move_task(&shown, &d.id, &id);
                    this.leaving = None;
                    this.edit(edits, cx);
                }))
            });

        let today = self.today;
        let (star, due, in_list, repeats) = (t.star, t.due, t.list.clone(), t.repeat.is_some() && !done);
        let mut lists = vec![(INBOX.to_string(), INBOX_NAME.to_string())];
        lists.extend(self.model.lists.iter().map(|l| (l.id.clone(), self.model.list_label(&l.id))));
        let red = look.danger;
        row.context_menu(move |menu, window, cx| {
            type Act = Box<dyn Fn(&mut MainWindow, &str, &mut Window, &mut Context<MainWindow>)>;
            let (me, id) = (me.clone(), id.clone());
            let on_click = {
                let (me, id) = (me.clone(), id.clone());
                move |item: PopupMenuItem, act: Act| {
                    let (me, id) = (me.clone(), id.clone());
                    item.on_click(move |_, window, cx| {
                        let _ = me.update(cx, |this, cx| act(this, &id, window, cx));
                    })
                }
            };
            let item = |icon: Lucide, label: &'static str, act: Act| on_click(PopupMenuItem::new(label).icon(Icon::new(icon)), act);
            let day = |icon: Lucide, label: &'static str, d: chrono::NaiveDate| {
                on_click(PopupMenuItem::new(label).icon(Icon::new(icon)).checked(due == Some(d)), Box::new(move |this, id, _, cx| this.set_day(id, Some(d), cx)))
            };
            let mut menu = menu
                .min_w(px(190.))
                .item(item(Lucide::CircleCheck, if done { "标为未完成" } else { "完成" }, Box::new(move |this, id, _, cx| this.set_done(id, !done, cx))))
                .item(item(Lucide::Star, if star { "取消重要" } else { "标为重要" }, Box::new(move |this, id, _, cx| {
                    this.edit(Model::set_star(id, !star), cx);
                })))
                .separator()
                .item(day(Lucide::Sun, "今天", today))
                .item(day(Lucide::ArrowRight, "明天", today + chrono::Days::new(1)))
                .item(day(Lucide::CalendarDays, "下周一", view::next_monday(today)))
                .item(item(Lucide::CalendarRange, "选日期…", Box::new(|this, id, window, cx| {
                    this.open_task(id, window, cx);
                    this.open_when(window, cx);
                })));
            if due.is_some() {
                menu = menu.item(item(Lucide::CalendarX, "清除日期", Box::new(|this, id, _, cx| this.clear_when(id, cx))));
            }
            menu = menu.separator();
            if repeats {
                menu = menu.item(item(Lucide::SkipForward, "跳过这次", Box::new(|this, id, _, cx| this.skip(id, None, cx))));
            }
            let (lists, in_list) = (lists.clone(), in_list.clone());
            let (me, id) = (me.clone(), id.clone());
            menu = menu.submenu_with_icon(Some(Icon::new(Lucide::FolderInput)), "移到清单", window, cx, move |mut sub, _, _| {
                sub = sub.min_w(px(170.)).max_h(px(320.)).scrollable(true);
                for (l, name) in &lists {
                    let (me, id, l2) = (me.clone(), id.clone(), l.clone());
                    sub = sub.item(PopupMenuItem::new(name.clone()).checked(*l == in_list).on_click(move |_, _, cx| {
                        let _ = me.update(cx, |this, cx| this.move_to_list(&id, &l2, cx));
                    }));
                }
                sub
            });
            menu.separator().item(on_click(danger_item("删除", red), Box::new(|this, id, _, cx| this.delete_task(id, cx))))
        })
    }

    /// 在当前视图里新建任务,输入框留着焦点,可以接着输入下一个
    pub(crate) fn add_task(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = plan::clean_title(&self.add.read(cx).value()) else { return };
        let Some(d) = self.view.draft(title, self.today) else { return };
        let edits = self.model.add_task(&new_id(), &d, self.clock_ms());
        if self.edit(edits, cx) {
            self.add.update(cx, |s, cx| s.set_value("", window, cx));
        }
    }

    pub(crate) fn delete_task(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(title) = self.model.task(id).map(|t| t.title.clone()) else { return };
        self.edit_undoable(Model::delete_task(id), format!("已删除「{title}」"), cx);
    }
}
