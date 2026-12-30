//! 搜索:记不清任务的名字也能找到。
//!
//! 两路结果合在一起排序:
//! - 字面([`text`]):原文、拆开的词、近义词和中英对照、同音错字、拼音和首字母、英文拼错。
//!   每次按键都算,任务多也只要几毫秒。
//! - 意思([`embed`]):本机的语义模型把任务和搜索词变成向量,比方向。后台线程([`Engine`])算好存着,
//!   没算好之前先只用字面的结果。
//!
//! 搜索词里的时间和状态("上周""做完的",见 [`when`])让符合的任务排得更靠前,但不排除别的:
//! 时间也可能记错。

mod embed;
mod engine;
mod text;
mod when;
mod words;

use std::collections::HashMap;
use std::ops::Range;

use chrono::NaiveDate;
use plan::{Model, Task};

pub use embed::Embedder;
pub use engine::{Engine, Event, Vectors};
use engine::{Key, key};
use text::{Term, Text};
use when::Cue;

/// 最多给出几个名字对得上的;再多也没人往下翻
const MAX_SURE: usize = 200;
/// 最多给出几个"可能相关"的
const MAX_MAYBE: usize = 10;
/// 字面分数到这里就算找到了,不到的归到"可能相关"
const SURE: f32 = 0.58;
const WEAK: f32 = 0.32;
/// 向量的接近程度低于 LOW 说明不了什么,到 HIGH 就很确定
const LOW: f32 = 0.36;
const HIGH: f32 = 0.72;

/// 每段文字的分量
const TITLE: f32 = 1.;
const STEP: f32 = 0.88;
const NOTE: f32 = 0.84;
const LIST: f32 = 0.5;

/// 备注最多取这么多行算向量,每行最多这么多字
const NOTE_LINES: usize = 12;
const LINE_CHARS: usize = 120;

struct Entry {
    task: Task,
    title: Text,
    steps: Vec<Text>,
    note: Text,
    /// 标题、步骤、备注各行的向量
    keys: Vec<(Key, f32)>,
}

fn note_lines(t: &Task) -> impl Iterator<Item = String> {
    t.note.lines().map(str::trim).filter(|l| !l.is_empty()).take(NOTE_LINES).map(|l| l.chars().take(LINE_CHARS).collect())
}

/// 一个任务里要算向量的文字
fn lines(t: &Task) -> Vec<(String, f32)> {
    let mut v = vec![(t.title.chars().take(LINE_CHARS).collect(), TITLE)];
    v.extend(t.steps.iter().map(|s| (s.title.chars().take(LINE_CHARS).collect(), 0.95)));
    v.extend(note_lines(t).map(|l| (l, 0.92)));
    v
}

impl Entry {
    fn new(t: &Task) -> Entry {
        Entry {
            title: Text::new(&t.title),
            steps: t.steps.iter().map(|s| Text::new(&s.title)).collect(),
            note: Text::new(&t.note),
            keys: lines(t).iter().map(|(s, k)| (key(s), *k)).collect(),
            task: t.clone(),
        }
    }
}

/// 找到的一个任务
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub id: String,
    /// 标题里对上的字(字节范围)
    pub marks: Vec<Range<usize>>,
    /// 对上的是步骤或备注时,那一段文字
    pub snippet: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Results {
    /// 名字、步骤或备注对得上
    pub sure: Vec<Found>,
    /// 意思相近,或只有一部分对得上
    pub maybe: Vec<Found>,
    /// 太多没有全给出来时,名字对得上的一共几个
    pub sure_total: usize,
}

