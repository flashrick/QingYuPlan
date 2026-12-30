//! 本机数据库:所有字段的当前值,加上同步要用的待上传操作和游标。
//!
//! 数据只有一张表 `fields`:(种类, 编号, 字段) → (值, 印记)。合并规则也只有一条:印记大的为准
//! ([`put`])。本机的改动和别的电脑的操作都走它,所以到达的先后、重复到达都不影响结果。
//!
//! 全部是 `rusqlite::Connection` 上的函数;调用方负责把一次调用放在一个事务里。

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::hlc;
use crate::op::{Entry, Fields, MAX_FIELDS, Op, Parsed, parse_line, to_line};

/// 程序认识的数据库版本(`PRAGMA user_version`)
pub const VERSION: i32 = 1;

const SCHEMA: &str = "
CREATE TABLE meta        (k TEXT PRIMARY KEY, v TEXT NOT NULL);
CREATE TABLE fields      (kind TEXT NOT NULL, id TEXT NOT NULL, field TEXT NOT NULL, value TEXT NOT NULL, st TEXT NOT NULL,
                          PRIMARY KEY (kind, id, field)) WITHOUT ROWID;
CREATE TABLE sync_outbox (seq INTEGER PRIMARY KEY, hlc INTEGER NOT NULL, body TEXT NOT NULL, chunk INTEGER);
CREATE TABLE sync_cursor (device TEXT PRIMARY KEY, seq INTEGER NOT NULL, chunk INTEGER NOT NULL, rev TEXT NOT NULL);
";

/// 准备好一个刚打开的数据库:全新的建表,版本比程序新或不是本程序的返回错误(不改动文件)。
pub fn prepare(conn: &Connection) -> Result<(), String> {
    let text = |e: rusqlite::Error| e.to_string();
    let version: i32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(text)?;
    let tables: i64 = conn.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0)).map_err(text)?;
    if version > VERSION {
        return Err(format!("数据库的版本（{version}）比程序认识的（{VERSION}）新，请更新轻语清单"));
    }
    if version == 0 && tables > 0 {
        return Err("这个文件不是轻语清单的数据库".into());
    }
    conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;").map_err(text)?;
    if version == 0 {
        let tx = conn.unchecked_transaction().map_err(text)?;
        tx.execute_batch(SCHEMA).map_err(text)?;
        tx.execute_batch(&format!("PRAGMA user_version = {VERSION};")).map_err(text)?;
        tx.commit().map_err(text)?;
    }
    Ok(())
}

pub fn meta_get(conn: &Connection, k: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT v FROM meta WHERE k = ?1", [k], |r| r.get(0)).optional()
}

pub fn meta_set(conn: &Connection, k: &str, v: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT INTO meta (k, v) VALUES (?1, ?2) ON CONFLICT(k) DO UPDATE SET v = excluded.v", [k, v])?;
    Ok(())
}

fn meta_del(conn: &Connection, k: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM meta WHERE k = ?1", [k])?;
    Ok(())
}

fn meta_u64(conn: &Connection, k: &str) -> rusqlite::Result<u64> {
    Ok(meta_get(conn, k)?.and_then(|v| v.parse().ok()).unwrap_or(0))
}

/// 同步的状态(`meta.sync_state`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// 从没连接过:本机改动只改数据、不记操作,首次连接时整份导入
    Never,
    Connected,
    /// 断开了但保留同步关系:改动照常记成操作
    Paused,
}

pub fn link(conn: &Connection) -> rusqlite::Result<Link> {
    Ok(match meta_get(conn, "sync_state")?.as_deref() {
        Some("connected") => Link::Connected,
        Some("paused") => Link::Paused,
        _ => Link::Never,
    })
}

pub fn set_link(conn: &Connection, l: Link) -> rusqlite::Result<()> {
    let v = match l {
        Link::Never => "never",
        Link::Connected => "connected",
        Link::Paused => "paused",
    };
    meta_set(conn, "sync_state", v)?;
    if l == Link::Paused {
        meta_set(conn, "sync_paused_ms", &hlc::ms_of(meta_u64(conn, "sync_hlc")?).to_string())?;
    }
    Ok(())
}

pub fn device(conn: &Connection) -> rusqlite::Result<String> {
    Ok(meta_get(conn, "sync_device")?.unwrap_or_default())
}

// ---------------------------------------------------------------- 字段

/// 一个字段的当前值
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub kind: String,
    pub id: String,
    pub field: String,
    pub value: Value,
    pub st: String,
}

/// 整份读出(按种类、编号、字段排序)
pub fn rows(conn: &Connection) -> rusqlite::Result<Vec<Row>> {
    let mut q = conn.prepare_cached("SELECT kind, id, field, value, st FROM fields ORDER BY kind, id, field")?;
    let rows = q.query_map([], |r| {
        let v: String = r.get(3)?;
        Ok(Row {
            kind: r.get(0)?,
            id: r.get(1)?,
            field: r.get(2)?,
            value: serde_json::from_str(&v).unwrap_or(Value::Null),
            st: r.get(4)?,
        })
    })?;
    rows.collect()
}

