//! 界面的交互测试:在没有真实窗口的环境里点击、输入、拖动,核对数据库里的结果。
//! 像素效果由 `tools/sandbox` 在 Windows 沙盒里截图核对。

use std::sync::Arc;
use std::time::Duration;

use chrono::Days;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, Entity, Focusable as _, Point, TestAppContext, Window, WindowBounds, WindowOptions, px, size};
use plan::view::View;
use plan::{INBOX, Model};
use sync::status::{AuthView, DeviceView, Last, State, Status};

use crate::db::Db;
use crate::settings::SettingsFile;
use crate::window::{MainWindow, Screen, Sound, Tab};

pub(crate) struct Ui {
    pub window: AnyWindowHandle,
    pub main: Entity<MainWindow>,
    pub db: Arc<Db>,
    dir: std::path::PathBuf,
}

impl Drop for Ui {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Ui {
    pub fn open(cx: &mut TestAppContext, name: &str) -> Ui {
        let dir = std::env::temp_dir().join(format!("qyplan-ui-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(Db::memory());
        let settings = SettingsFile::load(&dir.join("settings.toml"));
        cx.update(|cx| {
            gpui_kit::init(cx);
            crate::theme_ui::apply(&theme::Theme::default(), cx);
            crate::window::bind_keys(cx);
        });
        let (window, main) = cx.update(|cx| {
            let bounds = Bounds { origin: Point::default(), size: size(px(1040.), px(700.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
            let db = db.clone();
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| MainWindow::new(db, settings, true, window, cx))).unwrap()
        });
        Ui { window, main, db, dir }
    }

    pub fn with<R>(&self, cx: &mut TestAppContext, f: impl FnOnce(&mut Window, &mut gpui_kit::App) -> R) -> R {
        let r = cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                f(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        r
    }

    pub fn click(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) {
        self.with(cx, |w, cx| w.click(id, cx));
    }

    pub fn press(&self, cx: &mut TestAppContext, key: &str) {
        self.with(cx, |w, cx| w.press(key, cx));
    }

    pub fn input(&self, cx: &mut TestAppContext, text: &str) {
        self.with(cx, |w, cx| w.input(text, cx));
    }

    pub fn see(&self, cx: &mut TestAppContext, id: impl Into<gpui_kit::ElementId>) -> bool {
        self.with(cx, |w, _| w.try_find(id).is_some())
    }

    /// 在当前视图里添加任务,返回编号
    pub fn add(&self, cx: &mut TestAppContext, title: &str) -> String {
        self.press(cx, "ctrl-n");
        self.input(cx, title);
        self.press(cx, "enter");
        self.model().tasks.iter().find(|t| t.title == title).unwrap_or_else(|| panic!("没有添加 {title}")).id.clone()
    }

    /// 等刚勾掉的任务离开原位
    pub fn settle(&self, cx: &mut TestAppContext) {
        cx.executor().advance_clock(Duration::from_millis(750));
        cx.run_until_parked();
    }

    /// 打开日期弹层,点里面的一项
    pub fn when(&self, cx: &mut TestAppContext, item: &str) {
        if !cx.read(|cx| self.main.read(cx).detail.as_ref().unwrap().when_open) {
            self.click(cx, "when-btn");
        }
        // 时间列表里的先滚到看得见
        if let Some(at) = item.strip_prefix("time-").and_then(|t| chrono::NaiveTime::parse_from_str(t, "%H:%M").ok()) {
            use chrono::Timelike as _;
            let row = (at.hour() * 2 + at.minute() / 30) as f32;
            self.with(cx, |_, cx| self.main.read(cx).detail.as_ref().unwrap().time_scroll.set_offset(gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(-28. * row.min(41.)))));
        }
        self.click(cx, item.to_string());
    }

    pub fn view(&self, cx: &mut TestAppContext, v: View) {
        self.with(cx, |window, cx| self.main.update(cx, |m, cx| m.show_view(v, window, cx)));
    }

    pub fn model(&self) -> Model {
        self.db.model().unwrap()
    }

    pub fn titles(&self, cx: &mut TestAppContext) -> Vec<String> {
        cx.read(|cx| {
            let m = self.main.read(cx);
            m.page(cx).groups.iter().flat_map(|g| &g.tasks).map(|id| m.model.task(id).unwrap().title.clone()).collect()
        })
    }
}

#[gpui_kit::test]
async fn add_complete_delete_undo(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "add");
    let a = ui.add(cx, "买牛奶");
    // 添加后焦点还在输入框里,可以接着输入
    ui.input(cx, "  写   周报 ");
    ui.press(cx, "enter");
    let today = chrono::Local::now().date_naive();
    let m = ui.model();
    assert_eq!(m.tasks.len(), 2);
    assert!(m.tasks.iter().all(|t| t.due == Some(today) && t.list == INBOX), "在\"今天\"里新建的今天到期");
    assert_eq!(ui.titles(cx), ["写 周报", "买牛奶"]);
    // 空的不添加
    ui.press(cx, "enter");
    assert_eq!(ui.model().tasks.len(), 2);

    ui.click(cx, format!("check-{a}"));
    assert!(ui.model().task(&a).unwrap().is_done());
    let shown = |cx: &mut TestAppContext| cx.read(|cx| ui.main.read(cx).shown_page(cx).groups[0].tasks.len());
    assert_eq!((ui.titles(cx).len(), shown(cx)), (1, 2), "数据已经变了,画面上先留在原位");
    ui.settle(cx);
    assert_eq!(shown(cx), 1);
    cx.read(|cx| assert_eq!(ui.main.read(cx).heard, [Sound::Task]));
    assert_eq!(ui.titles(cx), ["写 周报"]);
    assert!(ui.see(cx, format!("check-{a}")), "完成的在下面");
    assert!(!ui.see(cx, "detail"), "点勾选框不打开详情");
    ui.click(cx, "toggle-done");
    assert!(!ui.see(cx, format!("check-{a}")));
    ui.click(cx, "toggle-done");
    ui.click(cx, format!("star-{a}"));
    assert!(ui.model().task(&a).unwrap().star);

    ui.click(cx, format!("task-{a}"));
    ui.click(cx, "detail-delete");
    assert!(ui.model().task(&a).is_none());
    assert!(!ui.see(cx, "detail-check"));
    ui.click(cx, "undo");
    assert!(ui.model().task(&a).is_some_and(|t| t.star && t.is_done()));
    assert!(!ui.see(cx, "undo"));
}

#[gpui_kit::test]
async fn lists(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "lists");
    ui.click(cx, "add-list");
    ui.input(cx, "工作");
    ui.press(cx, "enter");
    let m = ui.model();
    assert_eq!(m.lists.len(), 1);
    let id = m.lists[0].id.clone();
    cx.read(|cx| assert_eq!(ui.main.read(cx).view, View::List(id.clone())));
    // 建完清单可以直接输入任务
    ui.input(cx, "写方案");
    ui.press(cx, "enter");
    let t = ui.model().tasks[0].clone();
    assert_eq!((t.list.as_str(), t.due), (id.as_str(), None));

    ui.with(cx, |w, cx| ui.main.update(cx, |m, cx| m.open_form(plan::Kind::List, Some(id.clone()), "", w, cx)));
    ui.press(cx, "ctrl-a");
    ui.input(cx, "项目");
    ui.press(cx, "enter");
    assert_eq!(ui.model().lists[0].name, "项目");
    // Esc 取消新建
    ui.click(cx, "add-list");
    ui.input(cx, "不要的");
    ui.press(cx, "escape");
    assert_eq!(ui.model().lists.len(), 1);

    // 有任务的清单要确认;撤销后全部回来
    let ask = |cx: &mut TestAppContext| {
        ui.with(cx, |w, cx| ui.main.update(cx, |m, cx| m.ask_delete_list(&id, w, cx)));
        assert!(ui.see(cx, "ask-back"));
    };
    ask(cx);
    assert_eq!(ui.model().lists.len(), 1);
    ui.click(cx, "ask-no");
    assert!(!ui.see(cx, "ask-back"));
    ask(cx);
    ui.press(cx, "escape");
    assert!(!ui.see(cx, "ask-back"));
    assert_eq!(ui.model().lists.len(), 1);
    ask(cx);
    ui.click(cx, "ask-yes");
    assert_eq!((ui.model().lists.len(), ui.model().tasks.len()), (0, 0));
    ui.click(cx, "undo");
    assert_eq!(ui.model().task(&t.id).unwrap().list, id);
    // 回车就是确认
    ask(cx);
    ui.press(cx, "enter");
    assert_eq!(ui.model().lists.len(), 0);
}

#[gpui_kit::test]
async fn detail_edits(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "detail");
    let id = ui.add(cx, "旅行");
    ui.click(cx, format!("task-{id}"));
    let (title, note, step) = cx.read(|cx| {
        let d = ui.main.read(cx).detail.as_ref().unwrap();
        (d.title.clone(), d.note.clone(), d.step.clone())
    });

