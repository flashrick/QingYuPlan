//! 右侧的任务详情:标题、时间安排、清单、子任务、备注。
//!
//! 输入框里还没保存的文字不会被同步来的改动盖掉;保存时以输入框里的为准。

use std::time::Duration;

use chrono::{NaiveDate, NaiveTime};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::calendar::{CalendarEvent, CalendarState};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::time_field::{TimeFieldEvent, TimeFieldState};
use gpui_kit::base::Date;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use plan::time::{MAX_EVERY, Repeat};
use plan::{INBOX, INBOX_NAME, Model, Task};

use crate::db::new_id;
use crate::tasks::Preview;
use crate::theme_ui::{check, focus_ring, icon_btn, rule};
use crate::window::{DETAIL_CONTEXT, MainWindow, Sound};

const WIDTH: Pixels = px(340.);
/// 停止输入多久后保存
const SAVE_AFTER: Duration = Duration::from_millis(700);

pub(crate) struct Detail {
    pub id: String,
    pub title: Entity<TextareaState>,
    pub note: Entity<TextareaState>,
    pub step: Entity<InputState>,
    pub calendar: Entity<CalendarState>,
    pub time: Entity<TimeFieldState>,
    /// 日期弹层开着
    pub when_open: bool,
    pub when_focus: FocusHandle,
    pub time_scroll: ScrollHandle,
    /// 选了自定义的重复间隔
    pub custom: bool,
    /// 循环的间隔
    pub every: Entity<InputState>,
    /// 输入框反映的是数据库里的哪个值;输入框的内容与它不同 = 有没保存的文字
    title_seen: String,
    note_seen: String,
    pub due_seen: Option<NaiveDate>,
    pub time_seen: Option<NaiveTime>,
    every_seen: Option<u32>,
    /// 正在改的子任务
    step_edit: Option<(String, Entity<InputState>, Subscription)>,
    /// 每次输入加一,用来合并连续的保存
    typing: u64,
    _subs: Vec<Subscription>,
}

/// 拖动中的子任务
#[derive(Clone)]
struct DragStep {
    id: String,
    title: SharedString,
}

