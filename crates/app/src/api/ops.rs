//! AI 和别的程序能做的操作:增删读改清单、文件夹、任务、子任务。
//!
//! 普通接口([`super::http`])和 MCP([`super::mcp`])都走 [`call`],所以两边能做的事、规则、
//! 返回的内容完全一样。一次调用是一个事务:要么全部写成,要么什么都没变。
//!
//! 参数都先检查再写;不认识的参数、不对的格式直接报错,不猜、不悄悄截断 —— 对方看不到界面,
//! 悄悄改掉它写的东西它不会知道。

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use plan::time::{Repeat, Unit, When};
use plan::{Draft, INBOX, INBOX_NAME, List, Model, Task};
use search::Index;
use serde_json::{Map, Value, json};
use sync::store::{self, Applied, Edit};

use crate::db::{Db, new_id, now_ms};

/// 一次最多返回几个任务
const MAX_LIMIT: i64 = 500;
/// 列出任务时,备注超过这么多字只给开头
const NOTE_START: usize = 200;
/// 最多提前多久提醒(分钟)
const MAX_REMIND: i64 = 60 * 1440;
const MAX_STEPS: usize = 200;

/// 没做成的原因
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fail {
    /// 参数不对
    Bad(String),
    /// 没有这个东西
    Missing(String),
    /// 现在不能这样做
    Conflict(String),
    /// 程序自己的问题
    Inner(String),
}

impl From<String> for Fail {
    fn from(e: String) -> Fail {
        Fail::Inner(e)
    }
}

impl Fail {
    /// (HTTP 状态码, 给程序看的代号, 说明)
    pub fn parts(&self) -> (u16, &'static str, &str) {
        match self {
            Fail::Bad(s) => (400, "bad_request", s),
            Fail::Missing(s) => (404, "not_found", s),
            Fail::Conflict(s) => (409, "conflict", s),
            Fail::Inner(s) => (500, "internal", s),
        }
    }
}

type Res<T = Value> = Result<T, Fail>;

fn bad<T>(s: impl Into<String>) -> Res<T> {
    Err(Fail::Bad(s.into()))
}

/// 还没取走的参数
struct Args(Map<String, Value>);

impl Args {
    /// 没给是 `None`;给了 `null` 是 `Some(None)`
    fn get<T>(&mut self, k: &str, want: &str, f: impl FnOnce(&Value) -> Option<T>) -> Res<Option<Option<T>>> {
        match self.0.remove(k) {
            None => Ok(None),
            Some(Value::Null) => Ok(Some(None)),
            Some(v) => match f(&v) {
                Some(t) => Ok(Some(Some(t))),
                None => bad(format!("{k} 应该是{want}，收到的是 {}", brief(&v))),
            },
        }
    }

    /// 不能是 `null` 的
    fn some<T>(&mut self, k: &str, want: &str, f: impl FnOnce(&Value) -> Option<T>) -> Res<Option<T>> {
        match self.get(k, want, f)? {
            Some(None) => bad(format!("{k} 不能是 null")),
            v => Ok(v.flatten()),
        }
    }

    fn need(&mut self, k: &str) -> Res<String> {
        self.some(k, "文字", text)?.map_or_else(|| bad(format!("缺少参数 {k}")), Ok)
    }

    /// 标题和名字:去掉多余的空白,不能空着
    fn title(&mut self, k: &str) -> Res<Option<String>> {
        let Some(s) = self.some(k, "文字", text)? else { return Ok(None) };
        title(k, &s).map(Some)
    }

    fn need_title(&mut self, k: &str) -> Res<String> {
        self.title(k)?.map_or_else(|| bad(format!("缺少参数 {k}")), Ok)
    }

    fn flag(&mut self, k: &str) -> Res<Option<bool>> {
        self.some(k, " true 或 false", boolean)
    }

    /// 网址里的参数都是文字,所以数字写成文字也认
    fn count(&mut self, k: &str, max: i64) -> Res<Option<i64>> {
        let n = self.some(k, "整数", |v| v.as_i64().or_else(|| v.as_str()?.parse().ok()))?;
        match n {
            Some(n) if !(0..=max).contains(&n) => bad(format!("{k} 应该在 0 到 {max} 之间")),
            n => Ok(n),
        }
    }

