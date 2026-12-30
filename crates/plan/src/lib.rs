//! 清单的数据模型,不依赖界面。
//!
//! 数据库里是一张按字段存的表(见 `sync::store`)。[`Model::load`] 把它读成文件夹、清单、任务、子任务;
//! 各种操作([`Model::add_task`] 等)不改内存,只算出要写的 [`Edit`],写进数据库后重新读 ——
//! 本机的改动和同步收到的改动走同一条路。
//!
//! 删除是 `deleted = true`,所以撤销就是再写一次 `false`。

pub mod order;
pub mod time;
pub mod view;

use std::collections::HashMap;

use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use serde_json::{Value, json};
use sync::store::{Edit, Row};

use crate::time::{Alert, Repeat, When, minute};

/// 收集箱:固定的编号,不存数据库,不能改名、删除
pub const INBOX: &str = "inbox";
pub const INBOX_NAME: &str = "收集箱";

/// 标题、清单名最多几个字符(界面限制;数据库的上限更大)
pub const MAX_TITLE: usize = 1_000;
pub const MAX_NOTE: usize = 20_000;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct List {
    pub id: String,
    pub name: String,
    /// 头像;空的用默认图标
    pub emoji: String,
    /// 所在的文件夹;空的在最外层
    pub folder: String,
    pub ord: String,
    pub created: i64,
}

/// 文件夹:只装清单,不能套文件夹
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub ord: String,
    pub created: i64,
}

/// 侧栏最外层的一项
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node<'a> {
    List(&'a List),
    Folder(&'a Folder, Vec<&'a List>),
}

/// 侧栏里能拖动的东西
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    List,
    Folder,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::List => "list",
            Kind::Folder => "folder",
        }
    }
}

/// 拖放的落点
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Spot {
    /// 某一项的前面或后面
    Beside { kind: Kind, id: String, after: bool },
    /// 文件夹里的最后;空的是最外层的最后
    Into(String),
}

/// 子任务
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Step {
    pub id: String,
    pub task: String,
    pub title: String,
    pub done: bool,
    pub ord: String,
    pub created: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Task {
    pub id: String,
    /// 所在的清单;清单已不在时是 [`INBOX`]
    pub list: String,
    pub title: String,
    pub note: String,
    pub due: Option<NaiveDate>,
    /// 准确时间,有日期才有
    pub time: Option<NaiveTime>,
    pub repeat: Option<Repeat>,
    /// 提前几分钟提醒,从小到大;空的不提醒
    pub remind: Vec<i64>,
    /// 到这个时间为止的提醒都处理过了
    pub ack: Option<NaiveDateTime>,
    /// 推迟到什么时候再提醒
    pub snooze: Option<NaiveDateTime>,
    pub star: bool,
    /// 完成的时间(毫秒);`None` = 没完成
    pub done: Option<i64>,
    pub created: i64,
    pub ord: String,
    /// 子任务要从上到下一个一个完成
    pub ordered: bool,
    pub steps: Vec<Step>,
}

impl Task {
    pub fn is_done(&self) -> bool {
        self.done.is_some()
    }
    /// (完成的步骤, 全部步骤)
    pub fn progress(&self) -> (usize, usize) {
        (self.steps.iter().filter(|s| s.done).count(), self.steps.len())
    }
    /// 按顺序完成时,挡在子任务 `id` 前面的那个
    pub fn blocked_by(&self, id: &str) -> Option<&Step> {
        self.steps.iter().take_while(|s| s.id != id).find(|s| self.ordered && !s.done)
    }
}

/// 新任务的内容
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub list: String,
    pub due: Option<NaiveDate>,
    pub star: bool,
}

/// 没删除的清单和任务,都已排好序
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Model {
    pub folders: Vec<Folder>,
    /// 不含收集箱;按侧栏里从上到下的顺序(文件夹里的接在文件夹的位置)
    pub lists: Vec<List>,
    pub tasks: Vec<Task>,
}

fn edit(kind: &str, id: &str, fields: Value) -> Edit {
    let Value::Object(m) = fields else { unreachable!("总是对象") };
    Edit { kind: kind.into(), id: id.into(), fields: m.into_iter().collect() }
}

pub fn date_text(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn opt(s: Option<String>) -> Value {
    s.map_or(Value::Null, Value::String)
}

/// 去掉首尾空白,换行换成空格,限制长度;空的返回 `None`
pub fn clean_title(s: &str) -> Option<String> {
    let s: String = s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_TITLE).collect();
    (!s.is_empty()).then_some(s)
}