/// 唯一的合并规则:印记大的为准。返回值有没有变
fn put(conn: &Connection, kind: &str, id: &str, field: &str, value: &Value, st: &str) -> rusqlite::Result<bool> {
    let text = value.to_string();
    let old: Option<(String, String)> = conn
        .prepare_cached("SELECT value, st FROM fields WHERE kind = ?1 AND id = ?2 AND field = ?3")?
        .query_row([kind, id, field], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    if old.as_ref().is_some_and(|(_, o)| o.as_str() >= st) {
        return Ok(false);
    }
    conn.prepare_cached(
        "INSERT INTO fields (kind, id, field, value, st) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(kind, id, field) DO UPDATE SET value = excluded.value, st = excluded.st",
    )?
    .execute([kind, id, field, &text, st])?;
    Ok(old.is_none_or(|(v, _)| v != text))
}

fn apply_op(conn: &Connection, st: &str, op: &Op) -> rusqlite::Result<bool> {
    let Op::Set { k, id, f } = op;
    let mut changed = false;
    for (field, v) in f {
        changed |= put(conn, k, id, field, v, st)?;
    }
    Ok(changed)
}

/// 本机的一个改动:给一个对象的若干字段赋值
#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub kind: String,
    pub id: String,
    pub fields: Fields,
}

/// 本机改动的结果
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Applied {
    pub changed: bool,
    /// 记进了待上传(该通知同步引擎)
    pub recorded: bool,
}

/// 执行本机的一组改动。已连接过时同时记成操作(放进待上传)。值没变的字段跳过。
pub fn apply_local(conn: &Connection, edits: &[Edit], now_ms: i64) -> rusqlite::Result<Applied> {
    let linked = link(conn)? != Link::Never;
    let mut out = Applied::default();
    for e in edits {
        let mut f = Fields::new();
        for (field, v) in &e.fields {
            let old: Option<String> = conn
                .query_row("SELECT value FROM fields WHERE kind = ?1 AND id = ?2 AND field = ?3", [&e.kind, &e.id, field], |r| r.get(0))
                .optional()?;
            if old.as_deref() != Some(v.to_string().as_str()) {
                f.insert(field.clone(), v.clone());
            }
        }
        if f.is_empty() {
            continue;
        }
        let op = Op::Set { k: e.kind.clone(), id: e.id.clone(), f };
        debug_assert!(op.valid(), "本机的改动要合规：{op:?}");
        record(conn, op, now_ms, linked)?;
        out.changed = true;
        out.recorded |= linked;
    }
    Ok(out)
}

/// 给一条本机的操作打印记并应用;`upload` 时编号、放进待上传
fn record(conn: &Connection, op: Op, now_ms: i64, upload: bool) -> rusqlite::Result<()> {
    let h = hlc::tick(meta_u64(conn, "sync_hlc")?, now_ms);
    meta_set(conn, "sync_hlc", &h.to_string())?;
    let st = hlc::stamp(h, &device(conn)?);
    apply_op(conn, &st, &op)?;
    if upload {
        let s = meta_u64(conn, "sync_seq")? + 1;
        let line = to_line(&Entry { s, h, op });
        conn.execute("INSERT INTO sync_outbox (seq, hlc, body, chunk) VALUES (?1, ?2, ?3, NULL)", params![s as i64, h as i64, line])?;
        meta_set(conn, "sync_seq", &s.to_string())?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 别人的操作

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Cursor {
    pub device: String,
    /// 已经应用到对方的第几条
    pub seq: u64,
    /// 最后读的那个块(它的第一条的序号)和它的 rev
    pub chunk: u64,
    pub rev: String,
}

pub fn cursors(conn: &Connection) -> rusqlite::Result<Vec<Cursor>> {
    let mut q = conn.prepare("SELECT device, seq, chunk, rev FROM sync_cursor ORDER BY device")?;
    let rows = q.query_map([], |r| {
        Ok(Cursor { device: r.get(0)?, seq: r.get::<_, i64>(1)? as u64, chunk: r.get::<_, i64>(2)? as u64, rev: r.get(3)? })
    })?;
    rows.collect()
}

pub fn cursor(conn: &Connection, device: &str) -> rusqlite::Result<Cursor> {
    let found = cursors(conn)?.into_iter().find(|c| c.device == device);
    Ok(found.unwrap_or(Cursor { device: device.to_string(), seq: 0, chunk: 0, rev: String::new() }))
}

fn set_cursor(conn: &Connection, c: &Cursor) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO sync_cursor (device, seq, chunk, rev) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(device) DO UPDATE SET seq = excluded.seq, chunk = excluded.chunk, rev = excluded.rev",
        params![c.device, c.seq as i64, c.chunk as i64, c.rev],
    )?;
    Ok(())
}