    fn day(&mut self, k: &str) -> Res<Option<Option<NaiveDate>>> {
        self.get(k, "日期，写成 2026-12-31 这样", |v| strict(v.as_str()?, "%Y-%m-%d", NaiveDate::parse_from_str))
    }

    /// 都取完了;剩下的是不认识的
    fn done(self) -> Res<()> {
        match self.0.keys().next() {
            Some(k) => bad(format!("不认识参数 {k}")),
            None => Ok(()),
        }
    }
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(Into::into)
}
fn boolean(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| v.as_str()?.parse().ok())
}

fn brief(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 40 { s.chars().take(40).chain("…".chars()).collect() } else { s }
}

/// 按格式解析;写法要完全一样(`2026-1-5`、`9:00` 都不收,免得有歧义)
fn strict<T: std::fmt::Display>(s: &str, format: &str, parse: impl Fn(&str, &str) -> chrono::ParseResult<T>) -> Option<T> {
    let t = parse(s, format).ok()?;
    (s.len() == if format == "%H:%M" { 5 } else { 10 }).then_some(t)
}

fn title(k: &str, s: &str) -> Res<String> {
    if s.chars().count() > plan::MAX_TITLE {
        return bad(format!("{k} 太长，最多 {} 个字", plan::MAX_TITLE));
    }
    plan::clean_title(s).map_or_else(|| bad(format!("{k} 不能是空的")), Ok)
}

fn note(s: String) -> Res<String> {
    if s.chars().count() > plan::MAX_NOTE { bad(format!("note 太长，最多 {} 个字", plan::MAX_NOTE)) } else { Ok(s) }
}

/// 头像:一个 emoji。空的 = 不用
fn emoji(s: Option<String>) -> Res<String> {
    let s = s.unwrap_or_default().trim().to_string();
    if s.is_empty() || (s.chars().count() <= 12 && !s.is_ascii() && !s.chars().any(char::is_alphabetic)) { Ok(s) } else { bad("emoji 应该是一个 emoji，比如 📚") }
}

const UNITS: [(&str, Unit); 6] =
    [("minute", Unit::Minute), ("hour", Unit::Hour), ("day", Unit::Day), ("week", Unit::Week), ("month", Unit::Month), ("year", Unit::Year)];

fn repeat(v: &Value) -> Option<Repeat> {
    let o = v.as_object()?;
    if o.keys().any(|k| !matches!(k.as_str(), "every" | "unit" | "text")) {
        return None;
    }
    let every = match o.get("every") {
        None => 1,
        Some(n) => u32::try_from(n.as_u64()?).ok().filter(|n| (1..=plan::time::MAX_EVERY).contains(n))?,
    };
    let unit = o.get("unit")?.as_str()?;
    UNITS.iter().find(|(n, _)| *n == unit).map(|(_, u)| Repeat::new(every, *u))
}

fn remind(v: &Value) -> Option<Vec<i64>> {
    v.as_array()?.iter().map(|n| n.as_i64().filter(|n| (0..=MAX_REMIND).contains(n))).collect()
}

/// 一次调用里看到的清单,和已经写了什么
struct Work<'a> {
    conn: &'a rusqlite::Connection,
    m: Model,
    at: At,
    applied: Applied,
}

/// 现在的时间,和没有钟点的任务几点提醒
#[derive(Clone, Copy)]
pub struct At {
    pub now: NaiveDateTime,
    pub ms: i64,
    pub all_day: NaiveTime,
}

