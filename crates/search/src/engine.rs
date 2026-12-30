//! 后台线程:给任务的每一行文字算向量并存进缓存文件,给搜索词算向量。
//!
//! 缓存文件只是省得每次启动重算,坏了或没有就重新生成,不参与同步。

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use sha2::{Digest as _, Sha256};

use crate::embed::{DIM, Embedder};

pub(crate) type Key = [u8; 16];

/// 换模型或格式时改它,旧缓存就不再用
const MAGIC: &[u8; 16] = b"QYVEC bgezh15 01";
const RECORD: usize = 16 + DIM;
/// 一次算几行:多了快,但正在打字时要等它算完
const BATCH: usize = 16;
/// 这么久没有用到模型就从内存里放掉
const IDLE: Duration = Duration::from_secs(60);

pub(crate) fn key(text: &str) -> Key {
    let h = Sha256::digest(text.as_bytes());
    std::array::from_fn(|i| h[i])
}

struct Packed {
    v: Box<[i8; DIM]>,
    /// 1 / 长度
    k: f32,
}

impl Packed {
    fn new(v: Box<[i8; DIM]>) -> Packed {
        let n: f32 = v.iter().map(|x| f32::from(*x) * f32::from(*x)).sum();
        Packed { v, k: 1. / n.sqrt().max(1.) }
    }
    fn pack(v: &[f32]) -> Packed {
        let max = v.iter().fold(1e-9_f32, |m, x| m.max(x.abs()));
        let mut out = Box::new([0; DIM]);
        out.iter_mut().zip(v).for_each(|(o, x)| *o = (x / max * 127.).round() as i8);
        Packed::new(out)
    }
}

/// 所有算好的向量
#[derive(Default)]
pub struct Vectors(HashMap<Key, Packed>);

impl Vectors {
    /// 和搜索词的向量(长度为 1)有多接近:-1 ~ 1
    pub(crate) fn likeness(&self, key: &Key, query: &[f32]) -> Option<f32> {
        let p = self.0.get(key)?;
        Some(p.v.iter().zip(query).map(|(a, b)| f32::from(*a) * b).sum::<f32>() * p.k)
    }
}

pub enum Event {
    /// 搜索词的向量
    Query(String, Vec<f32>),
    /// 还剩几行没算;0 = 都好了
    Left(usize),
}

enum Msg {
    Texts(Vec<String>),
    Query(String),
}

/// 丢掉它,线程算完手上这一行就结束
pub struct Engine {
    tx: Sender<Msg>,
    vectors: Arc<RwLock<Vectors>>,
}

impl Engine {
    /// `cache` 为空时不存文件
    pub fn start(cache: Option<PathBuf>, notify: impl Fn(Event) + Send + 'static) -> Engine {
        let (tx, rx) = channel();
        let vectors = Arc::<RwLock<Vectors>>::default();
        let v = vectors.clone();
        std::thread::Builder::new()
            .name("search".into())
            .spawn(move || Worker { rx, notify, cache, vectors: v, file: None, model: None }.run())
            .expect("启动线程");
        Engine { tx, vectors }
    }

    /// 现在用到的全部文字;没算过的排队去算
    pub fn texts(&self, all: Vec<String>) {
        let _ = self.tx.send(Msg::Texts(all));
    }

    pub fn query(&self, text: String) {
        let _ = self.tx.send(Msg::Query(text));
    }

    pub fn with<R>(&self, f: impl FnOnce(&Vectors) -> R) -> R {
        f(&self.vectors.read().unwrap_or_else(|e| e.into_inner()))
    }
}

struct Worker<F> {
    rx: Receiver<Msg>,
    notify: F,
    cache: Option<PathBuf>,
    vectors: Arc<RwLock<Vectors>>,
    file: Option<std::fs::File>,
    model: Option<Embedder>,
}