    // 步骤
    ui.with(cx, |window, cx| step.update(cx, |s, cx| s.focus(window, cx)));
    for s in ["订票", "订酒店"] {
        ui.input(cx, s);
        ui.press(cx, "enter");
    }
    let steps = ui.model().task(&id).unwrap().steps.clone();
    assert_eq!(steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["订票", "订酒店"]);
    ui.click(cx, format!("step-check-{}", steps[0].id));
    assert_eq!(ui.model().task(&id).unwrap().progress(), (1, 2));
    ui.click(cx, format!("step-{}", steps[1].id));
    ui.press(cx, "ctrl-a");
    ui.input(cx, "订民宿");
    ui.press(cx, "enter");
    assert_eq!(ui.model().task(&id).unwrap().steps[1].title, "订民宿");
    ui.click(cx, format!("step-del-{}", steps[0].id));
    assert_eq!(ui.model().task(&id).unwrap().steps.len(), 1);

    // 日期
    let today = chrono::Local::now().date_naive();
    ui.when(cx, "due-tomorrow");
    assert_eq!(ui.model().task(&id).unwrap().due, Some(today + Days::new(1)));
    assert!(!ui.see(cx, "due-tomorrow"), "点了常用的日子就收起");
    ui.when(cx, "due-none");
    assert_eq!(ui.model().task(&id).unwrap().due, None);

