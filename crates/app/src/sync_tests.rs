//! 两台"电脑"(各自的数据库和同步线程)经过一个假的 Dropbox 同步清单。

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plan::time::{Repeat, Unit, When};
use plan::{Draft, INBOX, Model};
use sync::engine::{self, Cmd, Config, Handle, Timing};
use sync::oauth::Endpoints;
use sync::round::Tuning;
use sync::status::{State, Status};
use sync::store::Edit;

use crate::db::{Db, new_id, now_ms, random32};

#[path = "../../sync/tests/fake_dropbox/mod.rs"]
mod fake_dropbox;
use fake_dropbox::{APP_KEY, Fake};

struct Host {
    db: Db,
    name: &'static str,
    secrets: Mutex<BTreeMap<String, String>>,
    status: Mutex<Status>,
}

impl sync::round::Host for Host {
    fn db<R, F>(&self, f: F) -> Result<R, String>
    where
        R: Send + 'static,
        F: FnOnce(&rusqlite::Connection) -> rusqlite::Result<R> + Send + 'static,
    {
        self.db.run(f)
    }
    fn changed(&self) {}
    fn now_ms(&self) -> i64 {
        now_ms()
    }
    fn random(&self) -> [u8; 32] {
        random32()
    }
    fn secret_get(&self, name: &str) -> Option<String> {
        self.secrets.lock().unwrap().get(name).cloned()
    }
    fn secret_set(&self, name: &str, value: &str) -> Result<(), String> {
        let mut s = self.secrets.lock().unwrap();
        if value.is_empty() { s.remove(name) } else { s.insert(name.into(), value.into()) };
        Ok(())
    }
    fn computer_name(&self) -> String {
        self.name.into()
    }
    fn open_url(&self, _: &str) {}
    fn status(&self, s: Status) {
        *self.status.lock().unwrap() = s;
    }
}

struct Pc {
    host: Arc<Host>,
    engine: Option<Handle>,
}

impl Pc {
    fn new(fake: &Fake, name: &'static str) -> Pc {
        let host = Arc::new(Host { db: Db::memory(), name, secrets: Mutex::default(), status: Mutex::default() });
        let timing = Timing { debounce_ms: 50, min_interval_ms: 100, max_delay_ms: 300, changes_ms: 50, longpoll_s: 2, ..Timing::default() };
        let cfg = Config { app_key: APP_KEY.into(), endpoints: Endpoints::single(&fake.base), timing, tuning: Tuning::default() };
        Pc { engine: Some(engine::start(host.clone(), cfg)), host }
    }

    fn wait(&self, what: &str, f: impl Fn(&Self, &Status) -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let s = self.host.status.lock().unwrap().clone();
            if f(self, &s) {
                return;
            }
            assert!(Instant::now() < end, "{}:等不到 {what}:{s:#?}", self.host.name);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn connect(&self) {
        let e = self.engine.as_ref().unwrap();
        e.send(Cmd::Connect);
        self.wait("授权", |_, s| s.state == State::Authorizing);
        let url = self.host.status.lock().unwrap().auth.clone().unwrap().url;
        e.send(Cmd::Code(Fake::approve(&url).unwrap(), None));
        self.wait("连上", |_, s| s.state == State::Idle && s.last.as_ref().is_some_and(|l| l.ok));
    }

    fn edit(&self, e: Vec<Edit>) {
        if self.host.db.edit(&e).unwrap().recorded {
            self.engine.as_ref().unwrap().send(Cmd::LocalChanged);
        }
    }

    fn model(&self) -> Model {
        self.host.db.model().unwrap()
    }

    fn task(&self, title: &str, list: &str) -> String {
        let id = new_id();
        self.edit(self.model().add_task(&id, &Draft { title: title.into(), list: list.into(), ..Draft::default() }, now_ms()));
        id
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        if let Some(e) = self.engine.take() {
            e.quit();
        }
    }
}

#[test]
fn two_computers() {
    let fake = Fake::start();
    let (a, b) = (Pc::new(&fake, "A"), Pc::new(&fake, "B"));
    // 连接之前两边各有数据,都有一个叫"工作"的清单
    a.edit(a.model().add_list("aaaa", "工作", "💼", "", now_ms()));
    let t1 = a.task("写方案", "aaaa");
    b.edit(b.model().add_list("bbbb", "工作", "", "", now_ms()));
    let t2 = b.task("开会", "bbbb");
    a.connect();
    b.connect();
    a.wait("B 的任务", |p, _| p.model().tasks.len() == 2);
    let m = a.model();
    assert_eq!(m.lists.len(), 1, "同名的清单合成一个");
    assert!(m.tasks.iter().all(|t| t.list == "aaaa"));

    // 同一个任务,两边改不同的字段
    a.edit(Model::set_star(&t1, true));
    b.edit([Model::set_note(&t1, "周五前"), b.model().add_step("5555", &t1, "列提纲", now_ms())].concat());
    b.edit(b.model().set_done(&t2, true, now_ms()));
    // 文件夹、头像、时间、提醒也同步
    b.edit(b.model().add_folder("f1", "上班", now_ms()));
    b.edit(b.model().change_list("aaaa", "工作", "🏢", "f1"));
    let now = chrono::Local::now().naive_local();
    let when = When { due: Some(now.date() + chrono::Days::new(3)), time: chrono::NaiveTime::from_hms_opt(8, 30, 0), repeat: Some(Repeat::new(2, Unit::Day)), remind: vec![5, 60] };
    b.edit(b.model().set_when(&t1, when.clone(), now));
    for p in [&a, &b] {
        p.wait("两边的改动", |p, _| {
            let m = p.model();
            let t = m.task(&t1).unwrap();
            m.tree().len() == 1 && m.list_label("aaaa") == "🏢 工作" && When::of(t).remind == when.remind && t.repeat.is_some_and(|r| r.text() == "每 2 天")
                && t.star && t.note == "周五前" && t.steps.len() == 1 && m.task(&t2).unwrap().is_done()
        });
    }
    // 删除、撤销都传过去
    a.edit(Model::delete_task(&t2));
    b.wait("删除", |p, _| p.model().task(&t2).is_none());
    b.edit(plan::undelete(&Model::delete_task(&t2)));
    a.wait("撤销删除", |p, _| p.model().task(&t2).is_some());
    // 断开期间的改动,重新连上后补上
    b.engine.as_ref().unwrap().send(Cmd::Disconnect);
    b.wait("断开", |_, s| s.state == State::Disconnected);
    let t3 = b.task("离线时加的", INBOX);
    b.connect();
    a.wait("离线时加的", |p, _| p.model().task(&t3).is_some());
    a.wait("一致", |p, _| p.model() == b.model());
}