type Obj<'a> = HashMap<&'a str, &'a Value>;

fn text(o: &Obj, k: &str) -> String {
    o.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string()
}
fn int(o: &Obj, k: &str) -> Option<i64> {
    o.get(k).and_then(|v| v.as_i64())
}
fn flag(o: &Obj, k: &str) -> bool {
    o.get(k).and_then(|v| v.as_bool()).unwrap_or(false)
}

fn by_ord<T>(v: &mut [T], key: impl Fn(&T) -> (&str, i64, &str)) {
    v.sort_by(|a, b| key(a).cmp(&key(b)));
}

impl Model {
    /// `now`、`all_day`(没有准确时间的任务几点提醒)用来推算循环的任务现在是哪一次
    pub fn load(rows: &[Row], now: NaiveDateTime, all_day: NaiveTime) -> Model {
        let mut objs: HashMap<(&str, &str), Obj> = HashMap::new();
        for r in rows {
            objs.entry((&r.kind, &r.id)).or_default().insert(&r.field, &r.value);
        }
        let mut m = Model::default();
        // 子任务,和它的完成状态属于循环里的哪一次
        let mut steps: HashMap<String, Vec<(Step, String)>> = HashMap::new();
        for ((kind, id), o) in &objs {
            if flag(o, "deleted") {
                continue;
            }
            let id = id.to_string();
            let (ord, created) = (text(o, "ord"), int(o, "created").unwrap_or(0));
            match *kind {
                // 只有名字的字段先到、别的还没到时也能显示;连名字都没有的(比如只收到了删除的撤销)不显示
                "list" if o.contains_key("name") => {
                    m.lists.push(List { id, name: text(o, "name"), emoji: text(o, "emoji"), folder: text(o, "folder"), ord, created });
                }
                "folder" if o.contains_key("name") => m.folders.push(Folder { id, name: text(o, "name"), ord, created }),
                "task" if o.contains_key("title") => {
                    let due = NaiveDate::parse_from_str(&text(o, "due"), "%Y-%m-%d").ok();
                    let mut t = Task {
                        id,
                        list: text(o, "list"),
                        title: text(o, "title"),
                        note: text(o, "note"),
                        due,
                        // 日期可能单独被别的电脑去掉:没有日期时其余的都不算数
                        time: due.and(time::parse_time(&text(o, "time"))),
                        repeat: due.and(Repeat::parse(&text(o, "repeat"))),
                        remind: due.map(|_| time::parse_remind(&text(o, "remind"))).unwrap_or_default(),
                        ack: time::parse_stamp(&text(o, "ack")),
                        snooze: due.and(time::parse_stamp(&text(o, "snooze"))),
                        star: flag(o, "star"),
                        done: int(o, "done"),
                        created,
                        ord,
                        ordered: flag(o, "ordered"),
                        steps: Vec::new(),
                    };
                    time::settle(&mut t, now, all_day);
                    m.tasks.push(t);
                }
                "step" if o.contains_key("title") => {
                    let task = text(o, "task");
                    let s = Step { id, task: task.clone(), title: text(o, "title"), done: flag(o, "done"), ord, created };
                    steps.entry(task).or_default().push((s, text(o, "turn")));
                }
                _ => {}
            }
        }
        by_ord(&mut m.folders, |f| (&f.ord, f.created, &f.id));
        by_ord(&mut m.lists, |l| (&l.ord, l.created, &l.id));
        for l in &mut m.lists {
            // 文件夹删掉后,里面的清单回到最外层
            if !m.folders.iter().any(|f| f.id == l.folder) {
                l.folder.clear();
            }
        }
        let shown: Vec<List> = m.tree().into_iter().flat_map(|n| match n {
            Node::List(l) => vec![l.clone()],
            Node::Folder(_, v) => v.into_iter().cloned().collect(),
        }).collect();
        m.lists = shown;
        for t in &mut m.tasks {
            if !m.lists.iter().any(|l| l.id == t.list) {
                t.list = INBOX.into();
            }
            if let Some(s) = steps.remove(&t.id) {
                let turn = t.turn();
                t.steps = s.into_iter().map(|(s, of)| Step { done: s.done && turn.as_ref().is_none_or(|t| *t == of), ..s }).collect();
                by_ord(&mut t.steps, |s| (&s.ord, s.created, &s.id));
            }
        }
        // 同一位置(两台电脑同时加的)按新建时间,新的在上
        m.tasks.sort_by(|a, b| a.ord.cmp(&b.ord).then(b.created.cmp(&a.created)).then(a.id.cmp(&b.id)));
        m
    }