impl Work<'_> {
    fn load(conn: &rusqlite::Connection, at: At) -> Res<Model> {
        Ok(Model::load(&store::rows(conn).map_err(|e| e.to_string())?, at.now, at.all_day))
    }

    /// 写进去,再按写好的样子重新读
    fn write(&mut self, edits: Vec<Edit>) -> Res<()> {
        let a = store::apply_local(self.conn, &edits, now_ms()).map_err(|e| e.to_string())?;
        self.applied.changed |= a.changed;
        self.applied.recorded |= a.recorded;
        if a.changed {
            self.m = Self::load(self.conn, self.at)?;
        }
        Ok(())
    }

    fn task(&self, id: &str) -> Res<&Task> {
        self.m.task(id).ok_or_else(|| Fail::Missing(format!("没有编号是 {id} 的任务")))
    }

    fn list(&self, id: &str) -> Res<&List> {
        if id == INBOX {
            return Err(Fail::Conflict(format!("{INBOX_NAME}是固定的，不能修改或删除")));
        }
        self.m.list(id).ok_or_else(|| Fail::Missing(format!("没有编号是 {id} 的清单")))
    }

    /// 清单的编号,或者名字(只有一个叫这个名字的才行)
    fn find_list(&self, s: &str) -> Res<String> {
        if s == INBOX || self.m.list(s).is_some() {
            return Ok(s.into());
        }
        let ids: Vec<&str> = self.m.lists.iter().filter(|l| l.name == s).map(|l| l.id.as_str()).chain((s == INBOX_NAME).then_some(INBOX)).collect();
        match ids[..] {
            [] => Err(Fail::Missing(format!("没有叫 {s} 的清单"))),
            [id] => Ok(id.into()),
            _ => Err(Fail::Conflict(format!("有 {} 个清单都叫 {s}，请用编号：{}", ids.len(), ids.join("、")))),
        }
    }

    fn find_folder(&self, s: &str) -> Res<String> {
        if self.m.folder(s).is_some() {
            return Ok(s.into());
        }
        let ids: Vec<&str> = self.m.folders.iter().filter(|f| f.name == s).map(|f| f.id.as_str()).collect();
        match ids[..] {
            [] => Err(Fail::Missing(format!("没有叫 {s} 的文件夹"))),
            [id] => Ok(id.into()),
            _ => Err(Fail::Conflict(format!("有 {} 个文件夹都叫 {s}，请用编号：{}", ids.len(), ids.join("、")))),
        }
    }

    fn list_json(&self, id: &str) -> Value {
        let l = self.m.list(id);
        let (done, open): (Vec<&Task>, Vec<&Task>) = self.m.tasks.iter().filter(|t| t.list == id).partition(|t| t.is_done());
        let folder = l.map(|l| &l.folder).filter(|f| !f.is_empty());
        json!({
            "id": id,
            "name": self.m.list_name(id),
            "emoji": l.map_or("", |l| &l.emoji),
            "folder": folder,
            "open": open.len(),
            "done": done.len(),
        })
    }

    fn task_json(&self, t: &Task, whole: bool) -> Value {
        let mut v = json!({
            "id": t.id,
            "title": t.title,
            "list": t.list,
            "list_name": self.m.list_name(&t.list),
            "due": t.due.map(plan::date_text),
            "time": t.time.map(|t| t.format("%H:%M").to_string()),
            "repeat": t.repeat.map(|r| {
                let unit = UNITS.iter().find(|(_, u)| *u == r.unit).map(|(n, _)| *n);
                json!({ "every": r.every, "unit": unit, "text": r.text() })
            }),
            "remind": t.remind,
            "star": t.star,
            "done": t.is_done(),
            "late": t.is_late(self.at.now),
            "ordered": t.ordered,
            "steps": t.steps.iter().map(|s| json!({ "id": s.id, "title": s.title, "done": s.done })).collect::<Vec<_>>(),
        });
        if whole {
            v["done_at"] = t.done.map(stamp).into();
            v["created_at"] = stamp(t.created).into();
        }
        if whole || t.note.chars().count() <= NOTE_START {
            v["note"] = t.note.as_str().into();
        } else {
            v["note_start"] = t.note.chars().take(NOTE_START).collect::<String>().into();
        }
        v
    }

    // ------------------------------------------------------------ 清单和文件夹

    fn lists(&self) -> Value {
        json!({
            "now": self.at.now.format("%Y-%m-%dT%H:%M").to_string(),
            "weekday": plan::view::weekday(self.at.now.date()),
            "folders": self.m.folders.iter().map(|f| json!({ "id": f.id, "name": f.name })).collect::<Vec<_>>(),
            "lists": std::iter::once(INBOX).chain(self.m.lists.iter().map(|l| l.id.as_str())).map(|id| self.list_json(id)).collect::<Vec<_>>(),
        })
    }

    fn create_list(&mut self, mut a: Args) -> Res {
        let name = a.need_title("name")?;
        let face = emoji(a.get("emoji", "文字", text)?.flatten())?;
        let folder = a.get("folder", "文字", text)?.flatten();
        a.done()?;
        let folder = folder.map_or(Ok(String::new()), |f| self.find_folder(&f))?;
        let id = new_id();
        self.write(self.m.add_list(&id, &name, &face, &folder, self.at.ms))?;
        Ok(self.list_json(&id))
    }

    fn update_list(&mut self, mut a: Args) -> Res {
        let id = a.need("id")?;
        let old = self.list(&id)?.clone();
        let name = a.title("name")?.unwrap_or(old.name);
        let face = a.get("emoji", "文字", text)?.map_or(Ok(old.emoji), emoji)?;
        let folder = a.get("folder", "文字", text)?;
        a.done()?;
        let folder = match folder {
            None => old.folder,
            Some(None) => String::new(),
            Some(Some(f)) => self.find_folder(&f)?,
        };
        self.write(self.m.change_list(&id, &name, &face, &folder))?;
        Ok(self.list_json(&id))
    }

    fn delete_list(&mut self, mut a: Args) -> Res {
        let id = a.need("id")?;
        a.done()?;
        let name = self.list(&id)?.name.clone();
        let tasks = self.m.tasks.iter().filter(|t| t.list == id).count();
        self.write(self.m.delete_list(&id))?;
        Ok(json!({ "deleted": id, "name": name, "tasks_deleted": tasks }))
    }

    fn folder_json(&self, id: &str) -> Value {
        json!({ "id": id, "name": self.m.folder(id).map(|f| &f.name) })
    }

    fn create_folder(&mut self, mut a: Args) -> Res {
        let name = a.need_title("name")?;
        a.done()?;
        let id = new_id();
        self.write(self.m.add_folder(&id, &name, self.at.ms))?;
        Ok(self.folder_json(&id))
    }

    fn folder(&self, id: &str) -> Res<String> {
        self.m.folder(id).map(|f| f.name.clone()).ok_or_else(|| Fail::Missing(format!("没有编号是 {id} 的文件夹")))
    }

    fn update_folder(&mut self, mut a: Args) -> Res {
        let id = a.need("id")?;
        self.folder(&id)?;
        let name = a.need_title("name")?;
        a.done()?;
        self.write(Model::rename_folder(&id, &name))?;
        Ok(self.folder_json(&id))
    }

    fn delete_folder(&mut self, mut a: Args) -> Res {
        let id = a.need("id")?;
        a.done()?;
        let name = self.folder(&id)?;
        self.write(Model::delete_folder(&id))?;
        Ok(json!({ "deleted": id, "name": name }))
    }

    // ------------------------------------------------------------ 任务

    fn find_tasks(&self, mut a: Args, index: &Index) -> Res {
        let q = a.some("q", "文字", text)?.filter(|q| !q.trim().is_empty());
        let list = a.some("list", "文字", text)?.map(|l| self.find_list(&l)).transpose()?;
        let (from, to) = (a.day("due_from")?.flatten(), a.day("due_to")?.flatten());
        let star = a.flag("star")?;
        // 默认只要没完成的
        let done = a.some("done", " true、false 或 any", |v| if v == "any" { Some(None) } else { boolean(v).map(Some) })?.unwrap_or(Some(false));
        let limit = a.count("limit", MAX_LIMIT)?.unwrap_or(100) as usize;
        let offset = a.count("offset", i64::from(u32::MAX))?.unwrap_or(0) as usize;
        a.done()?;
        let fits = |t: &Task| {
            list.as_ref().is_none_or(|l| t.list == *l)
                && star.is_none_or(|s| t.star == s)
                && done.is_none_or(|d| t.is_done() == d)
                && from.is_none_or(|d| t.due.is_some_and(|x| x >= d))
                && to.is_none_or(|d| t.due.is_some_and(|x| x <= d))
        };
        let mut found: Vec<(&Task, bool)> = match &q {
            Some(q) => {
                let r = index.search(&self.m, q, self.at.now.date(), None);
                let ids = r.sure.iter().map(|f| (&f.id, true)).chain(r.maybe.iter().map(|f| (&f.id, false)));
                ids.filter_map(|(id, sure)| Some((self.m.task(id)?, sure))).collect()
            }
            None => self.m.tasks.iter().map(|t| (t, true)).collect(),
        };
        found.retain(|(t, _)| fits(t));
        if q.is_none() && (from.is_some() || to.is_some()) {
            // 当天没有钟点的排在有钟点的前面
            found.sort_by_key(|(t, _)| (t.due, t.time));
        }
        let page: Vec<Value> = found
            .iter()
            .skip(offset)
            .take(limit)
            .map(|(t, sure)| {
                let mut v = self.task_json(t, false);
                if !sure {
                    v["match"] = "maybe".into();
                }
                v
            })
            .collect();
        Ok(json!({ "total": found.len(), "offset": offset, "today": plan::date_text(self.at.now.date()), "tasks": page }))
    }

    /// 参数里的时间安排,在 `old` 上改;没有提到时间时返回 `None`
    fn when(&self, a: &mut Args, old: When) -> Res<Option<When>> {
        let due = a.day("due")?;
        let time = a.get("time", "钟点，写成 09:30 这样", |v| strict(v.as_str()?, "%H:%M", NaiveTime::parse_from_str))?;
        let rep = a.get("repeat", "重复的间隔，写成 {\"every\": 2, \"unit\": \"week\"} 这样，unit 是 minute、hour、day、week、month 或 year，every 是 1 到 999", repeat)?;
        let ahead = a.get("remind", &format!("提前几分钟提醒的数组，比如 [0, 30]，每个在 0 到 {MAX_REMIND} 之间"), remind)?;
        if due.is_none() && time.is_none() && rep.is_none() && ahead.is_none() {
            return Ok(None);
        }
        if due == Some(None) {
            if time.flatten().is_some() || rep.flatten().is_some() || ahead.flatten().is_some_and(|v| !v.is_empty()) {
                return bad("去掉日期（due 是 null）时，不能同时设置 time、repeat 或 remind");
            }
            return Ok(Some(When::none()));
        }
        let mut w = old;
        w.due = due.flatten().or(w.due);
        w.time = time.unwrap_or(w.time);
        w.repeat = rep.unwrap_or(w.repeat);
        w.remind = ahead.map_or(w.remind, Option::unwrap_or_default);
        Ok(Some(w.tidy(self.at.now)))
    }

    fn create_task(&mut self, mut a: Args) -> Res {
        let title_ = a.need_title("title")?;
        let list = a.some("list", "文字", text)?.map_or(Ok(INBOX.into()), |l| self.find_list(&l))?;
        let note_ = note(a.get("note", "文字", text)?.flatten().unwrap_or_default())?;
        let when = self.when(&mut a, When::none())?.unwrap_or_default();
        let star = a.flag("star")?.unwrap_or(false);
        let ordered = a.flag("ordered")?.unwrap_or(false);
        let steps = a.some("steps", "子任务标题的数组，比如 [\"买票\", \"订酒店\"]", |v| v.as_array()?.iter().map(text).collect::<Option<Vec<_>>>())?.unwrap_or_default();
        a.done()?;
        if steps.len() > MAX_STEPS {
            return bad(format!("子任务太多，一次最多 {MAX_STEPS} 个"));
        }
        let steps: Vec<String> = steps.iter().map(|s| title("steps", s)).collect::<Res<_>>()?;
        let id = new_id();
        self.write(self.m.add_task(&id, &Draft { title: title_, list, due: when.due, star }, self.at.ms))?;
        let mut rest = Vec::new();
        if !note_.is_empty() {
            rest.extend(Model::set_note(&id, &note_));
        }
        if ordered {
            rest.extend(Model::set_ordered(&id, true));
        }
        if when != (When { due: when.due, ..When::none() }) {
            rest.extend(self.m.set_when(&id, when, self.at.now));
        }
        self.write(rest)?;
        for s in steps {
            self.write(self.m.add_step(&new_id(), &id, &s, self.at.ms))?;
        }
        Ok(self.task_json(self.task(&id)?, true))
    }

    fn update_task(&mut self, mut a: Args) -> Res {
        let id = a.need("id")?;
        let old = self.task(&id)?.clone();
        let title_ = a.title("title")?;
        let note_ = a.get("note", "文字", text)?.map(|n| note(n.unwrap_or_default())).transpose()?;
        let list = a.some("list", "文字", text)?.map(|l| self.find_list(&l)).transpose()?;
        let when = self.when(&mut a, When::of(&old))?.filter(|w| *w != When::of(&old).tidy(self.at.now));
        let (star, ordered, done) = (a.flag("star")?, a.flag("ordered")?, a.flag("done")?);
        a.done()?;
        let mut edits = Vec::new();
        edits.extend(title_.map(|t| Model::set_title(&id, &t)).into_iter().flatten());
        edits.extend(note_.map(|n| Model::set_note(&id, &n)).into_iter().flatten());
        edits.extend(list.map(|l| Model::set_list(&id, &l)).into_iter().flatten());
        edits.extend(star.map(|s| Model::set_star(&id, s)).into_iter().flatten());
        edits.extend(ordered.map(|o| Model::set_ordered(&id, o)).into_iter().flatten());
        if let Some(w) = when {
            edits.extend(self.m.set_when(&id, w, self.at.now));
        }
        self.write(edits)?;
        // 改了时间以后再算完成的是哪一次
        if let Some(d) = done.filter(|d| self.m.task(&id).is_some_and(|t| t.is_done() != *d)) {
            self.write(self.m.set_done(&id, d, self.at.ms))?;
        }
        Ok(self.task_json(self.task(&id)?, true))
    }

    fn delete_task(&mut self, mut a: Args) -> Res {
        let id = a.need("id")?;
        a.done()?;
        let title = self.task(&id)?.title.clone();
        self.write(Model::delete_task(&id))?;
        Ok(json!({ "deleted": id, "title": title }))
    }

    // ------------------------------------------------------------ 子任务

    fn add_step(&mut self, mut a: Args) -> Res {
        let task = a.need("task")?;
        let title = a.need_title("title")?;
        a.done()?;
        if self.task(&task)?.steps.len() >= MAX_STEPS {
            return Err(Fail::Conflict(format!("子任务太多，最多 {MAX_STEPS} 个")));
        }
        self.write(self.m.add_step(&new_id(), &task, &title, self.at.ms))?;
        Ok(self.task_json(self.task(&task)?, true))
    }

    /// 子任务所在的任务的编号
    fn step(&self, id: &str) -> Res<String> {
        let t = self.m.tasks.iter().find(|t| t.steps.iter().any(|s| s.id == id));
        t.map(|t| t.id.clone()).ok_or_else(|| Fail::Missing(format!("没有编号是 {id} 的子任务")))
    }

    fn update_step(&mut self, mut a: Args) -> Res {
        let id = a.need("id")?;
        let task = self.step(&id)?;
        let (title, done) = (a.title("title")?, a.flag("done")?);
        a.done()?;
        if let Some(b) = self.task(&task)?.blocked_by(&id).filter(|_| done == Some(true)) {
            return Err(Fail::Conflict(format!("这个任务的子任务要按顺序完成，先完成「{}」（{}）", b.title, b.id)));
        }
        let mut edits: Vec<Edit> = title.map(|t| Model::set_step_title(&id, &t)).into_iter().flatten().collect();
        edits.extend(done.map(|d| self.m.set_step_done(&task, &id, d)).into_iter().flatten());
        self.write(edits)?;
        Ok(self.task_json(self.task(&task)?, true))
    }

    fn delete_step(&mut self, mut a: Args) -> Res {
        let id = a.need("id")?;
        a.done()?;
        let task = self.step(&id)?;
        self.write(Model::delete_step(&id))?;
        Ok(self.task_json(self.task(&task)?, true))
    }

    // ------------------------------------------------------------ 恢复

    /// 恢复删掉的东西。清单连同和它一起删掉的任务;更早单独删掉的任务不动
    fn restore(&mut self, mut a: Args) -> Res {
        let id = a.need("id")?;
        a.done()?;
        let rows = store::rows(self.conn).map_err(|e| e.to_string())?;
        let gone: Vec<&store::Row> = rows.iter().filter(|r| r.field == "deleted" && r.value == Value::Bool(true)).collect();
        let Some(it) = gone.iter().find(|r| r.id == id) else {
            return Err(Fail::Missing(format!("没有删掉过编号是 {id} 的东西")));
        };
        let back = |kind: &str, id: &str| Edit { kind: kind.into(), id: id.into(), fields: [("deleted".to_string(), Value::Bool(false))].into() };
        let mut edits = vec![back(&it.kind, &id)];
        if it.kind == "list" {
            let inside = |t: &str| rows.iter().any(|r| r.kind == "task" && r.id == t && r.field == "list" && r.value == id.as_str());
            edits.extend(gone.iter().filter(|r| r.kind == "task" && r.st > it.st && inside(&r.id)).map(|r| back("task", &r.id)));
        }
        let (kind, n) = (it.kind.clone(), edits.len() - 1);
        self.write(edits)?;
        Ok(match kind.as_str() {
            "list" => json!({ "kind": kind, "list": self.list_json(&id), "tasks_restored": n }),
            "task" => json!({ "kind": kind, "task": self.task(&id).map(|t| self.task_json(t, true)).ok() }),
            _ => json!({ "kind": kind, "id": id }),
        })
    }
}