impl<F: Fn(Event)> Worker<F> {
    fn run(mut self) {
        let mut todo: VecDeque<(Key, String)> = VecDeque::new();
        let mut loaded = false;
        loop {
            // 有活干时只看一眼有没有新消息;没活时等着
            let first = if todo.is_empty() {
                match self.rx.recv_timeout(IDLE) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => {
                        self.model = None;
                        match self.rx.recv() {
                            Ok(m) => Some(m),
                            Err(_) => return,
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match self.rx.try_recv() {
                    Ok(m) => Some(m),
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => return,
                }
            };
            // 打字很快时只算最后一次的搜索词和任务
            let (mut texts, mut query) = (None, None);
            for m in first.into_iter().chain(self.rx.try_iter()) {
                match m {
                    Msg::Texts(t) => texts = Some(t),
                    Msg::Query(q) => query = Some(q),
                }
            }
            if let Some(q) = query {
                let v = self.model().embed(&q);
                (self.notify)(Event::Query(q, v));
            }
            if let Some(texts) = texts {
                let mut seen = HashSet::new();
                let all: Vec<(Key, String)> = texts.into_iter().map(|t| (key(&t), t)).filter(|(k, _)| seen.insert(*k)).collect();
                if !loaded {
                    self.load(&seen);
                    loaded = true;
                }
                let v = self.vectors.read().unwrap_or_else(|e| e.into_inner());
                todo = all.into_iter().filter(|(k, _)| !v.0.contains_key(k)).collect();
                drop(v);
                (self.notify)(Event::Left(todo.len()));
            }
            if !todo.is_empty() {
                let some: Vec<(Key, String)> = todo.drain(..todo.len().min(BATCH)).collect();
                let texts: Vec<&str> = some.iter().map(|(_, t)| t.as_str()).collect();
                let new: Vec<Packed> = self.model().embed_all(&texts).iter().map(|v| Packed::pack(v)).collect();
                for ((k, _), p) in some.iter().zip(new) {
                    self.append(k, &p);
                    self.vectors.write().unwrap_or_else(|e| e.into_inner()).0.insert(*k, p);
                }
                (self.notify)(Event::Left(todo.len()));
            }
        }
    }

    fn model(&mut self) -> &Embedder {
        self.model.get_or_insert_with(Embedder::load)
    }

    /// 读缓存,不再用到的丢掉
    fn load(&mut self, used: &HashSet<Key>) {
        let Some(path) = self.cache.clone() else { return };
        let (all, clean) = read(&path);
        let total = all.len();
        let keep: HashMap<Key, Packed> = all.into_iter().filter(|(k, _)| used.contains(k)).collect();
        // 文件不完整,或者一大半都没用了:重写一份
        let file = if clean && total <= keep.len() * 2 + 100 {
            std::fs::OpenOptions::new().append(true).open(&path)
        } else {
            rewrite(&path, &keep)
        };
        match file {
            Ok(f) => self.file = Some(f),
            Err(e) => eprintln!("搜索缓存写不了 {}:{e}", path.display()),
        }
        self.vectors.write().unwrap_or_else(|e| e.into_inner()).0 = keep;
    }

    fn append(&mut self, k: &Key, p: &Packed) {
        if let Some(f) = &mut self.file
            && let Err(e) = f.write_all(&record(k, p))
        {
            eprintln!("搜索缓存写不了:{e}");
            self.file = None;
        }
    }
}

fn record(k: &Key, p: &Packed) -> Vec<u8> {
    k.iter().copied().chain(p.v.iter().map(|x| *x as u8)).collect()
}

/// (内容, 文件是不是完好的)
fn read(path: &Path) -> (HashMap<Key, Packed>, bool) {
    let mut b = Vec::new();
    let ok = std::fs::File::open(path).and_then(|mut f| f.read_to_end(&mut b)).is_ok();
    let Some(body) = b.strip_prefix(MAGIC).filter(|_| ok) else { return (HashMap::new(), false) };
    let rows = body.chunks_exact(RECORD);
    let whole = rows.remainder().is_empty();
    let all = rows.map(|r| (std::array::from_fn(|i| r[i]), Packed::new(Box::new(std::array::from_fn(|i| r[16 + i] as i8))))).collect();
    (all, whole)
}

fn rewrite(path: &Path, all: &HashMap<Key, Packed>) -> std::io::Result<std::fs::File> {
    let tmp = path.with_extension("tmp");
    let mut b = MAGIC.to_vec();
    all.iter().for_each(|(k, p)| b.extend(record(k, p)));
    std::fs::write(&tmp, b)?;
    std::fs::rename(&tmp, path)?;
    std::fs::OpenOptions::new().append(true).open(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(cache: &Path, texts: &[&str]) -> (Engine, Vec<usize>) {
        let (tx, rx) = channel();
        let e = Engine::start(Some(cache.into()), move |e| {
            if let Event::Left(n) = e {
                let _ = tx.send(n);
            }
        });
        e.texts(texts.iter().map(|t| t.to_string()).collect());
        let mut seen = vec![];
        while seen.last() != Some(&0) {
            seen.push(rx.recv_timeout(Duration::from_secs(60)).unwrap());
        }
        (e, seen)
    }

    #[test]
    fn cache() {
        let dir = std::env::temp_dir().join(format!("qyplan-search-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("search.cache");
        let size = |n: usize| (MAGIC.len() + n * RECORD) as u64;
        let len = || std::fs::metadata(&p).unwrap().len();

        let (e, seen) = run(&p, &["买牛奶", "看牙", "买牛奶"]);
        assert_eq!(seen, [2, 0], "一样的只算一次");
        let q = Embedder::load().embed("看牙");
        assert!(e.with(|v| v.likeness(&key("看牙"), &q)).unwrap() > 0.99, "压成 8 位后几乎不变");
        assert_eq!(e.with(|v| v.likeness(&key("没有"), &q)), None);
        drop(e);
        assert_eq!(len(), size(2));

        assert_eq!(run(&p, &["看牙", "浇花"]).1, [1, 0], "只算新的");
        assert_eq!(len(), size(3));

        // 写到一半断电:完整的部分还能用
        let mut b = std::fs::read(&p).unwrap();
        b.truncate(b.len() - 100);
        std::fs::write(&p, b).unwrap();
        assert_eq!(run(&p, &["看牙", "浇花"]).1, [1, 0]);
        assert_eq!(len(), size(2), "重写时丢掉不用的");

        // 不认识的文件:重新算
        std::fs::write(&p, "别的东西").unwrap();
        assert_eq!(run(&p, &["看牙"]).1, [1, 0]);
        assert_eq!(len(), size(1));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