    /// 时间往前走了:循环的任务换到新的一次。返回有没有变
    pub fn settle(&mut self, now: NaiveDateTime, all_day: NaiveTime) -> bool {
        // 每个都要推,不能碰到一个变了的就停
        self.tasks.iter_mut().filter_map(|t| time::settle(t, now, all_day).then_some(())).count() > 0
    }

    /// 现在该弹出的提醒,早的在前
    pub fn alerts(&self, now: NaiveDateTime, all_day: NaiveTime) -> Vec<Alert> {
        let mut v: Vec<Alert> = self.tasks.iter().filter_map(|t| time::alert(t, now, all_day)).collect();
        v.sort_by(|a, b| (a.fired, &a.task).cmp(&(b.fired, &b.task)));
        v
    }

    pub fn task(&self, id: &str) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn list(&self, id: &str) -> Option<&List> {
        self.lists.iter().find(|l| l.id == id)
    }

    pub fn list_name(&self, id: &str) -> &str {
        self.list(id).map_or(INBOX_NAME, |l| &l.name)
    }

    pub fn folder(&self, id: &str) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    /// 清单的头像和名字
    pub fn list_label(&self, id: &str) -> String {
        match self.list(id) {
            Some(l) if !l.emoji.is_empty() => format!("{} {}", l.emoji, l.name),
            _ => self.list_name(id).to_string(),
        }
    }

    // ------------------------------------------------------------ 清单和文件夹

