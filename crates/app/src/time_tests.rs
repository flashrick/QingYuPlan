//! 文件夹、时间、提醒、循环的界面测试。时间是固定的,自己往前拨。

use chrono::{NaiveDate, NaiveDateTime};
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, point, px};
use plan::time::{Repeat, Unit, When};
use plan::view::View;
use plan::{INBOX, Model, Node, Task};

use crate::tests::Ui;
use crate::window::{Screen, Tab};

fn at(day: u32, h: u32, m: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, day).unwrap().and_hms_opt(h, m, 0).unwrap()
}

impl Ui {
    /// 把时钟拨到 `t`
    fn go(&self, cx: &mut TestAppContext, t: NaiveDateTime) {
        self.with(cx, |_, cx| {
            self.main.update(cx, |m, cx| {
                m.fixed_now = Some(t);
                m.tick(cx);
            })
        });
    }

    fn task(&self, cx: &mut TestAppContext, id: &str) -> Task {
        cx.read(|cx| self.main.read(cx).model.task(id).unwrap().clone())
    }

    fn put(&self, cx: &mut TestAppContext, f: impl FnOnce(&Model) -> Vec<sync::store::Edit>) {
        self.with(cx, |_, cx| {
            self.main.update(cx, |m, cx| {
                let e = f(&m.model);
                m.edit(e, cx);
            })
        });
    }

    fn drag(&self, cx: &mut TestAppContext, a: &str, b: &str) {
        self.with(cx, |w, cx| w.drag_to(a.to_string(), b.to_string(), cx));
    }

    /// 拖到 `b` 从上往下 `part` 的位置
    fn drag_part(&self, cx: &mut TestAppContext, a: &str, b: &str, part: f32) {
        self.with(cx, |w, cx| {
            let from = w.find(a.to_string()).bounds().center();
            let to = w.find(b.to_string()).bounds();
            w.drag(from, point(to.center().x, to.top() + to.size.height * part), cx);
        });
    }

    /// 侧栏的样子:`工作`、`上班[工作,会议]`
    fn tree(&self) -> Vec<String> {
        let m = self.model();
        m.tree()
            .into_iter()
            .map(|n| match n {
                Node::List(l) => l.name.clone(),
                Node::Folder(f, inside) => format!("{}[{}]", f.name, inside.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(",")),
            })
            .collect()
    }

    fn popup_click(&self, cx: &mut TestAppContext, id: String) {
        let popup = cx.read(|cx| self.main.read(cx).popup).expect("应有弹窗");
        cx.update_window(popup, |_, w, cx| {
            w.render_frame(cx);
            w.click(id, cx);
        })
        .unwrap();
        cx.run_until_parked();
    }

    fn popup_sees(&self, cx: &mut TestAppContext, id: String) -> bool {
        let Some(popup) = cx.read(|cx| self.main.read(cx).popup) else { return false };
        cx.update_window(popup, |_, w, cx| {
            w.render_frame(cx);
            w.try_find(id).is_some()
        })
        .unwrap()
    }
}