    // 备注:停下来一会儿自动保存
    ui.with(cx, |window, cx| note.update(cx, |s, cx| s.focus(window, cx)));
    ui.input(cx, "带护照");
    assert_eq!(ui.model().task(&id).unwrap().note, "");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(ui.model().task(&id).unwrap().note, "带护照");

    // 正在改标题时别的电脑改了标题和备注:没在改的更新,正在改的不被盖掉
    ui.with(cx, |window, cx| title.update(cx, |s, cx| s.focus(window, cx)));
    ui.press(cx, "ctrl-end");
    ui.input(cx, "计划");
    ui.db.edit(&[Model::set_title(&id, "别处改的"), Model::set_note(&id, "别处的备注")].concat()).unwrap();
    ui.with(cx, |_, cx| ui.main.update(cx, |m, cx| m.reload(cx)));
    cx.read(|cx| {
        assert_eq!(title.read(cx).value(), "旅行计划");
        assert_eq!(note.read(cx).value(), "别处的备注");
    });
    ui.press(cx, "escape");
    assert_eq!(ui.model().task(&id).unwrap().title, "旅行计划");
    assert_eq!(ui.model().task(&id).unwrap().note, "别处的备注");
    assert!(!ui.see(cx, "detail-check"));

    // 标题删空:恢复
    ui.view(cx, View::All);
    ui.click(cx, format!("task-{id}"));
    let title = cx.read(|cx| ui.main.read(cx).detail.as_ref().unwrap().title.clone());
    ui.with(cx, |window, cx| title.update(cx, |s, cx| s.focus(window, cx)));
    ui.press(cx, "ctrl-a");
    ui.press(cx, "backspace");
    ui.press(cx, "enter");
    cx.read(|cx| assert_eq!(title.read(cx).value(), "旅行计划"));
    // 任务在别处被删:详情关掉
    ui.db.edit(&Model::delete_task(&id)).unwrap();
    ui.with(cx, |_, cx| ui.main.update(cx, |m, cx| m.reload(cx)));
    cx.read(|cx| assert!(ui.main.read(cx).detail.is_none()));
}

#[gpui_kit::test]
async fn drag_and_drop(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "drag");
    ui.click(cx, "add-list");
    ui.input(cx, "工作");
    ui.press(cx, "enter");
    let list = ui.model().lists[0].id.clone();
    let ids: Vec<String> = ["丙", "乙", "甲"].iter().map(|t| ui.add(cx, t)).collect();
    assert_eq!(ui.titles(cx), ["甲", "乙", "丙"]);
    ui.with(cx, |w, cx| w.drag_to(format!("task-{}", ids[2]), format!("task-{}", ids[0]), cx));
    assert_eq!(ui.titles(cx), ["乙", "丙", "甲"]);
    assert!(!ui.see(cx, "detail-check"), "拖动不算点击");
    // 拖到侧栏:今天、收集箱
    ui.with(cx, |w, cx| w.drag_to(format!("task-{}", ids[0]), "view-today", cx));
    assert_eq!(ui.model().task(&ids[0]).unwrap().due, Some(chrono::Local::now().date_naive()));
    ui.with(cx, |w, cx| w.drag_to(format!("task-{}", ids[1]), "list-inbox", cx));
    assert_eq!(ui.model().task(&ids[1]).unwrap().list, INBOX);
    assert_eq!(ui.model().task(&ids[2]).unwrap().list, list);
}