impl Results {
    pub fn len(&self) -> usize {
        self.sure.len() + self.maybe.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// 搜索词的意思
pub struct Meaning<'a> {
    pub query: &'a [f32],
    pub vectors: &'a Vectors,
}

/// 任务的文字,拆好、注好拼音
#[derive(Default)]
pub struct Index {
    all: HashMap<String, Entry>,
}

/// 去掉时间、状态和口头语,拿去算向量的那部分;空的不用算
pub fn meaning_of(query: &str, today: NaiveDate) -> Option<String> {
    let (rest, _) = when::parse(query, today);
    (rest.chars().count() >= 2).then_some(rest)
}

/// 按空格分,英文和中文挨着的也分开
fn terms(q: &str) -> Vec<Term> {
    let mut out: Vec<Vec<char>> = Vec::new();
    for w in q.split_whitespace() {
        let mut last = None;
        for c in w.chars().flat_map(text::plain) {
            let latin = c.is_ascii_alphabetic();
            match out.last_mut() {
                Some(t) if last == Some(latin) || (last.is_some() && c.is_ascii_digit()) => t.push(c),
                _ => out.push(vec![c]),
            }
            last = Some(latin);
        }
    }
    // 只有标点的不算
    out.retain(|t| t.iter().any(|c| c.is_alphanumeric()));
    out.into_iter().map(Term::new).collect()
}

#[derive(Default)]
struct Match {
    score: f32,
    /// 标题里对上的字
    title: Vec<usize>,
    /// (第几个步骤, 或备注里的位置)
    step: Option<usize>,
    note: Option<usize>,
}

fn lexical(e: &Entry, list: &NameHits, whole: &[char], terms: &[Term]) -> Match {
    let mut m = Match::default();
    if terms.is_empty() {
        return m;
    }
    let (mut sum, mut n) = (0., 0);
    for (i, w) in terms.iter().enumerate() {
        let title = e.title.matches(w);
        let mut best = title.score * TITLE;
        let (mut step, mut note) = (None, None);
        if best < 0.95 {
            for (j, s) in e.steps.iter().enumerate() {
                let h = s.matches(w);
                if h.score * STEP > best {
                    (best, step) = (h.score * STEP, Some(j));
                }
            }
            let h = e.note.matches(w);
            if h.score * NOTE > best {
                (best, step, note) = (h.score * NOTE, None, h.at.first().copied());
            }
            best = best.max(list.0[i] * LIST);
        }
        if title.score > 0.4 {
            m.title.extend(title.at);
        }
        m.step = m.step.or(step);
        m.note = m.note.or(note);
        sum += best;
        n += usize::from(best > 0.);
    }
    let total = terms.len() as f32;
    // 几个词只对上一部分的往后排
    m.score = sum / total * (n as f32 / total).sqrt();
    // 整句原样出现的最靠前,标题越短越靠前
    let l = e.title.literal(whole);
    if l.score >= 1. {
        m.score = 1. + 0.1 * whole.len() as f32 / e.title.len() as f32;
        m.title = l.at;
    }
    m
}

/// 每个词和清单名有多像
struct NameHits(Vec<f32>);

fn marks(t: &Text, title: &str, mut at: Vec<usize>) -> Vec<Range<usize>> {
    at.sort_unstable();
    let mut out: Vec<Range<usize>> = Vec::new();
    for i in at {
        let from = t.origin(i);
        let to = from + title[from..].chars().next().map_or(0, char::len_utf8);
        match out.last_mut() {
            Some(r) if r.end >= from => r.end = r.end.max(to),
            _ => out.push(from..to),
        }
    }
    out
}

/// 备注里对上的那一处前后的文字
fn around(note: &str, at: usize) -> String {
    let start = note[..at].rfind('\n').map_or(0, |i| i + 1);
    let end = note[at..].find('\n').map_or(note.len(), |i| at + i);
    let before = note[start..at].chars().count();
    let cut = before.saturating_sub(8);
    let s: String = note[start..end].chars().skip(cut).take(60).collect();
    if cut > 0 { format!("…{}", s.trim()) } else { s.trim().into() }
}

impl Index {
    /// 任务有变化时更新;没变的不重做
    pub fn update(&mut self, m: &Model) {
        let mut old = std::mem::take(&mut self.all);
        self.all = m
            .tasks
            .iter()
            .map(|t| {
                let e = old.remove(&t.id).map(|mut e| {
                    let same = e.task.title == t.title && e.task.note == t.note && e.task.steps.iter().map(|s| &s.title).eq(t.steps.iter().map(|s| &s.title));
                    if same {
                        e.task = t.clone();
                        e
                    } else {
                        Entry::new(t)
                    }
                });
                (t.id.clone(), e.unwrap_or_else(|| Entry::new(t)))
            })
            .collect();
    }