    /// 侧栏的结构:最外层的清单和文件夹排在一起
    pub fn tree(&self) -> Vec<Node<'_>> {
        let mut v: Vec<((&str, i64, &str), Node)> =
            self.lists.iter().filter(|l| l.folder.is_empty()).map(|l| ((l.ord.as_str(), l.created, l.id.as_str()), Node::List(l))).collect();
        v.extend(self.folders.iter().map(|f| {
            let inside = self.lists.iter().filter(|l| l.folder == f.id).collect();
            ((f.ord.as_str(), f.created, f.id.as_str()), Node::Folder(f, inside))
        }));
        v.sort_by_key(|(k, _)| *k);
        v.into_iter().map(|(_, n)| n).collect()
    }

    /// 同一层的各项:(种类, 编号, 位置)
    fn level(&self, folder: &str) -> Vec<(Kind, &str, &str)> {
        if folder.is_empty() {
            self.tree()
                .into_iter()
                .map(|n| match n {
                    Node::List(l) => (Kind::List, l.id.as_str(), l.ord.as_str()),
                    Node::Folder(f, _) => (Kind::Folder, f.id.as_str(), f.ord.as_str()),
                })
                .collect()
        } else {
            self.lists.iter().filter(|l| l.folder == folder).map(|l| (Kind::List, l.id.as_str(), l.ord.as_str())).collect()
        }
    }

    pub fn add_list(&self, id: &str, name: &str, emoji: &str, folder: &str, now: i64) -> Vec<Edit> {
        let ord = order::between(self.level(folder).last().map(|x| x.2), None);
        vec![edit("list", id, json!({ "name": name, "emoji": emoji, "folder": folder, "ord": ord, "created": now }))]
    }

    /// 改名字、头像、所在的文件夹
    pub fn change_list(&self, id: &str, name: &str, emoji: &str, folder: &str) -> Vec<Edit> {
        let mut out = vec![edit("list", id, json!({ "name": name, "emoji": emoji }))];
        if self.list(id).is_some_and(|l| l.folder != folder) {
            out.extend(self.place(Kind::List, id, &Spot::Into(folder.into())));
        }
        out
    }

    pub fn add_folder(&self, id: &str, name: &str, now: i64) -> Vec<Edit> {
        let ord = order::between(self.level("").last().map(|x| x.2), None);
        vec![edit("folder", id, json!({ "name": name, "ord": ord, "created": now }))]
    }

    pub fn rename_folder(id: &str, name: &str) -> Vec<Edit> {
        vec![edit("folder", id, json!({ "name": name }))]
    }

    /// 只删文件夹,里面的清单回到最外层;撤销后又回到文件夹里
    pub fn delete_folder(id: &str) -> Vec<Edit> {
        vec![edit("folder", id, json!({ "deleted": true }))]
    }

    /// 把清单或文件夹放到 `to`
    pub fn place(&self, kind: Kind, id: &str, to: &Spot) -> Vec<Edit> {
        let (folder, beside) = match to {
            Spot::Into(f) => (f.as_str(), None),
            Spot::Beside { kind, id, after } => {
                let folder = if *kind == Kind::List { self.list(id).map_or("", |l| &l.folder) } else { "" };
                (folder, Some((*kind, id.as_str(), *after)))
            }
        };
        // 文件夹不能放进文件夹:落在里面的清单上时,放到那个文件夹旁边
        let (folder, beside) = match beside {
            Some((_, _, after)) if kind == Kind::Folder && !folder.is_empty() => ("", Some((Kind::Folder, folder, after))),
            _ if kind == Kind::Folder => ("", beside),
            b => (folder, b),
        };
        if beside.is_some_and(|(k, i, _)| (k, i) == (kind, id)) {
            return Vec::new();
        }
        let old = self.level(folder);
        let mut now: Vec<(Kind, &str, &str)> = old.iter().copied().filter(|x| (x.0, x.1) != (kind, id)).collect();
        let at = match beside {
            Some((k, i, after)) => now.iter().position(|x| (x.0, x.1) == (k, i)).map_or(now.len(), |p| p + usize::from(after)),
            None => now.len(),
        };
        now.insert(at, (kind, id, ""));
        let moved = kind == Kind::List && self.list(id).is_some_and(|l| l.folder != folder);
        if !moved && old.iter().map(|x| x.1).eq(now.iter().map(|x| x.1)) {
            return Vec::new();
        }
        let mut out: Vec<Edit> = arrange(&now.iter().map(|x| (x.0.name(), x.1, x.2)).collect::<Vec<_>>(), at);
        if moved {
            out.push(edit("list", id, json!({ "folder": folder })));
        }
        out
    }

    /// 删除清单和里面的任务(含已完成的)
    pub fn delete_list(&self, id: &str) -> Vec<Edit> {
        let mut out = vec![edit("list", id, json!({ "deleted": true }))];
        out.extend(self.tasks.iter().filter(|t| t.list == id).map(|t| edit("task", &t.id, json!({ "deleted": true }))));
        out
    }

    // ------------------------------------------------------------ 任务

    /// 新任务放在所在清单的最上面
    pub fn add_task(&self, id: &str, d: &Draft, now: i64) -> Vec<Edit> {
        let ord = order::between(None, self.tasks.first().map(|t| t.ord.as_str()));
        vec![edit(
            "task",
            id,
            json!({ "title": d.title, "list": d.list, "due": opt(d.due.map(date_text)), "star": d.star, "ord": ord, "created": now }),
        )]
    }

    pub fn set_title(id: &str, title: &str) -> Vec<Edit> {
        vec![edit("task", id, json!({ "title": title }))]
    }

    pub fn set_note(id: &str, note: &str) -> Vec<Edit> {
        let note: String = note.chars().take(MAX_NOTE).collect();
        vec![edit("task", id, json!({ "note": note }))]
    }

    /// 改时间、循环、提醒。`now` 之前的提醒当作处理过,不会一设好就弹出来
    pub fn set_when(&self, id: &str, w: When, now: NaiveDateTime) -> Vec<Edit> {
        let Some(t) = self.task(id) else { return Vec::new() };
        let mut w = w.tidy(now);
        // 日期和间隔都没动:原定的是几号也不动(每月 31 日的,2 月里显示的是 28 日)
        if w.due == t.due && w.repeat.zip(t.repeat).is_some_and(|(a, b)| a.same(&b)) {
            w.repeat = t.repeat;
        }
        let turn = w.repeat.and(w.due).map(|d| time::turn_of(d, w.time));
        let mut out = vec![edit(
            "task",
            id,
            json!({
                "due": opt(w.due.map(date_text)),
                "time": opt(w.time.map(|t| t.format("%H:%M").to_string())),
                "repeat": opt(w.repeat.map(|r| r.code())),
                "remind": time::remind_code(&w.remind),
                "ack": time::stamp(minute(now)),
                "snooze": Value::Null,
                // 数据库里可能还是上一次的状态:按现在显示的写
                "done": t.done,
            }),
        )];
        out.extend(t.steps.iter().map(|s| edit("step", &s.id, json!({ "done": s.done, "turn": turn }))));
        out
    }

    /// 只改日期;去掉日期时钟点、循环、提醒也去掉
    pub fn set_day(&self, id: &str, day: Option<NaiveDate>, now: NaiveDateTime) -> Vec<Edit> {
        let Some(t) = self.task(id) else { return Vec::new() };
        let w = if day.is_some() { When { due: day, ..When::of(t) } } else { When::none() };
        self.set_when(id, w, now)
    }

    pub fn set_star(id: &str, star: bool) -> Vec<Edit> {
        vec![edit("task", id, json!({ "star": star }))]
    }

    /// 循环的任务同时记下完成的是哪一次
    pub fn set_done(&self, id: &str, done: bool, now: i64) -> Vec<Edit> {
        match self.task(id) {
            Some(t) if done => self.finish(id, t.at(NaiveTime::MIN), now),
            _ => vec![edit("task", id, json!({ "done": Value::Null }))],
        }
    }

    /// 完成时间是 `on` 的那一次(提醒可能提前很久,提的是后面的一次)
    pub fn finish(&self, id: &str, on: Option<NaiveDateTime>, now: i64) -> Vec<Edit> {
        let Some(t) = self.task(id) else { return Vec::new() };
        let mut e = edit("task", id, json!({ "done": now, "ack": time::stamp(minute(time::local(now))), "snooze": Value::Null }));
        if t.repeat.is_some() {
            e.fields.extend(turn_fields(t, on));
        }
        vec![e]
    }

    /// 循环的任务跳过一次(`None` = 当前这次),等下一次
    pub fn skip(&self, id: &str, on: Option<NaiveDateTime>, now: NaiveDateTime) -> Vec<Edit> {
        let Some((t, r)) = self.task(id).and_then(|t| Some((t, t.repeat?))) else { return Vec::new() };
        let Some(next) = on.or(t.at(NaiveTime::MIN)).and_then(|on| r.next(on)) else { return Vec::new() };
        let mut e = edit("task", id, json!({ "done": Value::Null, "ack": time::stamp(minute(now)), "snooze": Value::Null }));
        e.fields.extend(turn_fields(t, Some(next)));
        vec![e]
    }

    /// 提醒知道了,不推迟
    pub fn dismiss(id: &str, now: NaiveDateTime) -> Vec<Edit> {
        vec![edit("task", id, json!({ "ack": time::stamp(minute(now)), "snooze": Value::Null }))]
    }

    pub fn snooze(id: &str, now: NaiveDateTime, until: NaiveDateTime) -> Vec<Edit> {
        vec![edit("task", id, json!({ "ack": time::stamp(minute(now)), "snooze": time::stamp(until) }))]
    }

    pub fn set_list(id: &str, list: &str) -> Vec<Edit> {
        vec![edit("task", id, json!({ "list": list }))]
    }

    pub fn delete_task(id: &str) -> Vec<Edit> {
        vec![edit("task", id, json!({ "deleted": true }))]
    }

    /// 把任务 `id` 移到 `target` 的位置;`shown` 是当前显示的顺序
    pub fn move_task(&self, shown: &[String], id: &str, target: &str) -> Vec<Edit> {
        let all: Vec<(&str, &str)> = shown.iter().filter_map(|i| self.task(i)).map(|t| (t.id.as_str(), t.ord.as_str())).collect();
        reorder("task", &all, id, target)
    }

    /// 撤销用:把任务的状态写回 `t` 的样子
    pub fn restore(t: &Task) -> Vec<Edit> {
        let turn = t.turn();
        let mut out = vec![edit(
            "task",
            &t.id,
            json!({
                "list": t.list,
                "due": opt(t.due.map(date_text)),
                "time": opt(t.time.map(|t| t.format("%H:%M").to_string())),
                "done": t.done,
                "snooze": opt(t.snooze.map(time::stamp)),
            }),
        )];
        out.extend(t.steps.iter().map(|s| edit("step", &s.id, json!({ "done": s.done, "turn": turn }))));
        out
    }

    // ------------------------------------------------------------ 子任务

    pub fn add_step(&self, id: &str, task: &str, title: &str, now: i64) -> Vec<Edit> {
        let last = self.task(task).and_then(|t| t.steps.last()).map(|s| s.ord.as_str());
        vec![edit("step", id, json!({ "task": task, "title": title, "ord": order::between(last, None), "created": now }))]
    }

    pub fn set_step_title(id: &str, title: &str) -> Vec<Edit> {
        vec![edit("step", id, json!({ "title": title }))]
    }

    /// 按顺序完成时,前面的没做完就不能勾
    pub fn set_step_done(&self, task: &str, id: &str, done: bool) -> Vec<Edit> {
        match self.task(task) {
            Some(t) if !done || t.blocked_by(id).is_none() => vec![edit("step", id, json!({ "done": done, "turn": t.turn() }))],
            _ => Vec::new(),
        }
    }

    pub fn set_ordered(task: &str, ordered: bool) -> Vec<Edit> {
        vec![edit("task", task, json!({ "ordered": ordered }))]
    }

    /// 把子任务 `id` 移到 `target` 的位置
    pub fn move_step(&self, task: &str, id: &str, target: &str) -> Vec<Edit> {
        let Some(t) = self.task(task) else { return Vec::new() };
        let all: Vec<(&str, &str)> = t.steps.iter().map(|s| (s.id.as_str(), s.ord.as_str())).collect();
        reorder("step", &all, id, target)
    }

    pub fn delete_step(id: &str) -> Vec<Edit> {
        vec![edit("step", id, json!({ "deleted": true }))]
    }
}

