//! 主窗口:状态、改动的唯一入口([`MainWindow::edit`])、快捷键、布局。

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use chrono::{Local, NaiveDate, NaiveDateTime, Timelike as _};
use gpui_kit::assets::IconName as Lucide;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::time_field::{TimeFieldEvent, TimeFieldState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use plan::time::{Alert, minute};
use plan::view::{Page, View};
use plan::{Model, Spot};
use sync::engine::Cmd;
use sync::store::Edit;
use theme::Theme;

use crate::db::Db;
use crate::detail::Detail;
use crate::finder::Finder;
use crate::form::Form;
use crate::settings::{Settings, SettingsFile};
use crate::sync_ui::SyncUi;
use crate::theme_ui::{self, BtnKind, Look, icon_btn, text_btn};

actions!(plan, [NewTask, Find, OpenSettings, Back, UndoLast, PickDate, RowUp, RowDown, RowToggle, RowOpen, RowDelete]);

const CONTEXT: &str = "QingYuPlan";
/// 任务列表里才有的键:输入框里按空格是打字,不能勾掉任务
pub(crate) const LIST_CONTEXT: &str = "TaskList";
pub(crate) const DETAIL_CONTEXT: &str = "TaskDetail";
/// 撤销条显示多久
const UNDO_FOR: Duration = Duration::from_secs(10);
/// 刚勾掉的任务在原位停多久
const LEAVE_AFTER: Duration = Duration::from_millis(700);
/// 窗口比这窄时,详情盖在列表上面
const NARROW: Pixels = px(960.);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-n", NewTask, Some(CONTEXT)),
        KeyBinding::new("ctrl-f", Find, Some(CONTEXT)),
        KeyBinding::new("ctrl-,", OpenSettings, Some(CONTEXT)),
        KeyBinding::new("escape", Back, Some(CONTEXT)),
        KeyBinding::new("ctrl-z", UndoLast, Some(CONTEXT)),
        KeyBinding::new("ctrl-d", PickDate, Some(CONTEXT)),
        KeyBinding::new("up", RowUp, Some(LIST_CONTEXT)),
        KeyBinding::new("down", RowDown, Some(LIST_CONTEXT)),
        KeyBinding::new("space", RowToggle, Some(LIST_CONTEXT)),
        KeyBinding::new("enter", RowOpen, Some(LIST_CONTEXT)),
        KeyBinding::new("delete", RowDelete, Some(LIST_CONTEXT)),
    ]);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    General,
    Look,
    Remind,
    Sync,
    Api,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Screen {
    Tasks,
    Settings(Tab),
}

/// 做完一件事的声音(由 tools/gen_sound.py 合成)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sound {
    Task,
    Step,
}

pub(crate) struct Undo {
    pub text: SharedString,
    edits: Vec<Edit>,
    n: u64,
}

/// 刚勾掉的任务先留在原位:看得到勾上了,也来得及再点一下取消。数据已经写好了,只是显示慢一步
pub(crate) struct Leaving {
    pub page: Page,
    pub ids: HashSet<String>,
    n: u64,
}