/// 应用另一台设备的一批操作(序号紧接着游标、连续,由调用方保证),并移动游标。
/// `chunk`、`rev` 是这批所在的块。返回可见的数据有没有变。
pub fn apply_remote(conn: &Connection, device: &str, entries: &[Entry], chunk: u64, rev: &str) -> rusqlite::Result<bool> {
    let mut changed = false;
    let mut c = cursor(conn, device)?;
    let mut h = meta_u64(conn, "sync_hlc")?;
    for e in entries {
        if e.s <= c.seq {
            continue;
        }
        debug_assert_eq!(e.s, c.seq + 1, "序号要连续");
        changed |= apply_op(conn, &hlc::stamp(e.h, device), &e.op)?;
        c.seq = e.s;
        h = hlc::observe(h, e.h);
    }
    c.chunk = chunk;
    c.rev = rev.to_string();
    set_cursor(conn, &c)?;
    meta_set(conn, "sync_hlc", &h.to_string())?;
    Ok(changed)
}

/// 只更新游标所在的块和 rev(块的内容没有新的操作时)
pub fn touch_cursor(conn: &Connection, device: &str, chunk: u64, rev: &str) -> rusqlite::Result<()> {
    let mut c = cursor(conn, device)?;
    c.chunk = chunk;
    c.rev = rev.to_string();
    set_cursor(conn, &c)
}

// ---------------------------------------------------------------- 待上传

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutRow {
    pub seq: u64,
    pub hlc: u64,
    pub body: String,
    /// 已经写进了哪个块(块的第一条的序号);`None` = 还没上传
    pub chunk: Option<u64>,
}

pub fn outbox(conn: &Connection) -> rusqlite::Result<Vec<OutRow>> {
    let mut q = conn.prepare("SELECT seq, hlc, body, chunk FROM sync_outbox ORDER BY seq")?;
    let rows = q.query_map([], |r| {
        Ok(OutRow {
            seq: r.get::<_, i64>(0)? as u64,
            hlc: r.get::<_, i64>(1)? as u64,
            body: r.get(2)?,
            chunk: r.get::<_, Option<i64>>(3)?.map(|c| c as u64),
        })
    })?;
    rows.collect()
}

/// 待上传(还没写进任何块)的条数
pub fn pending_count(conn: &Connection) -> rusqlite::Result<u64> {
    Ok(conn.query_row("SELECT count(*) FROM sync_outbox WHERE chunk IS NULL", [], |r| r.get::<_, i64>(0))? as u64)
}

/// 开着的块(第一条的序号、rev;还没建时 rev 为空)
pub fn open_chunk(conn: &Connection) -> rusqlite::Result<(u64, String)> {
    Ok((meta_u64(conn, "sync_chunk")?, meta_get(conn, "sync_chunk_rev")?.unwrap_or_default()))
}

/// 这些序号已经写进了块 `chunk`(新的 rev)。`sealed`:这个块封口了,行可以删掉。
pub fn mark_uploaded(conn: &Connection, upto: u64, chunk: u64, rev: &str, sealed: bool) -> rusqlite::Result<()> {
    if sealed {
        conn.execute("DELETE FROM sync_outbox WHERE seq <= ?1", [upto as i64])?;
        meta_set(conn, "sync_chunk", "0")?;
        meta_set(conn, "sync_chunk_rev", "")?;
    } else {
        conn.execute("UPDATE sync_outbox SET chunk = ?2 WHERE seq <= ?1", params![upto as i64, chunk as i64])?;
        meta_set(conn, "sync_chunk", &chunk.to_string())?;
        meta_set(conn, "sync_chunk_rev", rev)?;
    }
    Ok(())
}

// ---------------------------------------------------------------- 状态

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Info {
    pub device: String,
    pub seq: u64,
    pub hlc: u64,
    pub pending: u64,
    pub account: Option<String>,
}

pub fn info(conn: &Connection) -> rusqlite::Result<Info> {
    Ok(Info {
        device: device(conn)?,
        seq: meta_u64(conn, "sync_seq")?,
        hlc: meta_u64(conn, "sync_hlc")?,
        pending: pending_count(conn)?,
        account: account(conn)?,
    })
}

pub fn account(conn: &Connection) -> rusqlite::Result<Option<String>> {
    meta_get(conn, "sync_account")
}

/// 丢掉同步的状态(换账户、断开太久):回到"从没连接过",数据和印记都不动
pub fn reset(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("DELETE FROM sync_outbox; DELETE FROM sync_cursor;")?;
    for k in [
        "sync_state",
        "sync_seq",
        "sync_chunk",
        "sync_chunk_rev",
        "sync_account",
        "sync_account_name",
        "sync_account_email",
        "sync_paused_ms",
    ] {
        meta_del(conn, k)?;
    }
    Ok(())
}