#[gpui_kit::test]
async fn search_and_keys(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "search");
    let id = ui.add(cx, "Buy milk");
    ui.add(cx, "写周报");
    ui.press(cx, "ctrl-f");
    ui.input(cx, "MILK");
    assert_eq!(ui.titles(cx), ["Buy milk"]);
    ui.click(cx, format!("task-{id}"));
    assert!(ui.see(cx, "detail-check"));
    ui.press(cx, "escape");
    assert!(!ui.see(cx, "detail-check"));
    assert_eq!(ui.titles(cx).len(), 1, "先关详情，再清搜索");
    ui.press(cx, "escape");
    assert_eq!(ui.titles(cx).len(), 2);
    ui.press(cx, "ctrl-,");
    cx.read(|cx| assert_eq!(ui.main.read(cx).screen, Screen::Settings(Tab::General)));
    ui.press(cx, "escape");
    cx.read(|cx| assert_eq!(ui.main.read(cx).screen, Screen::Tasks));
    // "已完成"里不能新建:Ctrl+N 换到收集箱
    ui.view(cx, View::Done);
    ui.press(cx, "ctrl-n");
    let (view, add) = cx.read(|cx| (ui.main.read(cx).view.clone(), ui.main.read(cx).add.clone()));
    assert_eq!(view, View::List(INBOX.into()));
    assert!(ui.with(cx, |w, cx| add.focus_handle(cx).is_focused(w)));
}