/// 撤销删除:把这些改动里的 `deleted: true` 改回 `false`
pub fn undelete(edits: &[Edit]) -> Vec<Edit> {
    edits.iter().filter(|e| e.fields.get("deleted") == Some(&Value::Bool(true))).map(|e| edit(&e.kind, &e.id, json!({ "deleted": false }))).collect()
}

/// 往下拖放在目标之后,往上拖放在目标之前(和看到的落点一致)
fn reorder(kind: &str, all: &[(&str, &str)], id: &str, target: &str) -> Vec<Edit> {
    let (Some(from), Some(to)) = (all.iter().position(|(i, _)| *i == id), all.iter().position(|(i, _)| *i == target)) else {
        return Vec::new();
    };
    if from == to {
        return Vec::new();
    }
    let mut ids: Vec<(&str, &str)> = all.to_vec();
    let item = ids.remove(from);
    ids.insert(to, item);
    arrange(&ids.iter().map(|(i, o)| (kind, *i, *o)).collect::<Vec<_>>(), to)
}

/// 各项(种类, 编号, 位置)已经排成想要的顺序,给刚放下的第 `at` 项定一个位置
fn arrange(all: &[(&str, &str, &str)], at: usize) -> Vec<Edit> {
    let before = at.checked_sub(1).map(|i| all[i].2);
    let after = all.get(at + 1).map(|x| x.2);
    // 两边的位置有先后:中间插一个
    if before.is_none_or(|b| after.is_none_or(|a| b < a)) {
        return vec![edit(all[at].0, all[at].1, json!({ "ord": order::between(before, after) }))];
    }
    // 两边一样(同时新建的):整个重排一遍
    let mut last: Option<String> = None;
    all.iter()
        .map(|(kind, id, _)| {
            let ord = order::between(last.as_deref(), None);
            last = Some(ord.clone());
            edit(kind, id, json!({ "ord": ord }))
        })
        .collect()
}

