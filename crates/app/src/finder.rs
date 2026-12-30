//! 搜索的状态:索引、后台线程、当前的结果。规则在 `search` 里。

use std::path::PathBuf;

use chrono::NaiveDate;
use gpui_kit::*;
use plan::Model;
use plan::view::{Group, Page};
use search::{Engine, Event, Found, Index, Meaning, Results};

use crate::window::MainWindow;

#[derive(Default)]
pub(crate) struct Finder {
    index: Index,
    /// 没启动时只按字面搜
    engine: Option<Engine>,
    /// 已经交给后台去算的搜索词
    asked: Option<String>,
    /// 最近算好的搜索词的向量。新的算好之前先用旧的,结果不会一闪一闪
    meaning: Option<Vec<f32>>,
    /// 还有几行文字没算好向量
    pub left: usize,
    pub results: Results,
}

impl Finder {
    pub fn new(m: &Model) -> Finder {
        let mut f = Finder::default();
        f.index.update(m);
        f
    }

    fn update(&mut self, m: &Model) {
        self.index.update(m);
        if let Some(e) = &self.engine {
            e.texts(self.index.texts());
        }
    }

    fn search(&mut self, m: &Model, query: &str, today: NaiveDate) {
        if query.trim().is_empty() {
            (self.asked, self.meaning, self.results) = (None, None, Results::default());
            return;
        }
        let ask = search::meaning_of(query, today);
        if ask.is_none() {
            self.meaning = None;
        }
        if ask != self.asked {
            if let (Some(e), Some(q)) = (&self.engine, &ask) {
                e.query(q.clone());
            }
            self.asked = ask;
        }
        self.results = match (&self.engine, &self.meaning) {
            (Some(e), Some(q)) => e.with(|vectors| self.index.search(m, query, today, Some(Meaning { query: q, vectors }))),
            _ => self.index.search(m, query, today, None),
        };
    }

    pub fn index(&self) -> &Index {
        &self.index
    }

    pub fn found(&self, id: &str) -> Option<&Found> {
        self.results.sure.iter().chain(&self.results.maybe).find(|f| f.id == id)
    }

    pub fn page(&self) -> Page {
        let ids = |v: &[Found]| v.iter().map(|f| f.id.clone()).collect::<Vec<_>>();
        let r = &self.results;
        let maybe = if r.sure.is_empty() { "没有完全对得上的，看看是不是这些" } else { "可能相关" };
        let mut groups = vec![Group { title: String::new(), tasks: ids(&r.sure) }, Group { title: maybe.into(), tasks: ids(&r.maybe) }];
        groups.retain(|g| !g.tasks.is_empty());
        Page { groups, done: vec![] }
    }
}

impl MainWindow {
    /// 启动后台线程,给任务算向量;`cache` 是存向量的文件
    pub(crate) fn start_search(&mut self, cache: PathBuf, cx: &mut Context<Self>) {
        let rx = self.start_engine(cache);
        cx.spawn(async move |this, cx| {
            while let Ok(e) = rx.recv().await {
                if this.update(cx, |this, cx| this.on_search_event(e, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn start_engine(&mut self, cache: PathBuf) -> async_channel::Receiver<Event> {
        let (tx, rx) = async_channel::unbounded();
        self.finder.engine = Some(Engine::start(Some(cache), move |e| {
            let _ = tx.send_blocking(e);
        }));
        self.finder.update(&self.model);
        rx
    }

    pub(crate) fn on_search_event(&mut self, e: Event, cx: &mut Context<Self>) {
        match e {
            Event::Query(q, v) if self.finder.asked.as_ref() == Some(&q) => self.finder.meaning = Some(v),
            // 又打了别的字,这个用不上了
            Event::Query(..) => return,
            Event::Left(n) => self.finder.left = n,
        }
        if self.searching(cx) {
            self.search_again(cx);
        }
    }

    /// 任务有变化
    pub(crate) fn update_search(&mut self, cx: &mut Context<Self>) {
        self.finder.update(&self.model);
        self.search_again(cx);
    }

    /// 搜索词有变化
    pub(crate) fn search_again(&mut self, cx: &mut Context<Self>) {
        let q = self.search.read(cx).value();
        self.finder.search(&self.model, &q, self.today);
        cx.notify();
    }
}