pub struct MainWindow {
    pub(crate) look: Look,
    pub(crate) settings: SettingsFile,
    pub(crate) test_mode: bool,
    pub(crate) db: Arc<Db>,
    pub(crate) model: Model,
    /// 现在的时间,跟着时钟走
    pub(crate) now: NaiveDateTime,
    pub(crate) today: NaiveDate,
    pub(crate) screen: Screen,
    pub(crate) view: View,
    pub(crate) search: Entity<InputState>,
    pub(crate) finder: Finder,
    pub(crate) add: Entity<InputState>,
    pub(crate) detail: Option<Detail>,
    /// 设置里全天任务的提醒时间
    pub(crate) remind_at: Entity<TimeFieldState>,
    /// 新建、编辑清单和文件夹的对话框
    pub(crate) form: Option<Form>,
    /// 拖动清单、文件夹时的落点
    pub(crate) spot: Option<Spot>,
    /// 拖着任务停在哪个收起的文件夹上
    pub(crate) hover_folder: Option<String>,
    /// 画出来以后滚动到这个任务
    pub(crate) scroll_to: Option<String>,
    pub(crate) scroll: ScrollHandle,
    /// 正在问要不要删的清单
    pub(crate) asking: Option<(String, FocusHandle)>,
    /// 用上下键走到的任务
    pub(crate) cursor: Option<String>,
    pub(crate) list_focus: FocusHandle,
    pub(crate) leaving: Option<Leaving>,
    pub(crate) undo: Option<Undo>,
    undo_n: u64,
    pub(crate) error: Option<SharedString>,
    pub(crate) sync_ui: SyncUi,
    pub(crate) api: crate::api::ApiUi,
    pub(crate) update: crate::updater::UpdateUi,
    /// 弹不弹提醒
    pub(crate) reminding: bool,
    /// 弹窗里的提醒
    pub(crate) alerts: Vec<Alert>,
    pub(crate) popup: Option<AnyWindowHandle>,
    pub(crate) popup_opening: bool,
    pub(crate) tray: Option<::platform::tray::Tray>,
    /// 开机自动启动开着
    pub(crate) autostart: bool,
    /// 测试时固定的时间
    #[cfg(test)]
    pub(crate) fixed_now: Option<NaiveDateTime>,
    /// 测试时不出声,只记下来
    #[cfg(test)]
    pub(crate) heard: Vec<Sound>,
    focus: FocusHandle,
    pub(crate) window: AnyWindowHandle,
    _subs: Vec<Subscription>,
}

fn local_now() -> NaiveDateTime {
    Local::now().naive_local()
}