/// 毫秒时间戳 → `2026-12-31T09:30`(本机时间)
fn stamp(ms: i64) -> String {
    plan::time::local(ms).format("%Y-%m-%dT%H:%M").to_string()
}

/// 做一件事,返回结果和写了什么。`index` 是搜索用的,内容要和数据库里的一致
pub fn call(db: &Db, at: At, index: &Index, name: &str, args: Value) -> Result<(Value, Applied), Fail> {
    let args = match args {
        Value::Object(m) => Args(m),
        Value::Null => Args(Map::new()),
        _ => return bad("参数应该是一个 JSON 对象"),
    };
    db.attempt(|conn| {
        let mut w = Work { m: Work::load(conn, at)?, conn, at, applied: Applied::default() };
        let v = match name {
            "list_lists" => args.done().map(|_| w.lists())?,
            "get_list" => {
                let mut args = args;
                let id = args.need("id")?;
                args.done()?;
                let id = w.find_list(&id)?;
                w.list_json(&id)
            }
            "create_list" => w.create_list(args)?,
            "update_list" => w.update_list(args)?,
            "delete_list" => w.delete_list(args)?,
            "create_folder" => w.create_folder(args)?,
            "update_folder" => w.update_folder(args)?,
            "delete_folder" => w.delete_folder(args)?,
            "find_tasks" => w.find_tasks(args, index)?,
            "get_task" => {
                let mut args = args;
                let id = args.need("id")?;
                args.done()?;
                w.task_json(w.task(&id)?, true)
            }
            "create_task" => w.create_task(args)?,
            "update_task" => w.update_task(args)?,
            "delete_task" => w.delete_task(args)?,
            "add_step" => w.add_step(args)?,
            "update_step" => w.update_step(args)?,
            "delete_step" => w.delete_step(args)?,
            "restore" => w.restore(args)?,
            _ => return Err(Fail::Missing(format!("没有叫 {name} 的操作"))),
        };
        Ok((v, w.applied))
    })
}
