//! 本机数据库:界面和同步线程共用一个连接。

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use chrono::{NaiveDateTime, NaiveTime};
use plan::Model;
use rusqlite::Connection;
use sync::store::{self, Applied, Edit};

pub struct Db {
    conn: Mutex<Connection>,
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn random32() -> [u8; 32] {
    ::platform::secrets::random32().expect("系统随机数")
}

/// 16 位十六进制的随机编号(设备、文件夹、清单、任务、子任务)
pub fn new_id() -> String {
    random32()[..8].iter().map(|b| format!("{b:02x}")).collect()
}

impl Db {
    pub fn open(path: &Path, fingerprint: &str) -> Result<Db, String> {
        Self::init(Connection::open(path).map_err(|e| e.to_string())?, fingerprint)
    }

    #[cfg(test)]
    pub fn memory() -> Db {
        Self::init(Connection::open_in_memory().unwrap(), "test").unwrap()
    }

    fn init(conn: Connection, fingerprint: &str) -> Result<Db, String> {
        store::prepare(&conn)?;
        let db = Db { conn: Mutex::new(conn) };
        let (f, id) = (fingerprint.to_string(), new_id());
        db.run(|c| store::check_fingerprint(c, &f, &id))?;
        Ok(db)
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        // 出过 panic 的事务已经回滚,连接还能用
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// 在一个事务里执行
    pub fn run<R>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<R>) -> Result<R, String> {
        self.attempt(|c| f(c).map_err(|e| e.to_string()))
    }

    /// 同 [`Self::run`],错误可以是别的类型。出错时全部不算数
    pub fn attempt<R, E: From<String>>(&self, f: impl FnOnce(&Connection) -> Result<R, E>) -> Result<R, E> {
        let c = self.lock();
        let tx = c.unchecked_transaction().map_err(|e| e.to_string())?;
        let r = f(&tx)?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok(r)
    }

    pub fn edit(&self, edits: &[Edit]) -> Result<Applied, String> {
        self.run(|c| store::apply_local(c, edits, now_ms()))
    }

    /// `now`、`all_day` 见 [`Model::load`]
    pub fn model_at(&self, now: NaiveDateTime, all_day: NaiveTime) -> Result<Model, String> {
        self.run(|c| Ok(Model::load(&store::rows(c)?, now, all_day)))
    }

    #[cfg(test)]
    pub fn model(&self) -> Result<Model, String> {
        self.model_at(chrono::Local::now().naive_local(), crate::settings::Settings::default().all_day())
    }
}
