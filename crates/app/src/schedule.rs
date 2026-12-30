//! 详情里的时间安排:日期、准确时间、提醒、循环。规则在 `plan::time` 里。

use chrono::{Days, Months, NaiveDate, NaiveDateTime, NaiveTime, Timelike as _};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::base::Date;
use gpui_kit::component::button::Button;
use gpui_kit::component::calendar::Calendar;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::time_field::TimeField;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use plan::time::{self, REMINDERS, Repeat, Unit, When, remind_text};
use plan::view::{due_text, late_text, long_text, next_monday};
use plan::{Model, Task};

use crate::detail::Detail;
use crate::theme_ui::{BtnKind, Node, PropRow, check, chip, focus_ring, icon_btn, text_btn};
use crate::window::{MainWindow, Sound};

/// 时间列表的行高、总高
const TIME_ROW: Pixels = px(28.);
const TIME_LIST: Pixels = px(204.);

/// 推迟提醒能选的时间
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Later {
    Minutes(i64),
    Tomorrow,
}

pub(crate) const LATER: [(Later, &str, &str); 7] = [
    (Later::Minutes(5), "later-5", "5 分钟"),
    (Later::Minutes(10), "later-10", "10 分钟"),
    (Later::Minutes(30), "later-30", "30 分钟"),
    (Later::Minutes(60), "later-60", "1 小时"),
    (Later::Minutes(180), "later-180", "3 小时"),
    (Later::Minutes(720), "later-720", "12 小时"),
    (Later::Tomorrow, "later-tomorrow", "明天"),
];

impl Later {
    pub fn until(self, now: NaiveDateTime, all_day: NaiveTime) -> NaiveDateTime {
        match self {
            // 时间只存到分钟:往上取整,不会提早
            Later::Minutes(n) => time::minute(now + chrono::Duration::minutes(n) + chrono::Duration::seconds(59)),
            Later::Tomorrow => (now.date() + Days::new(1)).and_time(all_day),
        }
    }
}

/// 今天 15:00
pub(crate) fn moment_text(t: NaiveDateTime, today: NaiveDate) -> String {
    format!("{} {}", due_text(t.date(), today), t.format("%H:%M"))
}

impl MainWindow {
    /// 改时间安排;`f` 收到现在的安排
    pub(crate) fn change_when(&mut self, id: &str, cx: &mut Context<Self>, f: impl FnOnce(&mut When)) {
        let Some(t) = self.model.task(id) else { return };
        let mut w = When::of(t);
        f(&mut w);
        let edits = self.model.set_when(id, w, self.clock());
        self.edit(edits, cx);
    }

    pub(crate) fn set_day(&mut self, id: &str, day: Option<NaiveDate>, cx: &mut Context<Self>) {
        let edits = self.model.set_day(id, day, self.clock());
        self.edit(edits, cx);
    }

    pub(crate) fn set_done(&mut self, id: &str, done: bool, cx: &mut Context<Self>) {
        let Some(t) = self.model.task(id).cloned() else { return };
        let edits = self.model.set_done(id, done, self.clock_ms());
        if !done {
            // 刚勾掉又点一下:还是原来那一行,不用等它离开
            self.leaving = None;
            self.edit(edits, cx);
            return;
        }
        self.hold_page(id, cx);
        if self.edit_with_undo(edits, Model::restore(&t), self.done_text(&t, None), cx) {
            self.cheer(Sound::Task);
        }
    }

    /// 完成以后撤销条上写的;重复的任务说一声下一次是什么时候。`on`:完成的是哪一次
    pub(crate) fn done_text(&self, t: &Task, on: Option<NaiveDateTime>) -> String {
        let all_day = self.settings.now.all_day();
        let next = t.repeat.zip(on.or(t.at(all_day))).and_then(|(r, on)| r.next(on));
        match next {
            Some(n) if t.time.is_some() => format!("已完成「{}」，下一次是{}", t.title, moment_text(n, self.today)),
            Some(n) => format!("已完成「{}」，下一次是{}", t.title, due_text(n.date(), self.today)),
            None => format!("已完成「{}」", t.title),
        }
    }