impl MainWindow {
    pub fn new(db: Arc<Db>, settings: SettingsFile, test_mode: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme = Theme::preset(settings.now.theme).unwrap_or_default();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜名字、意思或拼音"));
        let add = cx.new(|cx| InputState::new(window, cx).placeholder("添加任务"));
        let remind_at = cx.new(|cx| TimeFieldState::new(window, cx));
        remind_at.update(cx, |s, cx| s.set_time(settings.now.all_day(), window, cx));
        let subs = vec![
            cx.subscribe_in(&remind_at, window, |this, _, e: &TimeFieldEvent, _, cx| {
                let TimeFieldEvent::Change(at) = *e;
                this.change_settings(cx, |s| s.remind_at = at.format("%H:%M").to_string());
                this.reload(cx);
            }),
            cx.subscribe_in(&search, window, |this, _, e: &InputEvent, _, cx| {
                if let InputEvent::Change = e {
                    this.close_detail(cx);
                    this.leaving = None;
                    this.search_again(cx);
                }
            }),
            cx.subscribe_in(&add, window, |this, _, e: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = e {
                    this.add_task(window, cx);
                }
            }),
        ];
        let focus = cx.focus_handle();
        let list_focus = cx.focus_handle().tab_stop(true);
        list_focus.focus(window, cx);
        // 有焦点的东西没了(比如点了详情里的关闭):交还给列表,快捷键才接着管用
        let lost = cx.on_focus_lost(window, |this, window, cx| {
            // 用 Ctrl+D 打开的日期弹层,焦点先到,月历晚一帧才画出来:那不算丢
            if !this.detail.as_ref().is_some_and(|d| d.when_open && d.when_focus.is_focused(window)) {
                this.focus_root(window, cx);
            }
        });
        let subs = subs.into_iter().chain([lost]).collect();
        let (model, error) = match db.model_at(local_now(), settings.now.all_day()) {
            Ok(m) => (m, settings.error.clone()),
            Err(e) => (Model::default(), Some(format!("清单读不出来：{e}"))),
        };
        // 每到整分钟看一次有没有要提醒的;最长隔 10 秒,电脑睡眠醒来后很快就能赶上
        cx.spawn(async move |this, cx| {
            loop {
                let to_minute = Duration::from_millis(u64::from(60 - local_now().second().min(59)) * 1000 + 50);
                cx.background_executor().timer(to_minute.min(Duration::from_secs(10))).await;
                let alive = this.update(cx, |this: &mut Self, cx| this.tick(cx));
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        MainWindow {
            look: Look::new(&theme),
            settings,
            test_mode,
            db,
            finder: Finder::new(&model),
            model,
            now: local_now(),
            today: local_now().date(),
            screen: Screen::Tasks,
            view: View::Today,
            search,
            add,
            detail: None,
            remind_at,
            form: None,
            spot: None,
            hover_folder: None,
            scroll_to: None,
            scroll: ScrollHandle::new(),
            asking: None,
            cursor: None,
            list_focus,
            leaving: None,
            undo: None,
            undo_n: 0,
            error: error.map(Into::into),
            sync_ui: SyncUi::default(),
            api: crate::api::ApiUi::default(),
            update: crate::updater::UpdateUi::default(),
            reminding: false,
            alerts: Vec::new(),
            popup: None,
            popup_opening: false,
            tray: None,
            autostart: !test_mode && std::env::current_exe().is_ok_and(|e| ::platform::autostart::enabled(&e)),
            #[cfg(test)]
            fixed_now: None,
            #[cfg(test)]
            heard: Vec::new(),
            focus,
            window: window.window_handle(),
            _subs: subs,
        }
    }

    // ------------------------------------------------------------ 时间

    pub(crate) fn clock(&self) -> NaiveDateTime {
        #[cfg(test)]
        if let Some(t) = self.fixed_now {
            return t;
        }
        local_now()
    }

    pub(crate) fn clock_ms(&self) -> i64 {
        #[cfg(test)]
        if let Some(t) = self.fixed_now {
            return t.and_local_timezone(Local).unwrap().timestamp_millis();
        }
        crate::db::now_ms()
    }

    /// 时钟走了:过了午夜"今天"要变,循环的任务换到新的一次,到时间的提醒要弹
    pub(crate) fn tick(&mut self, cx: &mut Context<Self>) {
        let (old, now) = (self.now, self.clock());
        if minute(old) == minute(now) {
            return;
        }
        if now < old {
            // 时钟往回拨了:重新推算
            self.reload(cx);
            return;
        }
        self.set_now(now);
        if self.model.settle(now, self.settings.now.all_day()) {
            self.after_change(cx);
        }
        self.check_alerts(cx);
        cx.notify();
    }

    fn set_now(&mut self, now: NaiveDateTime) {
        self.now = now;
        self.today = now.date();
    }

    /// 做完了,响一声
    pub(crate) fn cheer(&mut self, sound: Sound) {
        if !self.settings.now.cheer {
            return;
        }
        #[cfg(test)]
        self.heard.push(sound);
        #[cfg(not(test))]
        ::platform::win::play(match sound {
            Sound::Task => include_bytes!("../resources/done.wav"),
            Sound::Step => include_bytes!("../resources/step.wav"),
        });
    }

    // ------------------------------------------------------------ 数据

    /// 写进数据库、重新读、通知同步。返回有没有写成
    pub(crate) fn edit(&mut self, edits: Vec<Edit>, cx: &mut Context<Self>) -> bool {
        match self.db.edit(&edits) {
            Ok(a) => {
                if a.recorded {
                    self.sync_send(Cmd::LocalChanged);
                }
                if a.changed {
                    self.reload(cx);
                }
                true
            }
            Err(e) => {
                self.error = Some(format!("没能保存：{e}").into());
                cx.notify();
                false
            }
        }
    }

    /// 从数据库重新读(本机改动之后、同步收到改动之后)
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        self.set_now(self.clock());
        match self.db.model_at(self.now, self.settings.now.all_day()) {
            Ok(m) => self.model = m,
            Err(e) => self.error = Some(format!("清单读不出来：{e}").into()),
        }
        if let View::List(id) = &self.view
            && id != plan::INBOX
            && self.model.list(id).is_none()
        {
            self.view = View::List(plan::INBOX.into());
            self.leaving = None;
        }
        self.after_change(cx);
        self.check_alerts(cx);
        cx.notify();
    }

    /// 内存里的清单变了:搜索和详情跟着更新
    fn after_change(&mut self, cx: &mut Context<Self>) {
        self.update_search(cx);
        // 更新输入框要用到窗口;现在可能正在窗口的更新里,放到之后做
        let me = cx.entity().downgrade();
        let window = self.window;
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| me.update(cx, |this, cx| this.refresh_detail(window, cx)));
        });
    }

    /// 删除之类的改动:下面显示一会儿撤销条
    pub(crate) fn edit_undoable(&mut self, edits: Vec<Edit>, text: String, cx: &mut Context<Self>) -> bool {
        let back = plan::undelete(&edits);
        self.edit_with_undo(edits, back, text, cx)
    }

    /// 改动之后显示一会儿撤销条;`back` 是撤销时要写的。返回有没有写成
    pub(crate) fn edit_with_undo(&mut self, edits: Vec<Edit>, back: Vec<Edit>, text: String, cx: &mut Context<Self>) -> bool {
        if !self.edit(edits, cx) {
            return false;
        }
        self.undo_n += 1;
        let n = self.undo_n;
        self.undo = Some(Undo { text: text.into(), edits: back, n });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(UNDO_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this.undo.as_ref().is_some_and(|u| u.n == n) {
                    this.undo = None;
                    cx.notify();
                }
            });
        })
        .detach();
        true
    }

    /// 勾掉之前叫一次,记下现在的样子
    pub(crate) fn hold_page(&mut self, id: &str, cx: &mut Context<Self>) {
        let n = self.leaving.as_ref().map_or(0, |l| l.n) + 1;
        match &mut self.leaving {
            Some(l) => {
                l.ids.insert(id.into());
                l.n = n;
            }
            None => self.leaving = Some(Leaving { page: self.page(cx), ids: HashSet::from([id.to_string()]), n }),
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LEAVE_AFTER).await;
            let _ = this.update(cx, |this, cx| {
                if this.leaving.as_ref().is_some_and(|l| l.n == n) {
                    this.leaving = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn undo(&mut self, cx: &mut Context<Self>) {
        if let Some(u) = self.undo.take() {
            self.leaving = None;
            self.edit(u.edits, cx);
            cx.notify();
        }
    }

    pub(crate) fn change_settings(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        f(&mut self.settings.now);
        if let Err(e) = self.settings.save() {
            self.error = Some(e.into());
        }
        cx.notify();
    }

    pub(crate) fn set_theme(&mut self, n: u8, cx: &mut Context<Self>) {
        let Some(t) = Theme::preset(n) else { return };
        theme_ui::apply(&t, cx);
        self.look = Look::new(&t);
        self.change_settings(cx, |s| s.theme = n);
        cx.refresh_windows();
    }

    // ------------------------------------------------------------ 导航

    /// 焦点放回列表(设置页里没有列表,放在窗口上)
    pub(crate) fn focus_root(&self, window: &mut Window, cx: &mut Context<Self>) {
        let f = if self.screen == Screen::Tasks { &self.list_focus } else { &self.focus };
        f.focus(window, cx);
    }

    pub(crate) fn searching(&self, cx: &App) -> bool {
        !self.search.read(cx).value().trim().is_empty()
    }

    pub(crate) fn show_view(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) {
        self.close_detail(cx);
        self.cursor = None;
        self.leaving = None;
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.view = view;
        cx.notify();
    }

    pub(crate) fn open_settings(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) {
        self.close_detail(cx);
        // 对话框开着时标题栏的按钮仍然能点
        self.form = None;
        self.asking = None;
        self.screen = Screen::Settings(tab);
        self.focus_root(window, cx);
        cx.notify();
    }

    pub(crate) fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.screen = Screen::Tasks;
        self.focus_root(window, cx);
        cx.notify();
    }

    pub(crate) fn on_new(&mut self, _: &NewTask, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal() {
            return;
        }
        self.screen = Screen::Tasks;
        if self.view == View::Done || self.searching(cx) {
            let view = if self.view == View::Done { View::List(plan::INBOX.into()) } else { self.view.clone() };
            self.show_view(view, window, cx);
        }
        self.add.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn on_find(&mut self, _: &Find, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal() {
            return;
        }
        self.screen = Screen::Tasks;
        self.search.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn on_settings(&mut self, _: &OpenSettings, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal() {
            return;
        }
        self.open_settings(Tab::General, window, cx);
    }

    /// Esc:依次关掉对话框、离开设置、关掉详情、清空搜索
    /// 有对话框开着:后面的快捷键不管用
    fn modal(&self) -> bool {
        self.form.is_some() || self.asking.is_some()
    }

    fn on_back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        if self.form.is_some() {
            self.close_form(window, cx);
        } else if self.asking.take().is_some() {
        } else if matches!(self.screen, Screen::Settings(_)) {
            self.leave_settings(window, cx);
        } else if self.detail.is_some() {
            self.close_detail(cx);
        } else if self.searching(cx) {
            self.search.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.focus_root(window, cx);
        cx.notify();
    }

    // ------------------------------------------------------------ 列表里的键盘操作

    /// 列表自己有焦点时才管;焦点在列表里别的按钮上时,键交给那个按钮
    fn on_list(&self, window: &Window, cx: &mut Context<Self>) -> bool {
        let on = self.list_focus.is_focused(window);
        if !on {
            cx.propagate();
        }
        on
    }

    /// 现在选中的任务,以及列表里它后面(没有就前面)的那个
    fn at_cursor(&self, cx: &App) -> Option<(String, Option<String>)> {
        let all = self.shown_ids(cx);
        let i = all.iter().position(|id| self.cursor.as_ref() == Some(id))?;
        let next = all.get(i + 1).or(i.checked_sub(1).and_then(|i| all.get(i))).cloned();
        Some((all[i].clone(), next))
    }

    fn step_cursor(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.on_list(window, cx) {
            return;
        }
        let all = self.shown_ids(cx);
        let to = match all.iter().position(|id| self.cursor.as_ref() == Some(id)) {
            Some(i) if down => (i + 1).min(all.len() - 1),
            Some(i) => i.saturating_sub(1),
            None => 0,
        };
        let Some(id) = all.get(to).cloned() else { return };
        // 详情开着时跟着换
        if self.detail.is_some() {
            self.open_task(&id, window, cx);
        }
        self.scroll_to = Some(id.clone());
        self.cursor = Some(id);
        cx.notify();
    }

    fn on_row_toggle(&mut self, _: &RowToggle, window: &mut Window, cx: &mut Context<Self>) {
        if !self.on_list(window, cx) {
            return;
        }
        let Some((id, next)) = self.at_cursor(cx) else { return };
        let done = self.model.task(&id).is_some_and(|t| t.is_done());
        self.set_done(&id, !done, cx);
        if !done {
            self.cursor = next;
        }
    }

    fn on_row_open(&mut self, _: &RowOpen, window: &mut Window, cx: &mut Context<Self>) {
        if !self.on_list(window, cx) {
            return;
        }
        let Some((id, _)) = self.at_cursor(cx) else { return };
        self.open_task(&id, window, cx);
        if let Some(d) = &self.detail {
            d.title.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn on_row_delete(&mut self, _: &RowDelete, window: &mut Window, cx: &mut Context<Self>) {
        if !self.on_list(window, cx) {
            return;
        }
        let Some((id, next)) = self.at_cursor(cx) else { return };
        self.delete_task(&id, cx);
        self.cursor = next;
    }

    /// Ctrl+D:给开着详情的、或选中的任务选日期
    fn on_pick_date(&mut self, _: &PickDate, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal() || self.screen != Screen::Tasks {
            return;
        }
        if self.detail.is_none() {
            let Some((id, _)) = self.at_cursor(cx) else { return };
            self.open_task(&id, window, cx);
        }
        self.open_when(window, cx);
    }

    fn on_undo(&mut self, _: &UndoLast, _: &mut Window, cx: &mut Context<Self>) {
        self.undo(cx);
    }

    /// 窗口下面浮着的提示:出错的留到自己关掉,撤销的过一会儿消失。不占位置,列表不会跳
    fn render_bars(&self, cx: &mut Context<Self>) -> Option<Div> {
        let look = &self.look;
        if self.error.is_none() && self.undo.is_none() {
            return None;
        }
        let bar = || {
            h_flex()
                .occlude()
                .max_w(px(520.))
                .min_h(px(40.))
                .pl(px(14.))
                .pr(px(6.))
                .py(px(5.))
                .gap(px(10.))
                .items_center()
                .rounded(look.radius)
                .bg(look.paper_bg)
                .text_color(look.paper_text)
                .border_1()
                .border_color(look.paper_line)
                .shadow_lg()
                .text_size(px(13.))
        };
        let icon = |i: Lucide, c: Hsla| Icon::new(i).with_size(px(16.)).flex_shrink_0().text_color(c);
        let error = self.error.clone().map(|e| {
            bar()
                .id("error-bar")
                .test_support()
                .child(icon(Lucide::CircleAlert, look.danger))
                .child(div().flex_1().min_w_0().child(e))
                .child(icon_btn("close-error", Lucide::X, "关闭", look.paper_muted, look).on_click(cx.listener(|this, _, _, cx| {
                    this.error = None;
                    cx.notify();
                })))
        });
        let undo = self.undo.as_ref().map(|u| {
            bar().child(icon(Lucide::CircleCheck, look.mark)).child(div().flex_1().min_w_0().truncate().child(u.text.clone())).child(
                text_btn("undo", "撤销", BtnKind::Plain, true, look)
                    .border_color(transparent_black())
                    .text_color(look.link)
                    .font_weight(FontWeight::SEMIBOLD)
                    .tooltip(|window, cx| Tooltip::new("Ctrl+Z").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
        });
        Some(div().absolute().left_0().right_0().bottom(px(20.)).flex().flex_col().items_center().gap(px(8.)).children(error).children(undo))
    }
}

impl Render for MainWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = self.look.clone();
        let shape = &look.theme.shape;
        let bar = self.render_titlebar(window, cx).into_any_element();
        let form = self.render_form(cx);
        let body = match self.screen {
            Screen::Tasks => {
                let detail = self.render_detail(cx).map(|d| d.into_any_element());
                let side = self.render_sidebar(cx).into_any_element();
                let tasks = self.render_tasks(window, cx).into_any_element();
                let mut paper = h_flex().relative().size_full().items_start().child(tasks);
                if let Some(d) = detail {
                    let panel = h_flex().h_full().flex_shrink_0().items_start().child(theme_ui::vrule(&look)).child(d);
                    paper = paper.child(if window.viewport_size().width < NARROW {
                        panel.absolute().top_0().right_0().bottom_0().occlude().bg(look.paper_bg).shadow_xl()
                    } else {
                        panel
                    });
                }
                (side, paper)
            }
            Screen::Settings(tab) => {
                let side = self.render_settings_nav(tab, cx).into_any_element();
                (side, h_flex().size_full().items_start().child(self.render_settings(tab, cx)))
            }
        };
        let (side, paper) = body;
        let paper = paper.bg(look.paper_bg).overflow_hidden();
        // 内嵌卡片,或与外壳齐平
        let paper = match shape.paper_card {
            Some((inset, border)) => {
                let card = paper.rounded(px(shape.window_radius)).border(px(border)).border_color(look.paper_line);
                let card = if look.dashed() { card.border_dashed() } else { card };
                div().flex_1().min_w_0().h_full().pr(px(inset)).pb(px(inset)).child(card)
            }
            None => {
                div().flex_1().min_w_0().h_full().border_l(look.line).border_color(look.shell_line).child(paper)
            }
        };
        v_flex()
            .id("root")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_new))
            .on_action(cx.listener(Self::on_find))
            .on_action(cx.listener(Self::on_settings))
            .on_action(cx.listener(Self::on_back))
            .on_action(cx.listener(Self::on_undo))
            .on_action(cx.listener(Self::on_pick_date))
            .on_action(cx.listener(|this, _: &RowUp, window, cx| this.step_cursor(false, window, cx)))
            .on_action(cx.listener(|this, _: &RowDown, window, cx| this.step_cursor(true, window, cx)))
            .on_action(cx.listener(Self::on_row_toggle))
            .on_action(cx.listener(Self::on_row_open))
            .on_action(cx.listener(Self::on_row_delete))
            .relative()
            .size_full()
            .bg(look.shell_bg)
            .text_color(look.shell_text)
            .font_family(look.font.clone())
            .font_weight(FontWeight(shape.body_weight as f32))
            .text_size(px(14.))
            .child(bar)
            .when(shape.titlebar_rule > 0., |el| {
                el.child(div().w_full().flex_shrink_0().h(px(shape.titlebar_rule)).bg(look.shell_line))
            })
            .child(h_flex().flex_1().min_h_0().w_full().items_start().pt(px(if shape.titlebar_rule > 0. { 0. } else { 2. })).child(side).child(paper))
            .children(form)
            .children(self.render_ask(cx))
            .children(self.render_bars(cx))
    }
}