#[gpui_kit::test]
async fn folders_and_emoji(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "folders");
    for (name, emoji) in [("工作", "💼"), ("会议", "📅"), ("生活", "")] {
        ui.click(cx, "add-list");
        if !emoji.is_empty() {
            ui.click(cx, "form-avatar");
            ui.click(cx, format!("emoji-{emoji}"));
        }
        ui.input(cx, name);
        ui.click(cx, "form-yes");
        assert!(!ui.see(cx, "form-yes"));
    }
    assert_eq!(ui.tree(), ["工作", "会议", "生活"]);
    assert_eq!(ui.model().lists.iter().map(|l| l.emoji.as_str()).collect::<Vec<_>>(), ["💼", "📅", ""]);
    let id = |n: &str| format!("list-{}", ui.model().lists.iter().find(|l| l.name == n).unwrap().id);
    let (work, meet, life) = (id("工作"), id("会议"), id("生活"));

    // 上下拖
    ui.drag_part(cx, &life, &work, 0.2);
    assert_eq!(ui.tree(), ["生活", "工作", "会议"]);
    ui.drag_part(cx, &life, &meet, 0.8);
    assert_eq!(ui.tree(), ["工作", "会议", "生活"]);

    // 名字空着不能建;Esc 取消
    ui.click(cx, "add-folder");
    ui.press(cx, "enter");
    assert!(ui.see(cx, "form-no"));
    ui.press(cx, "escape");
    assert!(ui.model().folders.is_empty());
    ui.click(cx, "add-folder");
    ui.input(cx, "上班");
    ui.press(cx, "enter");
    let folder = format!("folder-{}", ui.model().folders[0].id);
    assert_eq!(ui.tree(), ["工作", "会议", "生活", "上班[]"]);
    ui.drag(cx, &meet, &folder);
    ui.drag_part(cx, &work, &meet, 0.2);
    assert_eq!(ui.tree(), ["生活", "上班[工作,会议]"]);
    // 整个文件夹拖到前面
    ui.drag_part(cx, &folder, &life, 0.2);
    assert_eq!(ui.tree(), ["上班[工作,会议]", "生活"]);
    // 收起、展开;收起时也能放进去,放进去就展开
    ui.click(cx, folder.clone());
    assert!(!ui.see(cx, work.clone()));
    ui.drag(cx, &life, &folder);
    assert_eq!(ui.tree(), ["上班[工作,会议,生活]"]);
    assert!(ui.see(cx, work.clone()));
    // 拖出来放到最后的空白处
    ui.drag(cx, &work, "lists-end");
    assert_eq!(ui.tree(), ["上班[会议,生活]", "工作"]);

    // 删文件夹:清单留着,能撤销
    let fid = ui.model().folders[0].id.clone();
    ui.put(cx, |_| Model::delete_folder(&fid));
    assert_eq!(ui.model().lists.len(), 3);
    assert!(ui.model().folders.is_empty());
    ui.put(cx, |_| plan::undelete(&Model::delete_folder(&fid)));
    assert_eq!(ui.tree(), ["上班[会议,生活]", "工作"]);

    // 编辑:换头像,不改名字
    ui.click(cx, work.clone());
    let id = work.trim_start_matches("list-").to_string();
    ui.with(cx, |w, cx| ui.main.update(cx, |m, cx| m.open_form(plan::Kind::List, Some(id), "", w, cx)));
    ui.click(cx, "form-avatar");
    ui.click(cx, "emoji-🏢");
    ui.click(cx, "form-yes");
    let l = ui.model().list(work.trim_start_matches("list-")).unwrap().clone();
    assert_eq!((l.name.as_str(), l.emoji.as_str(), l.folder.as_str()), ("工作", "🏢", ""));
}

#[gpui_kit::test]
async fn drag_task_to_list(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "to-list");
    ui.put(cx, |m| m.add_folder("f", "上班", 1));
    ui.put(cx, |m| m.add_list("a", "工作", "💼", "f", 1));
    ui.view(cx, View::List(INBOX.into()));
    let id = ui.add(cx, "写方案");
    ui.drag(cx, &format!("task-{id}"), "list-a");
    assert_eq!(ui.model().task(&id).unwrap().list, "a");
    assert!(ui.titles(cx).is_empty());
    ui.click(cx, "undo");
    assert_eq!(ui.model().task(&id).unwrap().list, INBOX);
}