/// 打开数据库时核对本机标识,没有设备编号时用 `new_device`。标识与上次的不同 = 这份数据是从
/// 别处复制来的:换一个设备编号,免得两台电脑写同一份日志。返回是否因此换了编号。
pub fn check_fingerprint(conn: &Connection, fingerprint: &str, new_device: &str) -> rusqlite::Result<bool> {
    let old = meta_get(conn, "sync_fingerprint")?;
    if old.as_deref() != Some(fingerprint) {
        meta_set(conn, "sync_fingerprint", fingerprint)?;
    }
    if device(conn)?.is_empty() {
        meta_set(conn, "sync_device", new_device)?;
        return Ok(false);
    }
    if old.is_none_or(|o| o == fingerprint) {
        return Ok(false);
    }
    if link(conn)? == Link::Never {
        meta_set(conn, "sync_device", new_device)?;
        return Ok(false);
    }
    reidentify(conn, new_device)?;
    meta_set(conn, "sync_notice", "copied")?;
    Ok(true)
}

/// 取出并清掉一次性的提示
pub fn take_notice(conn: &Connection) -> rusqlite::Result<Option<String>> {
    let n = meta_get(conn, "sync_notice")?;
    if n.is_some() {
        meta_del(conn, "sync_notice")?;
    }
    Ok(n)
}