/// 记不清名字:错字、拼音、备注里的字、意思
#[gpui_kit::test]
async fn search_by_meaning(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "meaning");
    for t in ["给牙医打电话预约复查", "买牛奶和面包", "Cancel Netflix subscription", "写周报", "换厨房的灯泡"] {
        ui.add(cx, t);
    }
    let id = ui.model().tasks.iter().find(|t| t.title == "写周报").unwrap().id.clone();
    ui.with(cx, |_, cx| ui.main.update(cx, |m, cx| m.edit(Model::set_note(&id, "发给老王"), cx)));
    let search = |cx: &mut TestAppContext, q: &str| {
        ui.press(cx, "ctrl-f");
        ui.press(cx, "ctrl-a");
        ui.input(cx, q);
    };
    let groups = |cx: &mut TestAppContext| cx.read(|cx| ui.main.read(cx).page(cx).groups.iter().map(|g| (g.title.clone(), g.tasks.len())).collect::<Vec<_>>());
    // 后台线程没启动:只按字面
    for (q, want) in [("牙医复查", "给牙医打电话预约复查"), ("预约副查", "给牙医打电话预约复查"), ("niunai", "买牛奶和面包"), ("取消会员", "Cancel Netflix subscription"), ("老王", "写周报")] {
        search(cx, q);
        assert_eq!(ui.titles(cx).first().map(String::as_str), Some(want), "{q}");
        let id = ui.model().tasks.iter().find(|t| t.title == want).unwrap().id.clone();
        assert!(ui.see(cx, format!("task-{id}")), "{q} 的结果画得出来");
    }
    search(cx, "做饭的材料");
    assert!(ui.titles(cx).is_empty());

    let cache = ui.dir.join("search.cache");
    // 测试环境不许别的线程唤醒界面,所以在这里自己取消息
    let events = ui.with(cx, |_, cx| ui.main.update(cx, |m, _| m.start_engine(cache.clone())));
    let wait = |cx: &mut TestAppContext, what: &str, ok: &dyn Fn(&mut TestAppContext) -> bool| {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while !ok(cx) {
            assert!(std::time::Instant::now() < end, "等不到 {what}");
            std::thread::sleep(Duration::from_millis(10));
            while let Ok(e) = events.try_recv() {
                ui.with(cx, |_, cx| ui.main.update(cx, |m, cx| m.on_search_event(e, cx)));
            }
        }
    };
    wait(cx, "缓存写好", &|_| std::fs::metadata(&cache).is_ok_and(|m| m.len() == 16 + 6 * 528));
    search(cx, "早餐吃的");
    wait(cx, "意思相近的", &|cx| ui.titles(cx).first().is_some_and(|t| t == "买牛奶和面包"));
    assert_eq!(groups(cx)[0].0, "没有完全对得上的，看看是不是这些");
    search(cx, "房间太暗");
    wait(cx, "换了搜索词", &|cx| ui.titles(cx).first().is_some_and(|t| t == "换厨房的灯泡"));
    // 新加的任务也能按意思找到
    ui.press(cx, "escape");
    ui.press(cx, "escape");
    ui.add(cx, "续签护照");
    search(cx, "出国证件");
    wait(cx, "新任务", &|cx| ui.titles(cx).first().is_some_and(|t| t == "续签护照"));
}