#[gpui_kit::test]
async fn schedule_in_detail(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "schedule");
    ui.go(cx, at(26, 14, 20));
    ui.view(cx, View::List(INBOX.into()));
    let id = ui.add(cx, "交房租");
    ui.click(cx, format!("task-{id}"));
    let t = ui.task(cx, &id);
    assert_eq!((t.due, t.time, t.repeat, t.remind.len()), (None, None, None, 0), "默认什么都不设");

    // 没有日期时直接选时间:日期补成今天
    // 现在 14:20:列表一打开就停在接下来的时间
    ui.click(cx, "when-btn");
    let top = |cx: &mut TestAppContext| cx.read(|cx| f32::from(-ui.main.read(cx).detail.as_ref().unwrap().time_scroll.offset().y) / 28.);
    assert_eq!(top(cx), 29., "14:30 前面有 29 行,上面露出 14:00");
    ui.when(cx, "time-18:30");
    let t = ui.task(cx, &id);
    assert_eq!((t.due, t.time), (Some(at(26, 0, 0).date()), Some(at(26, 18, 30).time())));
    // 选时间不收起,可以接着改日期
    assert!(ui.see(cx, "when-done"));
    let calendar = cx.read(|cx| ui.main.read(cx).detail.as_ref().unwrap().calendar.clone());
    ui.with(cx, |_, cx| calendar.update(cx, |s, cx| s.activate_date(at(29, 0, 0).date(), cx)));
    assert_eq!(ui.task(cx, &id).due, Some(at(29, 0, 0).date()));
    assert!(ui.see(cx, "when-done"));
    ui.click(cx, "when-done");
    assert!(!ui.see(cx, "when-done"));
    // 常用的日子:点一下就好,时间不变
    ui.when(cx, "due-today");
    assert!(!ui.see(cx, "when-done"));
    assert_eq!(ui.task(cx, &id).time.unwrap().to_string(), "18:30:00");

    // 提醒:勾好几个,再去掉一个
    ui.click(cx, "remind-btn");
    for m in [15, 5, 1440] {
        ui.click(cx, format!("remind-{m}"));
    }
    ui.click(cx, "remind-15");
    assert_eq!(ui.task(cx, &id).remind, [5, 1440]);
    ui.press(cx, "escape");

    // 循环:每 3 个月。不是"每月"这类常用的,下面有一行可以改间隔
    ui.put(cx, |m| {
        let mut w = When::of(m.task(&id).unwrap());
        w.repeat = Some(Repeat::new(3, Unit::Month));
        m.set_when(&id, w, at(26, 14, 20))
    });
    let nine = at(1, 9, 0).time();
    assert_eq!(ui.task(cx, &id).next_at(nine).unwrap().to_string(), "2027-03-26 18:30:00");
    // 改间隔:乱写的不算
    let every = cx.read(|cx| ui.main.read(cx).detail.as_ref().unwrap().every.clone());
    ui.with(cx, |w, cx| every.update(cx, |s, cx| s.focus(w, cx)));
    ui.press(cx, "ctrl-a");
    ui.input(cx, "2");
    assert_eq!(ui.task(cx, &id).repeat.unwrap().text(), "每 2 个月");
    ui.press(cx, "ctrl-a");
    ui.input(cx, "0");
    ui.press(cx, "enter");
    assert_eq!(ui.task(cx, &id).repeat.unwrap().every, 2);
    cx.read(|cx| assert_eq!(every.read(cx).value(), "2"));

    // 跳过这次,撤销
    ui.with(cx, |_, cx| ui.main.update(cx, |m, cx| m.skip(&id, None, cx)));
    assert_eq!(ui.task(cx, &id).due.unwrap().to_string(), "2027-02-26");
    ui.click(cx, "undo");
    assert_eq!(ui.task(cx, &id).due.unwrap().to_string(), "2026-12-26");
    // 不设日期:时间、提醒、循环一起去掉
    let old = ui.task(cx, &id);
    ui.when(cx, "due-none");
    let t = ui.task(cx, &id);
    assert_eq!((t.due, t.time, t.repeat, t.remind.len()), (None, None, None, 0));
    // 撤销:一样不少地回来
    ui.click(cx, "undo");
    assert_eq!(When::of(&ui.task(cx, &id)), When::of(&old));
    // 完成重复的任务:撤销后还是原来那次
    ui.click(cx, "detail-check");
    assert!(ui.task(cx, &id).is_done());
    ui.click(cx, "undo");
    let t = ui.task(cx, &id);
    assert_eq!((t.is_done(), t.due), (false, old.due));
    // 每隔几小时的必须有时间:"全天"点了没用
    ui.put(cx, |m| {
        let mut w = When::of(m.task(&id).unwrap());
        w.repeat = Some(Repeat::new(2, Unit::Hour));
        m.set_when(&id, w, at(26, 14, 20))
    });
    ui.when(cx, "time-18:00");
    ui.with(cx, |_, cx| ui.main.read(cx).detail.as_ref().unwrap().time_scroll.set_offset(Default::default()));
    ui.click(cx, "time-none");
    assert_eq!(ui.task(cx, &id).time.unwrap().to_string(), "18:00:00");
}