/// 循环里 `on` 这一次的日期和钟点
fn turn_fields(t: &Task, on: Option<NaiveDateTime>) -> Vec<(String, Value)> {
    let Some(on) = on else { return Vec::new() };
    let mut v = vec![("due".to_string(), Value::String(date_text(on.date())))];
    if t.time.is_some() {
        v.push(("time".into(), Value::String(on.format("%H:%M").to_string())));
    }
    v
}

#[cfg(test)]
pub(crate) mod testutil {
    use super::*;

    /// 不经数据库:直接把改动合成行
    pub struct Fake {
        pub rows: std::collections::BTreeMap<(String, String, String), Value>,
        pub now: NaiveDateTime,
    }

    impl Default for Fake {
        fn default() -> Self {
            Fake::at(NaiveDate::from_ymd_opt(2026, 12, 23).unwrap().and_hms_opt(12, 0, 0).unwrap())
        }
    }

    impl Fake {
        pub fn at(now: NaiveDateTime) -> Fake {
            Fake { rows: Default::default(), now }
        }
        pub fn put(&mut self, edits: Vec<Edit>) -> Model {
            for e in edits {
                for (f, v) in e.fields {
                    self.rows.insert((e.kind.clone(), e.id.clone(), f), v);
                }
            }
            self.model()
        }
        pub fn model(&self) -> Model {
            let rows: Vec<Row> = self
                .rows
                .iter()
                .map(|((k, i, f), v)| Row { kind: k.clone(), id: i.clone(), field: f.clone(), value: v.clone(), st: String::new() })
                .collect();
            Model::load(&rows, self.now, NaiveTime::from_hms_opt(9, 0, 0).unwrap())
        }
        pub fn task(&mut self, id: &str, d: Draft, now: i64) -> Model {
            let e = self.model().add_task(id, &d, now);
            self.put(e)
        }
    }