/// 只用键盘:选中、完成、撤销、选日期、删除
#[gpui_kit::test]
async fn keyboard(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "keyboard");
    for t in ["丙", "乙", "甲"] {
        ui.add(cx, t);
    }
    // 输入框里按空格是打字,不会勾掉任务
    ui.press(cx, "space");
    assert!(ui.model().tasks.iter().all(|t| !t.is_done()));
    ui.press(cx, "backspace");
    ui.press(cx, "escape");
    let at = |cx: &mut TestAppContext| cx.read(|cx| {
        let m = ui.main.read(cx);
        m.cursor.as_ref().map(|id| m.model.task(id).unwrap().title.clone())
    });
    ui.press(cx, "down");
    assert_eq!(at(cx).as_deref(), Some("甲"));
    ui.press(cx, "down");
    ui.press(cx, "down");
    ui.press(cx, "down");
    assert_eq!(at(cx).as_deref(), Some("丙"), "到底了就停住");
    ui.press(cx, "up");
    ui.press(cx, "space");
    assert_eq!(ui.titles(cx), ["甲", "丙"]);
    assert_eq!(at(cx).as_deref(), Some("丙"), "接着是下一个");
    ui.press(cx, "ctrl-z");
    assert_eq!(ui.titles(cx), ["甲", "乙", "丙"]);
    // 选日期:方向键移动,回车选中并收起
    ui.press(cx, "ctrl-d");
    assert!(ui.see(cx, "when-done"));
    ui.press(cx, "right");
    ui.press(cx, "down");
    let today = chrono::Local::now().date_naive();
    let due = || ui.model().tasks.iter().find(|t| t.title == "丙").unwrap().due;
    assert_eq!(due(), Some(today), "还没按回车");
    ui.press(cx, "enter");
    assert_eq!(due(), Some(today + Days::new(8)));
    assert!(!ui.see(cx, "when-done") && ui.see(cx, "detail"), "改到别的日子,详情还开着");
    // 提醒的弹层:点开以后 Esc 只关弹层,不关详情
    ui.click(cx, "remind-btn");
    assert!(ui.see(cx, "remind-0"));
    ui.press(cx, "escape");
    assert!(!ui.see(cx, "remind-0") && ui.see(cx, "detail"));
    ui.press(cx, "escape");
    assert!(!ui.see(cx, "detail"));
    ui.press(cx, "down");
    ui.press(cx, "enter");
    assert!(ui.see(cx, "detail"));
    ui.press(cx, "escape");
    ui.press(cx, "delete");
    assert_eq!(ui.titles(cx), ["乙"]);
}

/// 出错的提示在哪一页都看得到;音效关了就不响
#[gpui_kit::test]
async fn errors_and_sound(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "errors");
    let id = ui.add(cx, "任务");
    ui.press(cx, "ctrl-,");
    ui.click(cx, "set-cheer");
    ui.with(cx, |_, cx| ui.main.update(cx, |m, _| m.error = Some("没能改注册表".into())));
    assert!(ui.see(cx, "error-bar"));
    ui.click(cx, "close-error");
    assert!(!ui.see(cx, "error-bar"));
    ui.press(cx, "escape");
    ui.click(cx, format!("check-{id}"));
    assert!(ui.model().task(&id).unwrap().is_done());
    cx.read(|cx| assert!(ui.main.read(cx).heard.is_empty()));
    // 再打开:马上试听一次
    ui.press(cx, "ctrl-,");
    ui.click(cx, "set-cheer-switch");
    cx.read(|cx| assert_eq!(ui.main.read(cx).heard, [Sound::Task]));
}