/// 换一个设备编号:复制来的数据、写自己的块时发现有别人在写、被别的电脑移除。
/// 已经上传过的操作留在旧编号的日志里(本机已包含它们,游标设到那里);
/// 还没上传的改用新编号重新编号、重新打印记,本机的字段也跟着换成新的印记 ——
/// 别的电脑看到的是新印记,本机若留着旧的,之后收到夹在中间的操作时两边会不一致。
pub fn reidentify(conn: &Connection, new_device: &str) -> rusqlite::Result<()> {
    let old = device(conn)?;
    let rows = outbox(conn)?;
    let fresh: Vec<&OutRow> = rows.iter().filter(|r| r.chunk.is_none()).collect();
    let uploaded_upto = match fresh.first() {
        Some(r) => r.seq - 1,
        None => meta_u64(conn, "sync_seq")?,
    };
    if !old.is_empty() {
        set_cursor(conn, &Cursor { device: old, seq: uploaded_upto, chunk: 0, rev: String::new() })?;
    }
    conn.execute("DELETE FROM sync_outbox", [])?;
    for (k, v) in [("sync_device", new_device), ("sync_seq", "0"), ("sync_chunk", "0"), ("sync_chunk_rev", "")] {
        meta_set(conn, k, v)?;
    }
    for r in &fresh {
        if let Parsed::Ok(e) = parse_line(&r.body) {
            record(conn, e.op, 0, true)?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- 快照

/// 快照里的一行:(种类, 编号, 字段, 值, 印记)
pub type SnapRow = (String, String, String, Value, String);

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub plan_snapshot: u32,
    pub by: String,
    pub hlc: u64,
    /// 快照包含了每台设备的第几条
    pub vector: BTreeMap<String, u64>,
    pub rows: Vec<SnapRow>,
}

/// 从本机的状态生成快照。只在本机已读完全部设备的日志、待上传为空时调用。
pub fn build_snapshot(conn: &Connection) -> rusqlite::Result<Snapshot> {
    let by = device(conn)?;
    let mut vector: BTreeMap<String, u64> = cursors(conn)?.into_iter().map(|c| (c.device, c.seq)).collect();
    vector.insert(by.clone(), meta_u64(conn, "sync_seq")?);
    let rows = rows(conn)?.into_iter().map(|r| (r.kind, r.id, r.field, r.value, r.st)).collect();
    Ok(Snapshot { plan_snapshot: 1, by, hlc: meta_u64(conn, "sync_hlc")?, vector, rows })
}

/// 把快照合并进本机(与应用操作同样的规则),游标取两者较大的。返回可见的数据有没有变。
pub fn merge_snapshot(conn: &Connection, s: &Snapshot) -> rusqlite::Result<bool> {
    let mut changed = false;
    let me = device(conn)?;
    for (kind, id, field, value, st) in &s.rows {
        changed |= put(conn, kind, id, field, value, st)?;
    }
    for (dev, seq) in &s.vector {
        if *dev == me {
            continue;
        }
        let c = cursor(conn, dev)?;
        if *seq > c.seq {
            set_cursor(conn, &Cursor { seq: *seq, chunk: 0, rev: String::new(), ..c })?;
        }
    }
    let h = hlc::observe(meta_u64(conn, "sync_hlc")?, s.hlc);
    meta_set(conn, "sync_hlc", &h.to_string())?;
    Ok(changed)
}

// ---------------------------------------------------------------- 首次连接

/// 云端的状态:最新的快照和之后各设备的操作
#[derive(Debug, Clone, Default)]
pub struct Cloud {
    pub snapshot: Option<Snapshot>,
    /// (设备, 这批所在的最后一个块, 它的 rev, 操作)
    pub logs: Vec<(String, u64, String, Vec<Entry>)>,
}

/// 首次合并的结果(设置页显示):没删除的任务数
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MergeReport {
    pub local: u64,
    pub cloud: u64,
    pub merged: u64,
}

type Key = (String, String, String);

fn live_tasks<'a>(rows: impl Iterator<Item = (&'a str, &'a str, &'a str, &'a Value)>) -> u64 {
    let (mut all, mut gone) = (HashSet::new(), HashSet::new());
    for (kind, id, field, v) in rows {
        if kind == "task" {
            all.insert(id);
            if field == "deleted" && *v == Value::Bool(true) {
                gone.insert(id);
            }
        }
    }
    all.difference(&gone).count() as u64
}

/// 首次连接:本机已有的数据与云端的合并,不丢数据。
///
/// 两边都有的字段照常按印记合并;云端没有、或本机较新的字段记成新的操作上传。
/// 名称相同的清单、文件夹合成一个(两台电脑各自建过"工作"时不会变成两个)。
pub fn first_merge(conn: &Connection, me: &str, account: &str, cloud: &Cloud, now_ms: i64) -> rusqlite::Result<MergeReport> {
    // 1. 云端每个字段的值和印记(与 `put` 同样的规则)
    let mut remote: HashMap<Key, (Value, String)> = HashMap::new();
    let mut fold = |k: &str, id: &str, f: &str, v: &Value, st: &str| {
        let key = (k.to_string(), id.to_string(), f.to_string());
        if remote.get(&key).is_none_or(|(_, o)| o.as_str() < st) {
            remote.insert(key, (v.clone(), st.to_string()));
        }
    };
    if let Some(s) = &cloud.snapshot {
        for (k, id, f, v, st) in &s.rows {
            fold(k, id, f, v, st);
        }
    }
    for (dev, _, _, entries) in &cloud.logs {
        for e in entries {
            let Op::Set { k, id, f } = &e.op;
            for (field, v) in f {
                fold(k, id, field, v, &hlc::stamp(e.h, dev));
            }
        }
    }

    // 2. 本机的数据
    let local = rows(conn)?;
    let local_n = live_tasks(local.iter().map(|r| (r.kind.as_str(), r.id.as_str(), r.field.as_str(), &r.value)));
    let cloud_n = live_tasks(remote.iter().map(|((k, id, f), (v, _))| (k.as_str(), id.as_str(), f.as_str(), v)));
    let known: HashSet<(String, String)> = remote.keys().map(|(k, id, _)| (k.clone(), id.clone())).collect();
    let is_known = |r: &Row| known.contains(&(r.kind.clone(), r.id.clone()));

    // 云端没见过的、又已经删掉的对象不必上传
    let dead: HashSet<(&str, &str)> = local
        .iter()
        .filter(|r| r.field == "deleted" && r.value == Value::Bool(true) && !is_known(r))
        .map(|r| (r.kind.as_str(), r.id.as_str()))
        .collect();

    // 同名的清单、文件夹:本机的编号换成云端的
    const NAMED: [&str; 2] = ["list", "folder"];
    let norm = |v: &Value| v.as_str().unwrap_or_default().trim().to_lowercase();
    let mut cloud_named: Vec<(String, String, String)> = remote
        .iter()
        .filter(|((k, id, f), _)| {
            NAMED.contains(&k.as_str())
                && f == "name"
                && remote.get(&(k.clone(), id.clone(), "deleted".into())).is_none_or(|(v, _)| *v != Value::Bool(true))
        })
        .map(|((k, id, _), (v, _))| (k.clone(), norm(v), id.clone()))
        .collect();
    cloud_named.sort();
    let mut same: HashMap<&str, &str> = HashMap::new();
    for r in local.iter().filter(|r| {
        NAMED.contains(&r.kind.as_str()) && r.field == "name" && !is_known(r) && !dead.contains(&(r.kind.as_str(), r.id.as_str()))
    }) {
        let name = norm(&r.value);
        if let Some((_, _, id)) = cloud_named.iter().find(|(k, n, id)| *k == r.kind && *n == name && !same.values().any(|v| v == id)) {
            same.insert(&r.id, id);
        }
    }

    // 3. 重新开始:新的设备编号、空的游标和待上传,再合并云端
    conn.execute_batch("DELETE FROM sync_outbox; DELETE FROM sync_cursor;")?;
    let h = meta_u64(conn, "sync_hlc")?.max(hlc::from_ms(now_ms));
    for (k, v) in [
        ("sync_device", me),
        ("sync_account", account),
        ("sync_seq", "0"),
        ("sync_hlc", &h.to_string()),
        ("sync_chunk", "0"),
        ("sync_chunk_rev", ""),
    ] {
        meta_set(conn, k, v)?;
    }
    set_link(conn, Link::Connected)?;
    if let Some(s) = &cloud.snapshot {
        merge_snapshot(conn, s)?;
    }
    for (dev, chunk, rev, entries) in &cloud.logs {
        let from = cursor(conn, dev)?.seq;
        let fresh: Vec<Entry> = entries.iter().filter(|e| e.s > from).cloned().collect();
        apply_remote(conn, dev, &fresh, *chunk, rev)?;
    }

    // 4. 本机较新的字段变成操作
    let mut upload: BTreeMap<(String, String), Fields> = BTreeMap::new();
    for r in &local {
        if dead.contains(&(r.kind.as_str(), r.id.as_str())) || (NAMED.contains(&r.kind.as_str()) && same.contains_key(r.id.as_str())) {
            conn.execute("DELETE FROM fields WHERE kind = ?1 AND id = ?2", [&r.kind, &r.id])?;
            continue;
        }
        if remote.get(&(r.kind.clone(), r.id.clone(), r.field.clone())).is_some_and(|(_, st)| *st >= r.st) {
            continue;
        }
        let value = match r.value.as_str().and_then(|v| same.get(v)) {
            Some(id) if matches!((r.kind.as_str(), r.field.as_str()), ("task", "list") | ("list", "folder")) => Value::String(id.to_string()),
            _ => r.value.clone(),
        };
        upload.entry((r.kind.clone(), r.id.clone())).or_default().insert(r.field.clone(), value);
    }
    for ((k, id), f) in upload {
        let all: Vec<(String, Value)> = f.into_iter().collect();
        for part in all.chunks(MAX_FIELDS) {
            record(conn, Op::Set { k: k.clone(), id: id.clone(), f: part.iter().cloned().collect() }, now_ms, true)?;
        }
    }
    let merged = rows(conn)?;
    let merged = live_tasks(merged.iter().map(|r| (r.kind.as_str(), r.id.as_str(), r.field.as_str(), &r.value)));
    Ok(MergeReport { local: local_n, cloud: cloud_n, merged })
}

#[cfg(test)]
pub(crate) mod testdb {
    use super::*;

    pub fn open(device: &str) -> Connection {
        let c = Connection::open_in_memory().unwrap();
        prepare(&c).unwrap();
        check_fingerprint(&c, device, device).unwrap();
        c
    }

    pub fn edit(kind: &str, id: &str, f: Value) -> Edit {
        Edit { kind: kind.into(), id: id.into(), fields: serde_json::from_value(f).unwrap() }
    }

    /// 没删除的任务的标题
    pub fn titles(c: &Connection) -> Vec<String> {
        let mut q = c
            .prepare(
                "SELECT value FROM fields t WHERE kind = 'task' AND field = 'title' AND NOT EXISTS
                 (SELECT 1 FROM fields d WHERE d.kind = 'task' AND d.id = t.id AND d.field = 'deleted' AND d.value = 'true') ORDER BY 1",
            )
            .unwrap();
        let v: Vec<String> = q.query_map([], |r| r.get(0)).unwrap().collect::<rusqlite::Result<_>>().unwrap();
        v.iter().map(|s| serde_json::from_str(s).unwrap()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::testdb::{edit, open, titles};
    use super::*;
    use serde_json::json;

    fn connect(c: &Connection, me: &str) {
        first_merge(c, me, "acct", &Cloud::default(), 1000).unwrap();
    }

    fn local(c: &Connection, kind: &str, id: &str, f: Value, now: i64) -> Applied {
        apply_local(c, &[edit(kind, id, f)], now).unwrap()
    }

    fn entries(from: &Connection) -> Vec<Entry> {
        outbox(from)
            .unwrap()
            .iter()
            .map(|r| match parse_line(&r.body) {
                Parsed::Ok(e) => e,
                p => panic!("{p:?}"),
            })
            .collect()
    }

    /// 把 `from` 待上传的操作当作 `to` 收到的
    fn deliver(from: &Connection, to: &Connection) {
        let dev = device(from).unwrap();
        let start = cursor(to, &dev).unwrap().seq;
        let list: Vec<Entry> = entries(from).into_iter().filter(|e| e.s > start).collect();
        apply_remote(to, &dev, &list, 1, "r").unwrap();
    }

    fn get(c: &Connection, id: &str, field: &str) -> Value {
        rows(c).unwrap().into_iter().find(|r| r.id == id && r.field == field).map_or(Value::Null, |r| r.value)
    }

    #[test]
    fn never_connected_records_nothing() {
        let c = open("aa");
        let r = local(&c, "task", "t1", json!({"title": "买牛奶"}), 10);
        assert_eq!(r, Applied { changed: true, recorded: false });
        assert_eq!(pending_count(&c).unwrap(), 0);
        assert_eq!(titles(&c), ["买牛奶"]);
        // 没有变化的改动不算
        assert_eq!(local(&c, "task", "t1", json!({"title": "买牛奶"}), 11), Applied::default());
    }

    #[test]
    fn fields_merge_independently() {
        let (a, b) = (open("aa"), open("bb"));
        connect(&a, "aa");
        connect(&b, "bb");
        local(&a, "task", "t1", json!({"title": "报告", "star": false}), 2000);
        deliver(&a, &b);
        // 同时改:a 改标题,b 加星;两处都留下
        local(&a, "task", "t1", json!({"title": "季度报告"}), 3000);
        local(&b, "task", "t1", json!({"star": true}), 3000);
        // 同时改标题:后改的为准
        local(&b, "task", "t1", json!({"title": "年度报告"}), 3500);
        deliver(&a, &b);
        deliver(&b, &a);
        deliver(&b, &a);
        for c in [&a, &b] {
            assert_eq!(get(c, "t1", "title"), json!("年度报告"));
            assert_eq!(get(c, "t1", "star"), json!(true));
        }
    }

    #[test]
    fn first_merge_keeps_both_and_joins_same_name() {
        let a = open("aa");
        local(&a, "list", "la", json!({"name": "工作"}), 10);
        local(&a, "folder", "fa", json!({"name": "生活"}), 10);
        local(&a, "task", "t1", json!({"title": "来自 A", "list": "la"}), 11);
        connect(&a, "a1");
        assert_eq!(pending_count(&a).unwrap(), 3);

        let b = open("bb");
        local(&b, "list", "lb", json!({"name": " 工作 "}), 10);
        // 和云端的文件夹同名,但它是清单:不合并
        local(&b, "list", "lc", json!({"name": "生活", "folder": "fb"}), 10);
        local(&b, "folder", "fb", json!({"name": "生活"}), 10);
        local(&b, "task", "t2", json!({"title": "来自 B", "list": "lb"}), 12);
        local(&b, "task", "t3", json!({"title": "删了的", "deleted": true}), 12);
        let cloud = Cloud { snapshot: None, logs: vec![("a1".into(), 1, "r".into(), entries(&a))] };
        let rep = first_merge(&b, "b1", "acct", &cloud, 20).unwrap();
        assert_eq!(rep, MergeReport { local: 1, cloud: 1, merged: 2 });
        assert_eq!(get(&b, "t2", "list"), json!("la"), "同名的清单合成一个");
        assert_eq!(get(&b, "lb", "name"), Value::Null);
        assert_eq!(get(&b, "fb", "name"), Value::Null);
        assert_eq!((get(&b, "lc", "name"), get(&b, "lc", "folder")), (json!("生活"), json!("fa")), "文件夹也是");
        assert_eq!(get(&b, "t3", "title"), Value::Null, "没同步过就删掉的不上传");
        deliver(&b, &a);
        assert_eq!(rows(&a).unwrap(), rows(&b).unwrap());
        assert_eq!(titles(&a), ["来自 A", "来自 B"]);
    }

    /// 断开太久后重新连接同一个账户:云端较新的不被本机的旧值盖掉,本机较新的照样上传
    #[test]
    fn remerge_after_reset() {
        let (a, b) = (open("aa"), open("bb"));
        connect(&a, "a1");
        connect(&b, "b1");
        local(&a, "task", "t1", json!({"title": "旧", "note": "旧"}), 2000);
        deliver(&a, &b);
        local(&b, "task", "t1", json!({"title": "云端改过"}), 5000);
        local(&a, "task", "t1", json!({"note": "本机改过"}), 6000);
        // note 的改动没来得及上传就丢了同步状态
        let uploaded: Vec<Entry> = entries(&a).into_iter().take(1).collect();
        reset(&a).unwrap();
        let cloud = Cloud { snapshot: None, logs: vec![("a1".into(), 1, "r".into(), uploaded), ("b1".into(), 1, "r".into(), entries(&b))] };
        first_merge(&a, "a2", "acct", &cloud, 7000).unwrap();
        assert_eq!(get(&a, "t1", "title"), json!("云端改过"));
        assert_eq!(get(&a, "t1", "note"), json!("本机改过"));
        assert_eq!(pending_count(&a).unwrap(), 1, "只上传本机较新的");
        deliver(&a, &b);
        assert_eq!(rows(&a).unwrap(), rows(&b).unwrap());
    }

    #[test]
    fn snapshot_roundtrip() {
        let (a, b) = (open("aa"), open("bb"));
        connect(&a, "a1");
        for i in 0..5 {
            local(&a, "task", &format!("t{i}"), json!({"title": format!("任务{i}")}), 2000 + i);
        }
        local(&a, "task", "t0", json!({"deleted": true}), 3000);
        let json = serde_json::to_string(&build_snapshot(&a).unwrap()).unwrap();
        let snap: Snapshot = serde_json::from_str(&json).unwrap();
        first_merge(&b, "b1", "acct", &Cloud { snapshot: Some(snap.clone()), logs: vec![] }, 3000).unwrap();
        assert_eq!(rows(&a).unwrap(), rows(&b).unwrap());
        assert_eq!(cursor(&b, "a1").unwrap().seq, 6);
        assert!(!merge_snapshot(&b, &snap).unwrap(), "再合并一次不变");
        local(&a, "task", "t9", json!({"title": "之后"}), 4000);
        deliver(&a, &b);
        assert_eq!(titles(&b), ["之后", "任务1", "任务2", "任务3", "任务4"]);
    }

    #[test]
    fn fingerprint_changes_device() {
        let c = open("pc1");
        assert_eq!(device(&c).unwrap(), "pc1");
        connect(&c, "d1");
        assert!(!check_fingerprint(&c, "pc1", "x").unwrap());
        assert!(check_fingerprint(&c, "pc2", "d2").unwrap());
        assert_eq!(device(&c).unwrap(), "d2");
        assert_eq!(take_notice(&c).unwrap().as_deref(), Some("copied"));
        assert_eq!(take_notice(&c).unwrap(), None);
    }

    #[test]
    fn reidentify_renumbers_and_still_converges() {
        let (a, b) = (open("aa"), open("bb"));
        connect(&a, "a1");
        connect(&b, "b1");
        local(&a, "task", "t1", json!({"title": "一"}), 2000);
        deliver(&a, &b);
        mark_uploaded(&a, 1, 1, "r", true).unwrap();
        local(&a, "task", "t1", json!({"title": "二"}), 3000);
        // b 的改动夹在中间:比 a 原来的印记新,比换编号之后的旧
        local(&b, "task", "t1", json!({"title": "三"}), 3001);
        meta_set(&a, "sync_hlc", &hlc::from_ms(9000).to_string()).unwrap();
        reidentify(&a, "a2").unwrap();
        assert_eq!(cursor(&a, "a1").unwrap().seq, 1);
        assert_eq!(entries(&a).iter().map(|e| e.s).collect::<Vec<_>>(), [1]);
        deliver(&a, &b);
        deliver(&b, &a);
        assert_eq!(get(&a, "t1", "title"), json!("二"));
        assert_eq!(rows(&a).unwrap(), rows(&b).unwrap());
    }

    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % n
        }
    }

    /// 三台电脑随机改、随机交错地收到别人的操作(每台的顺序不变),最后三台完全一样
    #[test]
    fn random_convergence() {
        for seed in 1..=200u64 {
            let mut rng = Lcg(seed);
            let devs = ["aa", "bb", "cc"];
            let dbs: Vec<Connection> = devs.iter().map(|d| open(d)).collect();
            for (c, d) in dbs.iter().zip(devs) {
                connect(c, d);
            }
            let mut now = 10_000i64;
            for _ in 0..50 {
                let c = &dbs[rng.next(3) as usize];
                now += rng.next(4) as i64;
                let id = format!("t{}", rng.next(4));
                let f = match rng.next(4) {
                    0 => json!({"title": format!("x{}", rng.next(5))}),
                    1 => json!({"deleted": rng.next(2) == 0}),
                    2 => json!({"star": rng.next(2) == 0, "title": format!("y{}", rng.next(5))}),
                    _ => json!({"due": null, "list": format!("l{}", rng.next(3))}),
                };
                // 时钟不准:有的电脑慢几毫秒
                local(c, "task", &id, f, now - rng.next(6) as i64);
                if rng.next(3) == 0 {
                    let (f, t) = (rng.next(3) as usize, rng.next(3) as usize);
                    if f != t {
                        deliver(&dbs[f], &dbs[t]);
                    }
                }
            }
            for f in 0..3 {
                for t in 0..3 {
                    if f != t {
                        deliver(&dbs[f], &dbs[t]);
                    }
                }
            }
            let v = rows(&dbs[0]).unwrap();
            assert_eq!(rows(&dbs[1]).unwrap(), v, "种子 {seed}");
            assert_eq!(rows(&dbs[2]).unwrap(), v, "种子 {seed}");
        }
    }

    #[test]
    fn refuses_foreign_and_newer_files() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE x (a)").unwrap();
        assert!(prepare(&c).is_err());
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("PRAGMA user_version = 99").unwrap();
        assert!(prepare(&c).unwrap_err().contains("新"));
    }
}