#[gpui_kit::test]
async fn ordered_steps_reset_daily(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "ordered");
    ui.go(cx, at(26, 8, 0));
    let id = ui.add(cx, "晨练");
    for (i, s) in ["热身", "跑步", "拉伸"].into_iter().enumerate() {
        ui.put(cx, |m| m.add_step(&format!("s{i}"), &id, s, i as i64));
    }
    ui.put(cx, |m| {
        let w = When { due: Some(at(26, 0, 0).date()), repeat: Some(Repeat::new(1, Unit::Day)), ..When::none() };
        m.set_when(&id, w, at(26, 8, 0))
    });
    ui.click(cx, format!("task-{id}"));
    ui.click(cx, "ordered");
    assert!(ui.see(cx, "step-check-s0") && ui.see(cx, "step-lock-s1") && !ui.see(cx, "step-check-s1"));
    ui.click(cx, "step-lock-s1");
    assert_eq!(ui.task(cx, &id).progress(), (0, 3), "前面的没做完,点了没用");
    ui.click(cx, "step-check-s0");
    ui.click(cx, "step-check-s1");
    assert_eq!(ui.task(cx, &id).progress(), (2, 3));
    // 换顺序
    ui.drag(cx, "step-row-s2", "step-row-s0");
    assert_eq!(ui.task(cx, &id).steps[0].id, "s2");
    ui.click(cx, "detail-check");
    assert!(ui.task(cx, &id).is_done());
    // 第二天又是没做的
    ui.go(cx, at(27, 0, 1));
    let t = ui.task(cx, &id);
    assert_eq!((t.is_done(), t.progress(), t.due), (false, (0, 3), Some(at(27, 0, 0).date())));
}

#[gpui_kit::test]
async fn popup(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "popup");
    ui.go(cx, at(26, 8, 0));
    ui.put(cx, |m| m.add_folder("f", "家里", 1));
    ui.put(cx, |m| m.add_list("l", "健康", "💊", "f", 1));
    for i in 0..40 {
        ui.put(cx, |m| m.add_task(&format!("x{i}"), &plan::Draft { title: format!("别的 {i}"), list: "l".into(), ..Default::default() }, 100 + i));
    }
    ui.put(cx, |m| m.add_task("a", &plan::Draft { title: "吃药".into(), list: "l".into(), ..Default::default() }, 1));
    ui.put(cx, |m| {
        let w = When { due: Some(at(26, 0, 0).date()), time: Some(at(26, 9, 0).time()), repeat: Some(Repeat::new(1, Unit::Day)), remind: vec![0, 15] };
        m.set_when("a", w, at(26, 8, 0))
    });
    ui.with(cx, |_, cx| ui.main.update(cx, |m, cx| m.start_reminders(cx)));
    let open = |cx: &mut TestAppContext| cx.read(|cx| ui.main.read(cx).popup.is_some());
    assert!(!open(cx));
    ui.go(cx, at(26, 8, 45));
    assert!(ui.popup_sees(cx, "alert-done-a".into()));
    // 知道了:关掉,准时的那个照常提醒
    ui.popup_click(cx, "alert-close-a".into());
    assert!(!open(cx));
    ui.go(cx, at(26, 9, 0));
    // 推迟 10 分钟
    ui.popup_click(cx, "alert-later-a".into());
    ui.popup_click(cx, "later-10-a".into());
    assert!(!open(cx));
    ui.go(cx, at(26, 9, 9));
    assert!(!open(cx));
    ui.go(cx, at(26, 9, 10));
    assert!(open(cx));
    // 今天不做:明天再提醒
    ui.popup_click(cx, "alert-skip-a".into());
    assert!(!open(cx));
    assert_eq!(ui.task(cx, "a").due, Some(at(27, 0, 0).date()));
    ui.go(cx, at(26, 23, 0));
    assert!(!open(cx));
    ui.go(cx, at(27, 8, 45));
    // 完成:今天不再提醒,明天又来
    ui.popup_click(cx, "alert-done-a".into());
    assert!(ui.task(cx, "a").is_done() && !open(cx));
    ui.go(cx, at(27, 9, 0));
    assert!(!open(cx));
    ui.go(cx, at(28, 8, 45));
    assert!(open(cx) && !ui.task(cx, "a").is_done());

    // 点提醒:哪怕在设置页、文件夹收着、任务在很下面,也直接看到它
    ui.with(cx, |w, cx| {
        ui.main.update(cx, |m, cx| {
            m.change_settings(cx, |s| s.closed_folders = vec!["f".into()]);
            m.open_settings(Tab::Look, w, cx);
        })
    });
    ui.popup_click(cx, "alert-open-a".into());
    cx.read(|cx| {
        let m = ui.main.read(cx);
        assert_eq!((m.screen, &m.view), (Screen::Tasks, &View::List("l".into())));
        assert_eq!(m.detail.as_ref().unwrap().id, "a");
    });
    assert!(!open(cx) && ui.see(cx, "list-l"));
    ui.with(cx, |_, _| ());
    let (row, area) = ui.with(cx, |w, cx| (w.find("task-a").bounds(), ui.main.read(cx).scroll.bounds()));
    assert!(row.top() >= area.top() && row.bottom() <= area.bottom() + px(0.5), "{row:?} 不在 {area:?} 里");
}

