//! 评测用的任务和问法(`tasks.tsv`、`queries.tsv`)。

use chrono::NaiveDate;
use plan::{Model, Step, Task};
use search::{Embedder, Engine, Event, Index, Meaning, Results};

pub struct Query {
    pub set: &'static str,
    pub kind: &'static str,
    pub text: &'static str,
    pub want: Vec<&'static str>,
}

fn rows(s: &'static str) -> impl Iterator<Item = Vec<&'static str>> {
    s.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).map(|l| l.split('\t').collect())
}

pub fn queries() -> Vec<Query> {
    rows(include_str!("../queries.tsv")).map(|r| Query { set: r[0], kind: r[1], text: r[2], want: r[3].split(';').collect() }).collect()
}

pub fn model() -> Model {
    let tasks = rows(include_str!("../tasks.tsv")).enumerate().map(|(i, r)| {
        let get = |n: usize| r.get(n).copied().unwrap_or_default();
        let steps = get(2).split(';').filter(|s| !s.is_empty()).enumerate();
        let id = format!("t{i}");
        Task {
            title: get(0).into(),
            note: get(1).into(),
            steps: steps.map(|(j, s)| Step { id: format!("{id}s{j}"), title: s.into(), ..Step::default() }).collect(),
            list: plan::INBOX.into(),
            id,
            ..Task::default()
        }
    });
    Model { tasks: tasks.collect(), ..Model::default() }
}

pub struct Bench {
    pub model: Model,
    index: Index,
    engine: Engine,
    embedder: Embedder,
}

impl Bench {
    pub fn new() -> Bench {
        let model = model();
        let mut index = Index::default();
        index.update(&model);
        let (tx, rx) = std::sync::mpsc::channel();
        let engine = Engine::start(None, move |e| {
            if let Event::Left(0) = e {
                let _ = tx.send(());
            }
        });
        engine.texts(index.texts());
        rx.recv_timeout(std::time::Duration::from_secs(60)).expect("向量没有算完");
        Bench { model, index, engine, embedder: Embedder::load() }
    }

    pub fn search(&self, q: &str, meaning: bool) -> Results {
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let v = search::meaning_of(q, today).filter(|_| meaning).map(|t| self.embedder.embed(&t));
        self.engine.with(|vectors| self.index.search(&self.model, q, today, v.as_deref().map(|query| Meaning { query, vectors })))
    }

    /// 想找的排在第几个(从 1 开始)
    pub fn rank(&self, q: &Query, meaning: bool) -> Option<usize> {
        let r = self.search(q.text, meaning);
        r.sure.iter().chain(&r.maybe).position(|f| q.want.contains(&self.title(&f.id))).map(|i| i + 1)
    }

    pub fn title(&self, id: &str) -> &str {
        &self.model.task(id).unwrap().title
    }
}