/// 20 款主题下每个页面、每种同步状态都画得出来
#[gpui_kit::test]
async fn every_theme_and_page(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "themes");
    let id = ui.add(cx, "任务");
    ui.db.edit(&Model::set_note(&id, "备注")).unwrap();
    ui.click(cx, "open-settings");
    ui.click(cx, "tab-look");
    for n in 1..=theme::PRESET_COUNT {
        ui.with(cx, |w, cx| {
            cx.update_entity(&ui.main, |m, cx| m.set_theme(n, cx));
            w.render_frame(cx);
        });
        for v in [View::Today, View::Planned, View::Done, View::List(INBOX.into())] {
            ui.with(cx, |w, cx| {
                ui.main.update(cx, |m, cx| {
                    m.screen = Screen::Tasks;
                    m.show_view(v.clone(), w, cx);
                    m.open_task(&id, w, cx);
                });
                w.render_frame(cx);
            });
            assert!(ui.see(cx, "detail-check"));
        }
    }
    let saved = SettingsFile::load(&ui.dir.join("settings.toml"));
    assert_eq!(saved.now.theme, theme::PRESET_COUNT, "主题记进设置文件");

    let account = sync::dropbox::AccountInfo { id: "dbid:x".into(), name: "张三".into(), email: "zhang@example.com".into() };
    let devices = vec![
        DeviceView { id: "a".into(), name: "PC-A".into(), this: true, ..Default::default() },
        DeviceView { id: "b".into(), name: "PC-B".into(), ..Default::default() },
    ];
    let states = [
        (State::NotConfigured, "sync-key"),
        (State::Disconnected, "sync-connect"),
        (State::Authorizing, "sync-code-ok"),
        (State::AccountChoice, "confirm-yes"),
        (State::Idle, "sync-disconnect"),
        (State::Syncing, "sync-now"),
        (State::Offline { retry_at_ms: 1 }, "sync-now"),
        (State::Waiting { retry_at_ms: 1, reason: "等".into() }, "sync-now"),
        (State::Stopped { reason: "停".into() }, "sync-now"),
        (State::NeedsReauth { reason: "失效".into() }, "sync-reconnect"),
    ];
    ui.with(cx, |w, cx| ui.main.update(cx, |m, cx| m.open_settings(Tab::Sync, w, cx)));
    for (state, button) in states {
        let s = Status {
            auth: (state == State::Authorizing).then(|| AuthView { url: "https://example.com".into(), ..Default::default() }),
            state: state.clone(),
            account: Some(account.clone()),
            devices: devices.clone(),
            last: Some(Last { ok: true, message: "成功".into(), ..Default::default() }),
            ..Default::default()
        };
        ui.with(cx, |w, cx| ui.main.update(cx, |m, cx| m.on_sync_status(s, w, cx)));
        assert!(ui.see(cx, button), "{state:?} 下应有 {button}");
    }
    // 断开要确认
    ui.with(cx, |w, cx| ui.main.update(cx, |m, cx| m.on_sync_status(Status { state: State::Idle, account: Some(account), devices, ..Default::default() }, w, cx)));
    ui.click(cx, "sync-disconnect");
    assert!(ui.see(cx, "confirm-yes"));
    ui.click(cx, "confirm-no");
    assert!(!ui.see(cx, "confirm-yes"));
}

#[gpui_kit::test]
async fn app_key_form(cx: &mut TestAppContext) {
    let ui = Ui::open(cx, "key");
    ui.with(cx, |w, cx| {
        ui.main.update(cx, |m, cx| {
            m.open_settings(Tab::Sync, w, cx);
            m.on_sync_status(Status { state: State::NotConfigured, configured: false, ..Default::default() }, w, cx);
        })
    });
    ui.click(cx, "sync-key");
    ui.input(cx, "不是 key");
    ui.click(cx, "key-save");
    assert!(ui.see(cx, "key-save"), "不对的 key 留在表单里");
    assert_eq!(SettingsFile::load(&ui.dir.join("settings.toml")).now.dropbox_app_key, "");
    ui.click(cx, "key-cancel");
    assert!(ui.see(cx, "sync-key"));
}