impl MainWindow {
    pub(crate) fn open_task(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.detail.as_ref().is_some_and(|d| d.id == id) {
            return;
        }
        self.close_detail(cx);
        let Some(t) = self.model.task(id).cloned() else { return };
        // 长标题换行显示;回车是改完了
        let title = cx.new(|cx| TextareaState::new(window, cx).soft_wrap(true).auto_grow(1, 4).submit_on_enter(true).placeholder("任务"));
        let note = cx.new(|cx| TextareaState::new(window, cx).soft_wrap(true).auto_grow(3, 40).placeholder("添加备注"));
        let step = cx.new(|cx| InputState::new(window, cx).placeholder("添加子任务"));
        let calendar = cx.new(|cx| CalendarState::new(window, cx));
        let time = cx.new(|cx| TimeFieldState::new(window, cx));
        let every = cx.new(|cx| InputState::new(window, cx));
        if let Some(at) = t.time {
            time.update(cx, |s, cx| s.set_time(at, window, cx));
        }
        if let Some(r) = t.repeat {
            every.update(cx, |s, cx| s.set_value(r.every.to_string(), window, cx));
        }
        title.update(cx, |s, cx| s.set_value(t.title.clone(), window, cx));
        note.update(cx, |s, cx| s.set_value(t.note.clone(), window, cx));
        calendar.update(cx, |s, cx| s.set_date(Date::Single(t.due), window, cx));
        let subs = vec![
            cx.subscribe_in(&title, window, |this, _, e: &InputEvent, window, cx| match e {
                InputEvent::Change => this.typed(cx),
                InputEvent::PressEnter { .. } => {
                    this.save_title(window, cx);
                    this.focus_root(window, cx);
                }
                InputEvent::Blur => this.save_title(window, cx),
                _ => {}
            }),
            cx.subscribe_in(&note, window, |this, _, e: &InputEvent, _, cx| match e {
                InputEvent::Change => this.typed(cx),
                InputEvent::Blur => this.save_detail(cx),
                _ => {}
            }),
            cx.subscribe_in(&step, window, |this, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    this.add_step(window, cx);
                }
            }),
            cx.subscribe_in(&calendar, window, |this, _, e: &CalendarEvent, _, cx| {
                let CalendarEvent::Selected(d) = e;
                let due = d.start();
                if let Some(d) = &this.detail
                    && due.is_some()
                    && d.due_seen != due
                {
                    let id = d.id.clone();
                    this.set_day(&id, due, cx);
                }
            }),
            cx.subscribe_in(&time, window, |this, _, e: &TimeFieldEvent, _, cx| {
                let TimeFieldEvent::Change(at) = *e;
                if let Some(d) = &mut this.detail
                    && d.time_seen.is_some()
                    && d.time_seen != Some(at)
                {
                    d.time_seen = Some(at);
                    let id = d.id.clone();
                    this.change_when(&id, cx, |w| w.time = Some(at));
                }
            }),
            cx.subscribe_in(&every, window, |this, input, e: &InputEvent, window, cx| match e {
                InputEvent::Change => this.typed_every(cx),
                // 不是 1 到 999 的数:恢复原来的
                InputEvent::Blur | InputEvent::PressEnter { .. } => {
                    if let Some(n) = this.detail.as_ref().and_then(|d| d.every_seen) {
                        input.update(cx, |s, cx| s.set_value(n.to_string(), window, cx));
                    }
                }
                _ => {}
            }),
        ];
        self.detail = Some(Detail {
            id: t.id,
            title,
            note,
            step,
            calendar,
            time,
            when_open: false,
            when_focus: cx.focus_handle().tab_stop(true),
            time_scroll: ScrollHandle::new(),
            custom: false,
            every,
            title_seen: t.title,
            note_seen: t.note,
            due_seen: t.due,
            time_seen: t.time,
            every_seen: t.repeat.map(|r| r.every),
            step_edit: None,
            typing: 0,
            _subs: subs,
        });
        cx.notify();
    }

    /// 先保存没保存的文字
    pub(crate) fn close_detail(&mut self, cx: &mut Context<Self>) {
        self.finish_step(cx);
        self.save_detail(cx);
        self.detail = None;
        cx.notify();
    }

    /// 改了循环的间隔
    fn typed_every(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.detail else { return };
        let n = d.every.read(cx).value().trim().parse().ok().filter(|n| (1..=MAX_EVERY).contains(n));
        let (Some(n), Some(old)) = (n, d.every_seen) else { return };
        if n != old {
            d.every_seen = Some(n);
            let id = d.id.clone();
            self.change_when(&id, cx, |w| w.repeat = w.repeat.map(|r| Repeat::new(n, r.unit)));
        }
    }

    fn typed(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.detail else { return };
        d.typing += 1;
        let (n, id) = (d.typing, d.id.clone());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                if this.detail.as_ref().is_some_and(|d| d.typing == n && d.id == id) {
                    this.save_detail(cx);
                }
            });
        })
        .detach();
    }

    /// 保存标题和备注里没保存的文字
    pub(crate) fn save_detail(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.detail else { return };
        let mut edits = Vec::new();
        let raw = d.title.read(cx).value().to_string();
        if raw != d.title_seen
            && let Some(title) = plan::clean_title(&raw)
        {
            if title != d.title_seen {
                edits.extend(Model::set_title(&d.id, &title));
            }
            d.title_seen = title;
        }
        let note = d.note.read(cx).value().to_string();
        if note != d.note_seen {
            edits.extend(Model::set_note(&d.id, &note));
            d.note_seen = note;
        }
        if !edits.is_empty() {
            self.edit(edits, cx);
        }
    }

    /// 保存标题,并让输入框显示存下来的样子:删空了的恢复原来的,粘贴进来的换行变成空格
    fn save_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.save_detail(cx);
        if let Some(d) = &self.detail
            && d.title.read(cx).value() != d.title_seen.as_str()
        {
            let t = d.title_seen.clone();
            d.title.update(cx, |s, cx| s.set_value(t, window, cx));
        }
    }

    /// 数据变了(可能是同步来的):更新没在改的输入框;任务没了就关掉详情
    pub(crate) fn refresh_detail(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.detail else { return };
        let Some(t) = self.model.task(&d.id) else {
            self.detail = None;
            return;
        };
        if t.title != d.title_seen && d.title.read(cx).value() == d.title_seen.as_str() {
            d.title_seen = t.title.clone();
            d.title.update(cx, |s, cx| s.set_value(t.title.clone(), window, cx));
        }
        if t.note != d.note_seen && d.note.read(cx).value() == d.note_seen.as_str() {
            d.note_seen = t.note.clone();
            d.note.update(cx, |s, cx| s.set_value(t.note.clone(), window, cx));
        }
        if t.due != d.due_seen {
            d.due_seen = t.due;
            d.calendar.update(cx, |s, cx| s.set_date(Date::Single(t.due), window, cx));
        }
        if t.time != d.time_seen {
            d.time_seen = t.time;
            if let Some(at) = t.time {
                d.time.update(cx, |s, cx| s.set_time(at, window, cx));
            }
        }
        let every = t.repeat.map(|r| r.every);
        if every != d.every_seen {
            d.every_seen = every;
            if every.is_none() {
                d.custom = false;
            }
            d.every.update(cx, |s, cx| s.set_value(every.map(|n| n.to_string()).unwrap_or_default(), window, cx));
        }
        if d.step_edit.as_ref().is_some_and(|(id, _, _)| !t.steps.iter().any(|s| s.id == *id)) {
            d.step_edit = None;
        }
    }

    fn add_step(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &self.detail else { return };
        let Some(title) = plan::clean_title(&d.step.read(cx).value()) else { return };
        let input = d.step.clone();
        let edits = self.model.add_step(&new_id(), &d.id, &title, self.clock_ms());
        if self.edit(edits, cx) {
            input.update(cx, |s, cx| s.set_value("", window, cx));
        }
    }

    fn edit_step(&mut self, id: &str, title: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.finish_step(cx);
        let input = cx.new(|cx| InputState::new(window, cx));
        input.update(cx, |s, cx| {
            s.set_value(title.to_string(), window, cx);
            s.focus(window, cx);
        });
        let sub = cx.subscribe_in(&input, window, |this, _, e: &InputEvent, _, cx| match e {
            InputEvent::PressEnter { .. } | InputEvent::Blur => this.finish_step(cx),
            _ => {}
        });
        if let Some(d) = &mut self.detail {
            d.step_edit = Some((id.to_string(), input, sub));
        }
        cx.notify();
    }

    fn finish_step(&mut self, cx: &mut Context<Self>) {
        let Some((id, input, _sub)) = self.detail.as_mut().and_then(|d| d.step_edit.take()) else { return };
        if let Some(title) = plan::clean_title(&input.read(cx).value()) {
            self.edit(Model::set_step_title(&id, &title), cx);
        }
        cx.notify();
    }

    pub(crate) fn render_detail(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let look = &self.look;
        let d = self.detail.as_ref()?;
        let t = self.model.task(&d.id)?;
        let id = t.id.clone();
        let done = t.is_done();
        let star = t.star;

        let mark = focus_ring(check("detail-check", done, 20., look), look.mark).on_click(cx.listener({
            let id = id.clone();
            move |this, _, _, cx| {
                this.save_detail(cx);
                this.set_done(&id, !done, cx);
            }
        }));
        let (icon, tip) = if star { (Lucide::StarFill, "取消重要") } else { (Lucide::Star, "标为重要") };
        let star_btn = icon_btn("detail-star", icon, tip, if star { look.mark } else { look.paper_muted }, look).on_click(cx.listener({
            let id = id.clone();
            move |this, _, _, cx| {
                this.edit(Model::set_star(&id, !star), cx);
            }
        }));
        let close = icon_btn("close-detail", Lucide::X, "关闭（Esc）", look.paper_muted, look).on_click(cx.listener(|this, _, _, cx| this.close_detail(cx)));
        // 最小一号上下没有内边距,左右各 4,用负边距抵掉,字才和别的行对齐
        let title = Textarea::new(&d.title)
            .appearance(false)
            .xsmall()
            .text_size(px(16.))
            .line_height(px(24.))
            .font_weight(FontWeight::SEMIBOLD)
            .when(done, |el| el.line_through().text_color(look.paper_muted));

        let me = cx.entity().downgrade();
        let mut lists = vec![(INBOX.to_string(), INBOX_NAME.to_string())];
        lists.extend(self.model.lists.iter().map(|l| (l.id.clone(), self.model.list_label(&l.id))));
        let (tid, tlist) = (id.clone(), t.list.clone());
        let has_emoji = self.model.list(&t.list).is_some_and(|l| !l.emoji.is_empty());
        let list = Button::new("detail-list")
            .ghost()
            .h(px(26.))
            .px(px(6.))
            .text_size(px(12.))
            .text_color(look.paper_muted)
            .when(!has_emoji, |b| b.icon(Icon::new(if t.list == INBOX { Lucide::Inbox } else { Lucide::List }).with_size(px(13.))))
            .label(self.model.list_label(&t.list))
            .tooltip("移到别的清单")
            .dropdown_caret(true)
            .dropdown_menu(move |mut menu, _, _| {
                menu = menu.min_w(px(180.)).max_h(px(320.)).scrollable(true);
                for (l, name) in &lists {
                    let (me, id, l2) = (me.clone(), tid.clone(), l.clone());
                    menu = menu.item(PopupMenuItem::new(name.clone()).checked(*l == tlist).on_click(move |_, _, cx| {
                        let _ = me.update(cx, |this, cx| this.move_to_list(&id, &l2, cx));
                    }));
                }
                menu
            });
        let head = v_flex()
            .child(
                h_flex()
                    .items_start()
                    .gap(px(10.))
                    .child(div().pt(px(4.)).child(mark))
                    .child(div().flex_1().min_w_0().mx(px(-4.)).pt(px(2.)).child(title))
                    .child(h_flex().flex_shrink_0().child(star_btn).child(close)),
            )
            .child(h_flex().pl(px(24.)).child(list));

        let steps = self.render_steps(t, d, cx);
        let schedule = self.render_schedule(t, d, cx);
        let foot = h_flex()
            .h(px(40.))
            .items_center()
            .child(div().flex_1().text_size(px(12.)).text_color(look.paper_muted).child(SharedString::from(foot_text(t))))
            .child(icon_btn("detail-delete", Lucide::Trash, "删除任务", look.paper_muted, look).on_click(cx.listener(move |this, _, _, cx| {
                this.save_detail(cx);
                this.delete_task(&id, cx);
            })));

        Some(
            v_flex()
                .id("detail")
                .key_context(DETAIL_CONTEXT)
                .test_support()
                .w(WIDTH)
                .h_full()
                .flex_shrink_0()
                .text_color(look.paper_text)
                .child(div().px(px(16.)).pt(px(16.)).pb(px(6.)).child(head))
                .child(
                    div().flex_1().min_h_0().child(
                        div().size_full().overflow_y_scrollbar().child(
                            v_flex()
                                .px(px(16.))
                                .pb(px(12.))
                                .gap(px(12.))
                                .child(schedule.mx(px(-6.)))
                                .child(rule(look))
                                .child(steps)
                                .child(rule(look))
                                .child(div().mx(px(-4.)).child(Textarea::new(&d.note).appearance(false).xsmall().text_size(px(14.)).line_height(px(22.)))),
                        ),
                    ),
                )
                .child(div().px(px(16.)).flex_shrink_0().child(rule(look)).child(foot)),
        )
    }

    fn render_steps(&self, t: &Task, d: &Detail, cx: &mut Context<Self>) -> Div {
        let look = &self.look;
        let id = t.id.clone();
        let (finished, all) = t.progress();
        let ordered = t.ordered;
        let mut steps = v_flex().child(
            h_flex()
                .h(px(28.))
                .gap(px(6.))
                .items_center()
                .text_size(px(12.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("子任务"))
                .child(div().flex_1().text_color(look.paper_muted).when(all > 0, |el| el.child(format!("{finished}/{all}"))))
                .when(all > 1 || ordered, |el| {
                    let id = id.clone();
                    let (tip, color) = if ordered { ("正在按顺序完成，点一下取消", look.link) } else { ("按顺序完成：前面的做完才能勾后面的", look.paper_muted) };
                    el.child(icon_btn("ordered", Lucide::ListOrdered, tip, color, look).when(ordered, |el| el.bg(look.mark_soft)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.edit(Model::set_ordered(&id, !ordered), cx);
                        },
                    )))
                }),
        );
        let line = look.mark;
        for (i, s) in t.steps.iter().enumerate() {
            let (sid, on, text) = (s.id.clone(), s.done, s.title.clone());
            let editing = d.step_edit.as_ref().filter(|(i, _, _)| *i == s.id);
            // 按顺序完成时,前面的没做完就锁着
            let locked = if on { None } else { t.blocked_by(&s.id) };
            let mark = match locked {
                Some(first) => {
                    let tip = SharedString::from(format!("先完成「{}」", first.title));
                    div()
                        .id(SharedString::from(format!("step-lock-{sid}")))
                        .test_support()
                        .flex()
                        .items_center()
                        .justify_center()
                        .flex_shrink_0()
                        .size(px(16.))
                        .text_color(look.paper_muted)
                        .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .child(Icon::new(Lucide::Lock).with_size(px(13.)))
                }
                None => check(SharedString::from(format!("step-check-{sid}")), on, 16., look).on_click(cx.listener({
                    let (id, sid) = (id.clone(), sid.clone());
                    move |this, _, _, cx| {
                        let edits = this.model.set_step_done(&id, &sid, !on);
                        if this.edit(edits, cx) && !on {
                            this.cheer(Sound::Step);
                        }
                    }
                })),
            };
            let drag = DragStep { id: sid.clone(), title: text.clone().into() };
            steps = steps.child(
                h_flex()
                    .id(SharedString::from(format!("step-row-{sid}")))
                    .test_support()
                    .group("step")
                    .gap(px(10.))
                    .min_h(px(32.))
                    .items_center()
                    .border_b_2()
                    .border_color(transparent_black())
                    .on_drag(drag, |d, _, _, cx| cx.new(|cx| Preview::new(d.title.clone(), cx)))
                    .drag_over::<DragStep>(move |s, _, _, _| s.border_color(line))
                    .on_drop(cx.listener({
                        let (id, sid) = (id.clone(), sid.clone());
                        move |this, d: &DragStep, _, cx| {
                            let edits = this.model.move_step(&id, &d.id, &sid);
                            this.edit(edits, cx);
                        }
                    }))
                    .child(mark)
                    .when(ordered, |el| el.child(div().text_size(px(12.)).text_color(look.paper_muted).child(format!("{}.", i + 1))))
                    .child(match editing {
                        Some((_, input, _)) => div().flex_1().min_w_0().child(Input::new(input).small()).into_any_element(),
                        None => div()
                            .id(SharedString::from(format!("step-{sid}")))
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.5))
                            .cursor_text()
                            .when(on, |el| el.line_through().text_color(look.paper_muted))
                            .when(locked.is_some(), |el| el.text_color(look.paper_muted))
                            .child(SharedString::from(text.clone()))
                            .on_click(cx.listener({
                                let sid = sid.clone();
                                move |this, _, window, cx| this.edit_step(&sid, &text, window, cx)
                            }))
                            .into_any_element(),
                    })
                    .child(
                        div().opacity(0.).group_hover("step", |s| s.opacity(1.)).child(
                            icon_btn(SharedString::from(format!("step-del-{sid}")), Lucide::X, "删除子任务", look.paper_muted, look).tab_stop(false).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.edit_undoable(Model::delete_step(&sid), "已删除子任务".into(), cx);
                                }),
                            ),
                        ),
                    ),
            );
        }
        steps.child(
            h_flex()
                .h(px(32.))
                .gap(px(10.))
                .items_center()
                .child(Icon::new(Lucide::Plus).with_size(px(16.)).flex_shrink_0().text_color(look.mark))
                .child(div().flex_1().min_w_0().child(Input::new(&d.step).appearance(false).px_0().text_size(px(13.5)))),
        )
    }
}

fn foot_text(t: &Task) -> String {
    match t.done {
        Some(ms) => format!("{} 完成", crate::sync_ui::when_text(ms)),
        None => format!("{} 创建", crate::sync_ui::when_text(t.created)),
    }
}