    /// 循环的任务跳过 `on` 这一次
    pub(crate) fn skip(&mut self, id: &str, on: Option<NaiveDateTime>, cx: &mut Context<Self>) {
        let Some(t) = self.model.task(id).cloned() else { return };
        let edits = self.model.skip(id, on, self.clock());
        if edits.is_empty() {
            return;
        }
        self.edit_with_undo(edits, Model::restore(&t), String::new(), cx);
        let next = self.model.task(id).and_then(|t| plan::view::when_text(t, self.today)).unwrap_or_default();
        if let Some(u) = &mut self.undo {
            u.text = format!("「{}」跳过一次，下一次是{next}", t.title).into();
        }
    }

    pub(crate) fn remind_later(&mut self, id: &str, later: Later, cx: &mut Context<Self>) {
        let now = self.clock();
        let until = later.until(now, self.settings.now.all_day());
        self.edit(Model::snooze(id, now, until), cx);
    }

    /// 去掉日期;时间、提醒、重复都依附于它,一起去掉
    pub(crate) fn clear_when(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(t) = self.model.task(id) else { return };
        if t.due.is_none() {
            return;
        }
        let more = !t.remind.is_empty() || t.repeat.is_some();
        // 撤销要连提醒和重复一起写回去,`Model::restore` 不管这两样
        let back = self.model.set_when(id, When::of(t), self.clock());
        let edits = self.model.set_day(id, None, self.clock());
        let text = if more { "已清除日期，提醒和重复也一起去掉了" } else { "已清除日期" };
        self.edit_with_undo(edits, back, text.into(), cx);
    }

    // ------------------------------------------------------------ 日期时间弹层

    /// 打开日期弹层(点那一行,或按 Ctrl+D)
    pub(crate) fn open_when(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let clock = self.clock();
        let Some(d) = &mut self.detail else { return };
        d.when_open = true;
        let (due, at) = (d.due_seen, d.time_seen);
        d.calendar.update(cx, |s, cx| s.set_date(Date::Single(due.or(Some(clock.date()))), window, cx));
        if due.is_none() {
            // 翻到这个月,但不选中哪一天
            d.calendar.update(cx, |s, cx| s.set_date(Date::Single(None), window, cx));
        }
        // 时间列表停在选好的时间,前面露出一行。没选过的:今天停在接下来的时间,别的日子停在早上 8 点
        let slot = match at {
            Some(at) => at.hour() * 2 + at.minute() / 30,
            None if due.is_none_or(|d| d <= clock.date()) => clock.hour() * 2 + clock.minute() / 30 + 1,
            None => 16,
        };
        // 第 0 行是"全天",所以第 slot 个时间前面正好还有 slot 行。
        // 直接设位置:第一次打开时列表还没布局,按第几项滚动会算错
        let y = (TIME_ROW * slot as f32).min(TIME_ROW * 49. - TIME_LIST);
        d.time_scroll.set_offset(point(px(0.), -y));
        cx.notify();
    }

    pub(crate) fn close_when(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = &mut self.detail else { return };
        d.when_open = false;
        let due = d.due_seen;
        d.calendar.update(cx, |s, cx| s.set_date(Date::Single(due), window, cx));
        cx.notify();
    }