    /// 要算向量的全部文字
    pub fn texts(&self) -> Vec<String> {
        self.all.values().flat_map(|e| lines(&e.task)).map(|(s, _)| s).collect()
    }

    pub fn search(&self, m: &Model, query: &str, today: NaiveDate, meaning: Option<Meaning>) -> Results {
        let (rest, cues) = when::parse(query, today);
        let whole: Vec<char> = query.trim().chars().flat_map(text::plain).collect();
        if whole.is_empty() {
            return Results::default();
        }
        // 时间也可能就是名字的一部分("报销上个月的差旅费"),所以两种都试
        let split = [terms(&rest), if cues.is_empty() { vec![] } else { terms(query) }];
        let names: HashMap<&str, [NameHits; 2]> = m
            .lists
            .iter()
            .map(|l| {
                let t = Text::new(&l.name);
                (l.id.as_str(), split.each_ref().map(|q| NameHits(q.iter().map(|w| t.matches(w).score).collect())))
            })
            .collect();
        let inbox = split.each_ref().map(|q| NameHits(vec![0.; q.len()]));

        struct Row<'a> {
            t: &'a Task,
            score: f32,
            lex: Match,
            near: f32,
            cue: bool,
        }
        let mut rows: Vec<Row> = Vec::new();
        let mut nearest = 0_f32;
        for t in &m.tasks {
            let Some(e) = self.all.get(&t.id) else { continue };
            let list = names.get(t.list.as_str()).unwrap_or(&inbox);
            let mut lex = lexical(e, &list[0], &whole, &split[0]);
            let other = lexical(e, &list[1], &whole, &split[1]);
            if other.score > lex.score {
                lex = other;
            }
            let near = meaning.as_ref().map_or(0., |q| {
                e.keys.iter().filter_map(|(k, w)| q.vectors.likeness(k, q.query).map(|s| s * w)).fold(0., f32::max)
            });
            nearest = nearest.max(near);
            let cue = !cues.is_empty() && cues.iter().all(|c: &Cue| c.fits(t, today));
            let sense = ((near - LOW) / (HIGH - LOW)).clamp(0., 1.);
            let mut score = if lex.score >= 1. { lex.score } else { 1. - (1. - lex.score) * (1. - 0.75 * sense) };
            if cue {
                score = if split[0].is_empty() { score.max(0.7) } else { score + 0.3 };
            }
            if t.is_done() {
                score *= 0.97;
            }
            rows.push(Row { t, score, lex, near, cue });
        }
        // 意思相近的只留离最近的那个不远的
        let floor = (nearest - 0.18).max(LOW + 0.02);
        let sure = |r: &Row| r.lex.score >= SURE || (split[0].is_empty() && r.cue);
        rows.retain(|r| sure(r) || r.lex.score >= WEAK || r.near >= floor);
        // 分数一样时保持清单里的顺序,没完成的在前
        rows.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.t.is_done().cmp(&b.t.is_done())));
        let mut out = Results::default();
        for r in rows {
            let e = &self.all[&r.t.id];
            let snippet = match (r.lex.step, r.lex.note) {
                (Some(i), _) => r.t.steps.get(i).map(|s| s.title.clone()),
                (_, Some(i)) => Some(around(&r.t.note, e.note.origin(i))),
                _ => None,
            };
            let to = if sure(&r) { &mut out.sure } else { &mut out.maybe };
            out.sure_total += usize::from(sure(&r));
            if to.len() >= if sure(&r) { MAX_SURE } else { MAX_MAYBE } {
                continue;
            }
            to.push(Found { id: r.t.id.clone(), marks: marks(&e.title, &r.t.title, r.lex.title), snippet });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use plan::{INBOX, List, Step};

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    fn sample() -> (Model, Index) {
        let task = |id: &str, title: &str| Task { id: id.into(), title: title.into(), list: INBOX.into(), ..Task::default() };
        let m = Model {
            folders: vec![],
            lists: vec![List { id: "w".into(), name: "工作".into(), ..List::default() }],
            tasks: vec![
                Task { note: "第一行\n旧护照也要带上,别忘了 Passport 复印件".into(), ..task("a", "去出入境大厅") },
                Task { steps: vec![Step { id: "s".into(), title: "打印合同".into(), ..Step::default() }], list: "w".into(), ..task("b", "见客户") },
                Task { due: Some(day(12, 15)), ..task("c", "交停车费") },
                Task { due: Some(day(12, 30)), ..task("d", "交停车费") },
                Task { done: Some(1), ..task("e", "写周报") },
                task("f", "写周报"),
                task("g", "报销上个月的差旅费"),
            ],
        };
        let mut i = Index::default();
        i.update(&m);
        (m, i)
    }

    fn sure(q: &str) -> Vec<Found> {
        let (m, i) = sample();
        i.search(&m, q, day(12, 26), None).sure
    }
    fn ids(q: &str) -> Vec<String> {
        sure(q).into_iter().map(|f| f.id).collect()
    }

    #[test]
    fn where_it_matched() {
        let f = sure("passport").remove(0);
        assert_eq!((f.id.as_str(), f.marks.len()), ("a", 0));
        assert_eq!(f.snippet.unwrap(), "…要带上,别忘了 Passport 复印件");
        assert_eq!(sure("合同")[0].snippet.as_deref(), Some("打印合同"));
        let f = sure("报销差旅").remove(0);
        let t = "报销上个月的差旅费";
        assert_eq!(f.marks.iter().map(|r| &t[r.clone()]).collect::<Vec<_>>(), ["报销", "差旅"]);
        assert_eq!(f.snippet, None);
    }

    #[test]
    fn time_and_state() {
        assert_eq!(ids("停车费"), ["c", "d"]);
        assert_eq!(ids("下周的停车费"), ["d", "c"], "时间对得上的在前,别的也还在");
        assert_eq!(ids("12月15日"), ["c"], "只有时间也能搜");
        assert_eq!(ids("报销上个月的差旅费"), ["g"], "时间是名字的一部分");
        assert_eq!(ids("写周报"), ["f", "e"], "没完成的在前");
        assert_eq!(ids("做完的 周报"), ["e", "f"]);
    }

    #[test]
    fn odd_queries() {
        let (m, i) = sample();
        for q in ["", "  ", "、", "🎉", "%_'\"", "(", &"很长".repeat(500), &"z".repeat(500)] {
            assert!(i.search(&m, q, day(12, 26), None).sure.is_empty(), "{q}");
        }
        assert_eq!(meaning_of("上周", day(12, 26)), None);
        assert_eq!(meaning_of("上周加的证件", day(12, 26)).as_deref(), Some("证件"));
    }

    #[test]
    fn update() {
        let (mut m, mut i) = sample();
        m.tasks[0].title = "换驾照".into();
        m.tasks.remove(1);
        i.update(&m);
        assert_eq!(i.search(&m, "驾照", day(12, 26), None).sure[0].id, "a");
        assert!(i.search(&m, "合同", day(12, 26), None).is_empty());
        assert!(i.texts().contains(&"换驾照".to_string()));
    }
}