/// 给 `tools/sandbox/shots.ps1` 造一份演示数据:写到环境变量 `QINGYU_PLAN_DEMO` 指定的文件
#[test]
#[ignore = "只在截图时用"]
fn demo_db() {
    use plan::Draft;
    let path = std::path::PathBuf::from(std::env::var("QINGYU_PLAN_DEMO").expect("要设置 QINGYU_PLAN_DEMO"));
    let db = Db::open(&path, "demo").unwrap();
    let now = crate::db::now_ms();
    let today = chrono::Local::now().date_naive();
    let day = |n: i64| Some(today + chrono::Duration::days(n));
    let put = |f: &dyn Fn(&Model) -> Vec<sync::store::Edit>| {
        db.edit(&f(&db.model().unwrap())).unwrap();
    };
    put(&|m| m.add_folder("office", "上班", now));
    for (i, (id, name, emoji, folder)) in
        [("work", "工作", "💼", "office"), ("meet", "会议", "📅", "office"), ("home", "生活", "🏠", ""), ("read", "读书笔记", "📚", "")].into_iter().enumerate()
    {
        put(&|m| m.add_list(id, name, emoji, folder, now + i as i64));
    }
    let tasks = [
        ("t1", "整理季度报告，发给团队确认", "work", day(0), true),
        ("t2", "给牙医打电话预约复查", "home", day(-2), false),
        ("t3", "买牛奶、鸡蛋和面包", "home", day(0), false),
        ("t4", "Review the pull request about sync retries", "work", day(0), false),
        ("t5", "订春节回家的火车票", "home", day(1), true),
        ("t6", "写完《设计心理学》第三章的笔记", "read", day(3), false),
        ("t7", "更新简历", INBOX, None, false),
        ("t8", "准备周一的分享：一个很长很长的标题，用来看看一行放不下的时候会不会正确地截断而不是把右边的星标挤出去", "work", day(12), false),
        ("t9", "浇花", "home", day(0), false),
        ("ta", "归还图书馆的书", "read", None, false),
    ];
    for (i, (id, title, list, due, star)) in tasks.into_iter().rev().enumerate() {
        let d = Draft { title: title.into(), list: list.into(), due, star };
        db.edit(&db.model().unwrap().add_task(id, &d, now - 3_600_000 + i as i64)).unwrap();
    }
    db.edit(&Model::set_note("t1", "重点写同步功能的进展。\n数据用上周五导出的那一份，图表换成新的配色。")).unwrap();
    for (i, s) in ["汇总各组的数据", "画两张图", "请同事过一遍"].into_iter().enumerate() {
        db.edit(&db.model().unwrap().add_step(&format!("s{i}"), "t1", s, now + i as i64)).unwrap();
    }
    put(&|m| m.set_step_done("t1", "s0", true));
    put(&|_| Model::set_ordered("t1", true));
    put(&|m| m.set_done("t9", true, now - 600_000));
    // 时间、提醒、循环
    let clock = plan::time::minute(chrono::Local::now().naive_local());
    let when = |id: &str, w: plan::time::When| {
        put(&|m| m.set_when(id, w.clone(), clock));
    };
    use plan::time::{Repeat, Unit, When};
    let t = |h, m| chrono::NaiveTime::from_hms_opt(h, m, 0);
    when("t1", When { due: day(1), time: t(15, 30), repeat: None, remind: vec![30, 1440] });
    when("t3", When { due: day(0), time: t(18, 0), repeat: Some(Repeat::new(1, Unit::Week)), remind: vec![] });
    when("t6", When { due: day(3), time: None, repeat: Some(Repeat::new(1, Unit::Month)), remind: vec![0] });
    // 开着的时候正好到时间,用来看提醒弹窗
    if let Some(after) = std::env::var("QINGYU_PLAN_DEMO_REMIND").ok().and_then(|n| n.parse::<i64>().ok()) {
        let at = clock + chrono::Duration::minutes(after);
        put(&|m| m.add_task("ra", &Draft { title: "吃降压药".into(), list: "home".into(), ..Draft::default() }, now));
        put(&|_| Model::set_note("ra", "饭后半小时吃一片。\n药在厨房左边第二个抽屉。"));
        when("ra", When { due: Some(at.date()), time: Some(at.time()), repeat: Some(Repeat::new(1, Unit::Day)), remind: vec![0] });
        put(&|m| m.add_task("rb", &Draft { title: "和设计组开评审会".into(), list: "meet".into(), ..Draft::default() }, now));
        let at = at + chrono::Duration::minutes(5);
        when("rb", When { due: Some(at.date()), time: Some(at.time()), repeat: None, remind: vec![5] });
    }
    db.run(|c| c.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))).ok();
}