    /// 用键盘在月历里移动;按回车才算选中
    fn calendar_key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let today = self.today;
        let Some(d) = &self.detail else { return };
        let at = d.calendar.read(cx).date().start();
        let from = at.unwrap_or(today);
        let to = match e.keystroke.key.as_str() {
            "left" => from.checked_sub_days(Days::new(1)),
            "right" => from.checked_add_days(Days::new(1)),
            "up" => from.checked_sub_days(Days::new(7)),
            "down" => from.checked_add_days(Days::new(7)),
            "pageup" => from.checked_sub_months(Months::new(1)),
            "pagedown" => from.checked_add_months(Months::new(1)),
            "enter" => {
                let id = d.id.clone();
                if at.is_some() && at != d.due_seen {
                    self.set_day(&id, at, cx);
                }
                self.close_when(window, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        // 还没选过日期时,第一下先落在今天
        let to = if at.is_none() { Some(today) } else { to };
        d.calendar.update(cx, |s, cx| s.set_date(Date::Single(to.or(at)), window, cx));
        cx.stop_propagation();
        cx.notify();
    }

    /// 日期那一行写什么、什么颜色
    fn when_label(&self, t: &Task) -> (String, Hsla) {
        let look = &self.look;
        let Some(due) = t.due else { return ("添加日期".into(), look.paper_muted) };
        let mut text = long_text(due, self.today);
        if let Some(at) = t.time {
            text += &at.format(" %H:%M").to_string();
        }
        if t.is_late(self.now) {
            return (format!("{text} · {}", late_text(due, self.today)), look.danger);
        }
        (text, if due == self.today && !t.is_done() { look.link } else { look.paper_text })
    }

    pub(crate) fn render_schedule(&self, t: &Task, d: &Detail, cx: &mut Context<Self>) -> Div {
        v_flex().gap(px(2.)).child(self.render_when(t, d, cx)).child(self.render_remind(t, cx)).child(self.render_repeat(t, d, cx))
    }

    /// 一行属性,有值时右边有个去掉它的叉
    fn prop(&self, name: &'static str, row: impl IntoElement, clear: Option<Node>) -> Div {
        div().group(name).relative().w_full().child(row).when_some(clear, |el, x| {
            el.child(div().absolute().top(px(2.)).right(px(2.)).opacity(0.).group_hover(name, |s| s.opacity(1.)).child(x.tab_stop(false)))
        })
    }

    fn render_when(&self, t: &Task, d: &Detail, cx: &mut Context<Self>) -> Div {
        let look = &self.look;
        let (text, color) = self.when_label(t);
        let icon = match (t.is_late(self.now), t.due) {
            (true, _) => Lucide::CalendarX,
            (_, None) => Lucide::CalendarPlus,
            _ => Lucide::Calendar,
        };
        let me = cx.entity().downgrade();
        let panel = Popover::new("when")
            .anchor(Anchor::TopRight)
            .open(d.when_open)
            .track_focus(&d.when_focus)
            .trigger_style(StyleRefinement::default().w_full())
            .on_open_change({
                let me = me.clone();
                move |open, window, cx| {
                    let _ = me.update(cx, |this, cx| if *open { this.open_when(window, cx) } else { this.close_when(window, cx) });
                }
            })
            .trigger(PropRow::new("when-btn", icon, text, color, look))
            .content(move |_, window, cx| me.update(cx, |this, cx| this.when_panel(window, cx)).ok().flatten().unwrap_or_else(|| div().into_any_element()));
        let id = t.id.clone();
        let clear = t.due.is_some().then(|| {
            icon_btn("when-clear", Lucide::X, "清除日期", look.paper_muted, look).on_click(cx.listener(move |this, _, _, cx| this.clear_when(&id, cx)))
        });
        self.prop("when-row", panel, clear)
    }

    /// 弹层的内容:上面是常用的日子,左边月历,右边时间。每次改动马上保存
    fn when_panel(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let look = self.look.clone();
        let d = self.detail.as_ref()?;
        let t = self.model.task(&d.id)?.clone();
        let today = self.today;

        let mut quick = h_flex().gap(px(6.));
        for (name, text, date) in [
            ("due-today", "今天", today),
            ("due-tomorrow", "明天", today + Days::new(1)),
            ("due-monday", "下周一", next_monday(today)),
            ("due-week", "一周后", today + Days::new(7)),
        ] {
            let id = t.id.clone();
            // 周一这天"下周一"和"一周后"是同一天,只标前一个
            let on = t.due == Some(date) && !(name == "due-week" && date == next_monday(today));
            quick = quick.child(chip(name, text, on, &look).flex_1().px(px(0.)).on_click(cx.listener(move |this, _, window, cx| {
                this.set_day(&id, Some(date), cx);
                this.close_when(window, cx);
            })));
        }

        let calendar = focus_ring(
            div()
                .id("when-calendar")
                .track_focus(&d.when_focus)
                .w(px(204.))
                .p(px(2.))
                // 有的月份五行有的六行,高度固定才不会跳
                .h(px(238.))
                .flex_shrink_0()
                .rounded(look.radius)
                .border_2()
                .border_color(transparent_black()),
            look.mark,
        )
        .on_key_down(cx.listener(Self::calendar_key))
        .child(Calendar::new(&d.calendar).small().first_day_of_week(chrono::Weekday::Mon).border_0().p_0().w(px(196.)));

        // 按小时、分钟重复的必须有时间
        let fixed = t.repeat.is_some_and(|r| r.unit.within_day());
        let field = match t.time {
            Some(_) => TimeField::new(&d.time).w_full().h(px(28.)).into_any_element(),
            None => {
                let id = t.id.clone();
                let next = (self.clock().hour() + 1) % 24;
                div()
                    .id("time-on")
                    .test_support()
                    .h(px(28.))
                    .w_full()
                    .flex()
                    .items_center()
                    .px(px(8.))
                    .rounded(look.radius)
                    .border_1()
                    .border_color(look.row_line)
                    .text_color(look.paper_muted)
                    .cursor_text()
                    .child("--:--")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.set_time(&id, NaiveTime::from_hms_opt(next, 0, 0), cx);
                        if let Some(d) = &this.detail {
                            d.time.read(cx).focus_handle(cx).focus(window, cx);
                        }
                    }))
                    .into_any_element()
            }
        };
        let item = |name: SharedString, text: SharedString, on: bool, off: bool| {
            let hover = look.paper_hover;
            let el = h_flex()
                .id(name)
                .test_support()
                .h(TIME_ROW)
                .flex_shrink_0()
                .px(px(6.))
                .rounded(look.radius)
                .border_2()
                .border_color(transparent_black())
                .text_size(px(13.))
                .child(div().flex_1().child(text))
                .when(on, |el| el.bg(look.mark_soft).text_color(look.link).child(Icon::new(Lucide::Check).with_size(px(13.))));
            if off { el.opacity(0.4) } else { focus_ring(el, look.mark).cursor_pointer().when(!on, |el| el.hover(move |s| s.bg(hover))) }
        };
        let id = t.id.clone();
        let mut times = v_flex().id("time-list").h(TIME_LIST).overflow_y_scroll().track_scroll(&d.time_scroll).child(
            item("time-none".into(), "全天".into(), t.due.is_some() && t.time.is_none(), fixed)
                .when(fixed, |el| el.tooltip(|window, cx| Tooltip::new("每隔几小时、几分钟重复的任务要有具体时间").build(window, cx)))
                .when(!fixed, |el| {
                    let id = id.clone();
                    el.on_click(cx.listener(move |this, _, _, cx| this.set_time(&id, None, cx)))
                }),
        );
        for n in 0..48 {
            let at = NaiveTime::from_hms_opt(n / 2, n % 2 * 30, 0);
            let text = format!("{:02}:{:02}", n / 2, n % 2 * 30);
            let id = id.clone();
            times = times
                .child(item(format!("time-{text}").into(), text.into(), t.time == at, false).on_click(cx.listener(move |this, _, _, cx| this.set_time(&id, at, cx))));
        }
        let right = v_flex()
            .w(px(98.))
            .gap(px(6.))
            // 在时间框里按回车就是选好了
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if e.keystroke.key == "enter" && this.detail.as_ref().is_some_and(|d| d.time.read(cx).focus_handle(cx).is_focused(window)) {
                    this.close_when(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(field)
            .child(times);

        let foot = h_flex()
            .items_center()
            .when(t.due.is_some(), |el| {
                let id = t.id.clone();
                el.child(
                    text_btn("due-none", "清除日期", BtnKind::Danger, true, &look)
                        .px(px(8.))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.clear_when(&id, cx);
                            this.close_when(window, cx);
                        })),
                )
            })
            .child(div().flex_1())
            .child(text_btn("when-done", "完成", BtnKind::Primary, true, &look).on_click(cx.listener(|this, _, window, cx| this.close_when(window, cx))));

        Some(
            v_flex()
                .w(px(324.))
                .gap(px(10.))
                .text_size(px(13.))
                .text_color(look.paper_text)
                .child(quick)
                .child(h_flex().items_start().child(calendar).child(div().w(px(1.)).h(px(238.)).mx(px(10.)).bg(look.row_line)).child(right))
                .child(foot)
                .into_any_element(),
        )
    }

    /// 改时间。月历里用方向键移到了别的日子还没按回车时,连日期一起保存
    fn set_time(&mut self, id: &str, at: Option<NaiveTime>, cx: &mut Context<Self>) {
        let day = self.detail.as_ref().and_then(|d| d.calendar.read(cx).date().start());
        let today = self.today;
        self.change_when(id, cx, |w| {
            w.time = at;
            w.due = day.or(w.due).or(Some(today));
        });
    }

    // ------------------------------------------------------------ 提醒

    fn render_remind(&self, t: &Task, cx: &mut Context<Self>) -> Div {
        let look = self.look.clone();
        let all_day = self.settings.now.all_day();
        let (id, picked, at, today) = (t.id.clone(), t.remind.clone(), t.at(all_day), self.today);
        let mut label = match picked.as_slice() {
            [] => "添加提醒".to_string(),
            v if v.len() <= 2 => v.iter().map(|m| remind_text(*m)).collect::<Vec<_>>().join("、"),
            v => format!("{} 等 {} 个", remind_text(v[0]), v.len()),
        };
        if let Some(until) = t.snooze.filter(|s| *s > self.now && !t.is_done()) {
            label += &format!(" · 推迟到 {}", moment_text(until, today));
        }
        let me = cx.entity().downgrade();
        let no_clock = t.due.is_some() && t.time.is_none();
        let (icon, color) = if picked.is_empty() { (Lucide::BellPlus, look.paper_muted) } else { (Lucide::Bell, look.paper_text) };
        let menu = Popover::new("remind")
            .anchor(Anchor::TopRight)
            .trigger_style(StyleRefinement::default().w_full())
            .trigger(PropRow::new("remind-btn", icon, label, color, &look))
            .content(move |_, _, _| {
                let mut list = v_flex().w(px(260.)).gap(px(1.)).text_color(look.paper_text).child(
                    div().px(px(6.)).pb(px(4.)).text_size(px(12.)).text_color(look.paper_muted).child(if no_clock {
                        format!("可以选多个。没有具体时间，按 {} 算", all_day.format("%H:%M"))
                    } else {
                        "可以选多个".to_string()
                    }),
                );
                let hover = look.paper_hover;
                // 可以勾好几个:点了不关
                for m in REMINDERS {
                    let on = picked.contains(&m);
                    let (me, id) = (me.clone(), id.clone());
                    let row = h_flex()
                        .id(SharedString::from(format!("remind-{m}")))
                        .test_support()
                        .h(px(30.))
                        .px(px(6.))
                        .gap(px(8.))
                        .items_center()
                        .rounded(look.radius)
                        .border_2()
                        .border_color(transparent_black())
                        .text_size(px(13.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .child(check(SharedString::from(format!("remind-check-{m}")), on, 16., &look))
                        .child(div().flex_1().child(remind_text(m)))
                        .children(at.map(|at| div().text_size(px(12.)).text_color(look.paper_muted).child(moment_text(at - chrono::Duration::minutes(m), today))));
                    list = list.child(focus_ring(row, look.mark).on_click(move |_, _, cx| {
                        let _ = me.update(cx, |this, cx| this.change_when(&id, cx, |w| if on { w.remind.retain(|x| *x != m) } else { w.remind.push(m) }));
                    }));
                }
                list
            });
        let look = &self.look;
        let id = t.id.clone();
        let clear = (!t.remind.is_empty()).then(|| {
            icon_btn("remind-clear", Lucide::X, "不提醒", look.paper_muted, look)
                .on_click(cx.listener(move |this, _, _, cx| this.change_when(&id, cx, |w| w.remind.clear())))
        });
        self.prop("remind-row", menu, clear)
    }

    // ------------------------------------------------------------ 重复

    fn render_repeat(&self, t: &Task, d: &Detail, cx: &mut Context<Self>) -> Div {
        let look = &self.look;
        let (id, now, done) = (t.id.clone(), t.repeat, t.is_done());
        let me = cx.entity().downgrade();
        let presets = [None, Some(Unit::Day), Some(Unit::Week), Some(Unit::Month), Some(Unit::Year)];
        // 不是上面几样的,就在下面一行里改
        let custom = now.is_some_and(|r| d.custom || r.every != 1 || r.unit.within_day());
        let label = match (now, t.next_at(self.settings.now.all_day())) {
            (None, _) => "设置重复".to_string(),
            (Some(r), Some(n)) => {
                let next = if t.time.is_some() { moment_text(n, self.today) } else { due_text(n.date(), self.today) };
                format!("{} · 下一次 {next}", r.text())
            }
            (Some(r), None) => r.text(),
        };
        let color = if now.is_some() { look.paper_text } else { look.paper_muted };
        let menu = PropRow::new("repeat-btn", Lucide::Repeat, label, color, look).dropdown_menu_with_anchor(Anchor::TopRight, {
            let (me, id) = (me.clone(), id.clone());
            move |mut menu, _, _| {
                menu = menu.min_w(px(180.));
                for u in presets {
                    let r = u.map(|u| Repeat::new(1, u));
                    let on = !custom && now.map(|r| r.unit) == u;
                    let (me, id) = (me.clone(), id.clone());
                    menu = menu.item(PopupMenuItem::new(r.map_or("不重复".to_string(), |r| r.text())).checked(on).on_click(move |_, _, cx| {
                        let _ = me.update(cx, |this, cx| {
                            if let Some(d) = &mut this.detail {
                                d.custom = false;
                            }
                            this.change_when(&id, cx, |w| w.repeat = r);
                        });
                    }));
                }
                let (m, i) = (me.clone(), id.clone());
                menu = menu.item(PopupMenuItem::new("自定义…").checked(custom).on_click(move |_, _, cx| {
                    let _ = m.update(cx, |this, cx| this.custom_repeat(&i, cx));
                }));
                if now.is_some() && !done {
                    let (me, id) = (me.clone(), id.clone());
                    menu = menu.separator().item(PopupMenuItem::new("跳过这次").icon(Icon::new(Lucide::SkipForward)).on_click(move |_, _, cx| {
                        let _ = me.update(cx, |this, cx| this.skip(&id, None, cx));
                    }));
                }
                menu
            }
        });
        let clear = now.map(|_| {
            let id = id.clone();
            icon_btn("repeat-clear", Lucide::X, "不重复", look.paper_muted, look)
                .on_click(cx.listener(move |this, _, _, cx| this.change_when(&id, cx, |w| w.repeat = None)))
        });
        let row = self.prop("repeat-row", menu, clear);
        let Some(r) = now.filter(|_| custom) else { return row };
        let units = Button::new("repeat-unit").outline().h(px(28.)).text_size(px(13.)).label(r.unit.name()).dropdown_caret(true).dropdown_menu(move |mut menu, _, _| {
            for u in Unit::ALL {
                let (me, id) = (me.clone(), id.clone());
                menu = menu.item(PopupMenuItem::new(u.name()).checked(u == r.unit).on_click(move |_, _, cx| {
                    let _ = me.update(cx, |this, cx| this.change_when(&id, cx, |w| w.repeat = Some(Repeat::new(r.every, u))));
                }));
            }
            menu
        });
        v_flex().gap(px(2.)).child(row).child(
            h_flex()
                .h(px(32.))
                .pl(px(34.))
                .gap(px(8.))
                .items_center()
                .text_size(px(13.))
                .child("每")
                .child(div().w(px(60.)).child(Input::new(&d.every).h(px(28.))))
                .child(units),
        )
    }

    /// 选了"自定义":显示间隔那一行;还没有重复的,先给每 2 天
    fn custom_repeat(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(d) = &mut self.detail {
            d.custom = true;
        }
        if self.model.task(id).is_some_and(|t| t.repeat.is_none()) {
            self.change_when(id, cx, |w| w.repeat = Some(Repeat::new(2, Unit::Day)));
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, NaiveTime};

    use super::{Later, moment_text};

    #[test]
    fn later() {
        let now = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap().and_hms_opt(23, 58, 20).unwrap();
        let nine = NaiveTime::from_hms_opt(9, 0, 0).unwrap();
        assert_eq!(Later::Minutes(5).until(now, nine).to_string(), "2026-12-27 00:04:00");
        assert_eq!(Later::Tomorrow.until(now, nine).to_string(), "2026-12-27 09:00:00");
        assert_eq!(moment_text(now, now.date()), "今天 23:58");
    }
}