/// 几个任务一起提醒;在主窗口里完成的,弹窗里也消失
#[gpui_kit::test]
async fn popup_follows_main(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "follow");
    ui.go(cx, at(26, 8, 0));
    for id in ["a", "b"] {
        ui.put(cx, |m| m.add_task(id, &plan::Draft { title: id.into(), list: INBOX.into(), ..Default::default() }, 1));
        ui.put(cx, |m| m.set_when(id, When { due: Some(at(26, 0, 0).date()), remind: vec![0], ..When::none() }, at(26, 8, 0)));
    }
    ui.with(cx, |_, cx| ui.main.update(cx, |m, cx| m.start_reminders(cx)));
    ui.go(cx, at(26, 9, 0));
    assert!(ui.popup_sees(cx, "alert-done-a".into()) && ui.popup_sees(cx, "alert-done-b".into()));
    assert!(!ui.popup_sees(cx, "alert-skip-a".into()), "不重复的没有跳过");
    ui.view(cx, View::Today);
    ui.click(cx, "check-a");
    assert!(!ui.popup_sees(cx, "alert-done-a".into()) && ui.popup_sees(cx, "alert-done-b".into()));
    ui.popup_click(cx, "alert-done-b".into());
    cx.read(|cx| assert!(ui.main.read(cx).popup.is_none()));
    assert_eq!(ui.model().tasks.iter().filter(|t| t.is_done()).count(), 2);
}

#[gpui_kit::test]
async fn reminder_settings(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "remind-settings");
    ui.with(cx, |w, cx| ui.main.update(cx, |m, cx| m.open_settings(Tab::Remind, w, cx)));
    ui.click(cx, "set-chime");
    // 直接输入 8 点
    let field = cx.read(|cx| ui.main.read(cx).remind_at.clone());
    ui.with(cx, |w, cx| field.update(cx, |s, cx| s.focus(w, cx)));
    ui.press(cx, "0");
    ui.press(cx, "8");
    ui.with(cx, |w, cx| ui.main.update(cx, |m, cx| m.open_settings(Tab::General, w, cx)));
    ui.click(cx, "set-keep");
    // 测试模式下不改注册表
    ui.click(cx, "set-autostart");
    cx.read(|cx| {
        let m = ui.main.read(cx);
        let s = &m.settings.now;
        assert_eq!((s.remind_at.as_str(), s.chime, s.keep_running, m.autostart), ("08:00", false, false, true));
    });
}