    pub fn draft(title: &str, list: &str) -> Draft {
        Draft { title: title.into(), list: list.into(), ..Draft::default() }
    }

    pub fn ids(m: &Model) -> Vec<String> {
        m.tasks.iter().map(|t| t.id.clone()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;

    #[test]
    fn titles() {
        assert_eq!(clean_title("  买 \n 牛奶 "), Some("买 牛奶".into()));
        assert_eq!(clean_title(" \t\r\n"), None);
        assert_eq!(clean_title(&"长".repeat(5000)).unwrap().chars().count(), MAX_TITLE);
    }

    #[test]
    fn tasks_and_lists() {
        let mut f = Fake::default();
        let e = f.model().add_list("l1", "工作", "💼", "", 1);
        f.put(e);
        let e = f.model().add_list("l2", "生活", "", "", 2);
        let m = f.put(e);
        assert_eq!(m.lists.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["工作", "生活"]);
        f.task("a", draft("A", "l1"), 10);
        f.task("b", draft("B", "l1"), 11);
        let m = f.task("c", draft("C", "没有这个清单"), 12);
        assert_eq!(ids(&m), ["c", "b", "a"], "新的在上");
        assert_eq!(m.task("c").unwrap().list, INBOX);

        let due = NaiveDate::from_ymd_opt(2026, 12, 27);
        let e = f.model().set_day("a", due, f.now);
        let m = f.put(e);
        f.put(m.set_done("a", true, 99));
        let m = f.put(Model::set_star("a", true));
        let t = m.task("a").unwrap();
        assert_eq!((t.due, t.done, t.star), (due, Some(99), true));
        let m = f.put(m.set_done("a", false, 100));
        assert_eq!(m.task("a").unwrap().done, None);

        // 删除清单带走里面的任务;撤销全部回来
        let del = m.delete_list("l1");
        let m = f.put(del.clone());
        assert_eq!(ids(&m), ["c"]);
        assert_eq!(m.lists.len(), 1);
        let m = f.put(undelete(&del));
        assert_eq!(ids(&m), ["c", "b", "a"]);
        assert_eq!(m.task("a").unwrap().list, "l1");
    }

    #[test]
    fn steps() {
        let mut f = Fake::default();
        f.task("a", draft("A", INBOX), 1);
        for i in 0..3 {
            let e = f.model().add_step(&format!("s{i}"), "a", &format!("第{i}步"), i);
            f.put(e);
        }
        let e = f.model().set_step_done("a", "s1", true);
        let m = f.put(e);
        let t = m.task("a").unwrap();
        assert_eq!(t.progress(), (1, 3));
        assert_eq!(t.steps.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["s0", "s1", "s2"]);
        let m = f.put(Model::delete_step("s0"));
        assert_eq!(m.task("a").unwrap().progress(), (1, 2));

        // 按顺序:前面的没做完,后面的勾不上;拖动能换顺序
        let e = f.model().add_step("s3", "a", "第3步", 9);
        f.put(e);
        f.put(Model::set_ordered("a", true));
        let e = f.model().move_step("a", "s2", "s1");
        let m = f.put(e);
        let t = m.task("a").unwrap();
        assert_eq!(t.steps.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["s2", "s1", "s3"]);
        assert_eq!(t.blocked_by("s3").unwrap().id, "s2");
        assert!(t.blocked_by("s2").is_none());
        assert!(m.set_step_done("a", "s3", true).is_empty());
        let m = f.put(m.set_step_done("a", "s2", true));
        let m = f.put(m.set_step_done("a", "s3", true));
        assert_eq!(m.task("a").unwrap().progress(), (3, 3));
    }

    /// 侧栏的样子:`工作 [文件夹: 甲 乙] 生活`
    fn shape(m: &Model) -> String {
        let one = |n: Node| match n {
            Node::List(l) => l.id.clone(),
            Node::Folder(f, v) => format!("{}[{}]", f.id, v.iter().map(|l| l.id.as_str()).collect::<Vec<_>>().join(" ")),
        };
        m.tree().into_iter().map(one).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn folders() {
        let mut f = Fake::default();
        for (i, id) in ["a", "b", "c"].iter().enumerate() {
            let e = f.model().add_list(id, id, "", "", i as i64);
            f.put(e);
        }
        for id in ["x", "y"] {
            let e = f.model().add_folder(id, id, 9);
            f.put(e);
        }
        let e = f.model().add_list("d", "d", "📚", "x", 10);
        let m = f.put(e);
        assert_eq!(shape(&m), "a b c x[d] y[]");
        assert_eq!(m.list_label("d"), "📚 d");
        let go = |f: &mut Fake, kind: Kind, id: &str, to: Spot| {
            let e = f.model().place(kind, id, &to);
            shape(&f.put(e))
        };
        let by = |kind: Kind, id: &str, after: bool| Spot::Beside { kind, id: id.into(), after };
        assert_eq!(go(&mut f, Kind::List, "a", Spot::Into("x".into())), "b c x[d a] y[]");
        assert_eq!(go(&mut f, Kind::List, "c", by(Kind::List, "d", false)), "b x[c d a] y[]");
        assert_eq!(go(&mut f, Kind::Folder, "y", by(Kind::List, "b", false)), "y[] b x[c d a]");
        assert_eq!(go(&mut f, Kind::List, "d", by(Kind::Folder, "y", true)), "y[] d b x[c a]");
        assert_eq!(go(&mut f, Kind::Folder, "y", by(Kind::List, "a", true)), "d b x[c a] y[]", "文件夹不能套文件夹");
        assert_eq!(go(&mut f, Kind::Folder, "y", Spot::Into("x".into())), "d b x[c a] y[]");
        assert_eq!(go(&mut f, Kind::List, "c", Spot::Into(String::new())), "d b x[a] y[] c");
        assert!(f.model().place(Kind::List, "c", &by(Kind::List, "c", true)).is_empty());
        assert!(f.model().place(Kind::List, "b", &by(Kind::List, "d", true)).is_empty(), "位置没变");
        // 各处列清单的顺序和侧栏一样
        assert_eq!(f.model().lists.iter().map(|l| l.id.as_str()).collect::<String>(), "dbac");
        // 删文件夹不删清单,撤销后回到里面
        let del = Model::delete_folder("x");
        assert_eq!(f.put(del.clone()).lists.len(), 4);
        assert_eq!(shape(&f.put(undelete(&del))), "d b x[a] y[] c");
        let e = f.model().change_list("b", "新名", "🎯", "y");
        assert_eq!(shape(&f.put(e)), "d x[a] y[b] c");
        // 位置相同的(两台电脑同时新建)也能插到中间
        let mut f = Fake::default();
        for id in ["a", "b", "c"] {
            f.put(vec![edit("list", id, json!({"name": id, "ord": "V", "created": 1}))]);
        }
        assert_eq!(go(&mut f, Kind::List, "c", by(Kind::List, "a", true)), "a c b");
    }

    #[test]
    fn drag_order() {
        let mut f = Fake::default();
        for (i, id) in ["d", "c", "b", "a"].iter().enumerate() {
            f.task(id, draft(id, INBOX), i as i64);
        }
        let shown = |m: &Model| ids(m);
        let m = f.model();
        assert_eq!(shown(&m), ["a", "b", "c", "d"]);
        let m = { let e = m.move_task(&shown(&m), "a", "c"); f.put(e) };
        assert_eq!(shown(&m), ["b", "c", "a", "d"]);
        let m = { let e = m.move_task(&shown(&m), "d", "b"); f.put(e) };
        assert_eq!(shown(&m), ["d", "b", "c", "a"]);
        assert!(m.move_task(&shown(&m), "d", "d").is_empty());
        assert!(m.move_task(&shown(&m), "x", "d").is_empty());

        // 位置完全相同的(两台电脑同时新建):拖动后仍是想要的顺序
        let mut f = Fake::default();
        for (i, id) in ["c", "b", "a"].iter().enumerate() {
            f.put(vec![edit("task", id, json!({"title": id, "ord": "V", "created": i}))]);
        }
        let m = f.model();
        assert_eq!(shown(&m), ["a", "b", "c"]);
        let m = { let e = m.move_task(&shown(&m), "a", "b"); f.put(e) };
        assert_eq!(shown(&m), ["b", "a", "c"]);
    }
}
