//! 一段文字和一个搜索词有多像:原文、拆开的几段、近义词、同音字、拼音、首字母、英文拼错。

use pinyin::ToPinyinMulti as _;
use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;

use crate::embed::is_han;
use crate::words::WORDS;

/// 只给前面这么多字注拼音;很长的备注后面只按原文搜
const PINYIN_CHARS: usize = 400;

/// 全角变半角、大写变小写、去掉重音符号
pub(crate) fn plain(c: char) -> impl Iterator<Item = char> {
    c.nfkd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase)
}

#[derive(Debug, Default)]
pub(crate) struct Text {
    c: Vec<char>,
    /// 每个字来自原文的第几个字节
    at: Vec<usize>,
    /// 每个字的读音(多音字有几个),不是汉字的为空
    sounds: Vec<Vec<Sound>>,
}

/// 一个读音;后两个是压成整数的读音和不分平翘舌等的读音,比较起来快
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sound {
    s: &'static str,
    code: u64,
    blurred: u64,
}

/// 读音最多 6 个字母,放得进一个整数
fn code(s: &str) -> u64 {
    s.bytes().fold(0, |n, b| n << 8 | u64::from(b))
}

/// 一个近义词:(词长, 同组的词)
type Near = (usize, &'static [Vec<char>]);

/// 一个搜索词,连同只需要查一次的东西
pub(crate) struct Term {
    c: Vec<char>,
    sounds: Vec<Vec<Sound>>,
    /// 从每个字开始的近义词
    near: Vec<Vec<Near>>,
    han: bool,
}

impl Term {
    pub fn new(c: Vec<char>) -> Term {
        let han = c.iter().any(|c| is_han(*c));
        let near = if han { (0..c.len()).map(|i| WORDS.starting(&c[i..]).collect()).collect() } else { vec![WORDS.whole(&c).map(|g| (c.len(), g)).into_iter().collect()] };
        Term { sounds: c.iter().map(|c| sounds(*c)).collect(), near, han, c }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Hit {
    /// 0 ~ 1
    pub score: f32,
    /// 对上了 `Text::c` 里的哪些字
    pub at: Vec<usize>,
}

impl Hit {
    fn better(&mut self, other: Hit) {
        if other.score > self.score {
            *self = other;
        }
    }
    fn run(score: f32, from: usize, n: usize) -> Hit {
        Hit { score, at: (from..from + n).collect() }
    }
}

fn sounds(c: char) -> Vec<Sound> {
    let mut v: Vec<Sound> = Vec::new();
    if let Some(m) = c.to_pinyin_multi() {
        for s in m.into_iter().map(|p| p.plain()) {
            if !v.iter().any(|x| x.s == s) {
                v.push(Sound { s, code: code(s), blurred: code(&blurred(s)) });
            }
        }
    }
    v
}

/// 不分平翘舌、前后鼻音、n 和 l
fn blurred(s: &str) -> String {
    let (head, tail) = match s.as_bytes() {
        [a @ (b'z' | b'c' | b's'), b'h', ..] => (*a as char, &s[2..]),
        [b'l', ..] => ('n', &s[1..]),
        [a, ..] => (*a as char, &s[1..]),
        [] => return String::new(),
    };
    format!("{head}{}", tail.strip_suffix('g').filter(|t| t.ends_with('n')).unwrap_or(tail))
}

/// 两个字的读音有多像
fn alike(a: &[Sound], b: &[Sound]) -> f32 {
    if a.iter().any(|x| b.iter().any(|y| x.code == y.code)) {
        0.85
    } else if a.iter().any(|x| b.iter().any(|y| x.blurred == y.blurred)) {
        0.7
    } else {
        0.
    }
}

/// 漏字、多字、错字、相邻两个字母颠倒各算一处
fn typos(a: &[char], b: &[char]) -> usize {
    let mut rows = [vec![0; b.len() + 1], (0..=b.len()).collect::<Vec<_>>(), vec![0; b.len() + 1]];
    for i in 1..=a.len() {
        rows[2][0] = i;
        for j in 1..=b.len() {
            let mut d = (rows[1][j] + 1).min(rows[2][j - 1] + 1).min(rows[1][j - 1] + usize::from(a[i - 1] != b[j - 1]));
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                d = d.min(rows[0][j - 2] + 1);
            }
            rows[2][j] = d;
        }
        rows.rotate_left(1);
    }
    rows[1][b.len()]
}

impl Text {
    pub fn new(s: &str) -> Text {
        let mut t = Text::default();
        for (i, c) in s.char_indices() {
            for c in plain(c) {
                t.c.push(c);
                t.at.push(i);
            }
        }
        t.sounds = t.c.iter().take(PINYIN_CHARS).map(|c| if is_han(*c) { sounds(*c) } else { vec![] }).collect();
        t
    }

    pub fn len(&self) -> usize {
        self.c.len()
    }

    /// 原文里的字节位置
    pub fn origin(&self, i: usize) -> usize {
        self.at[i]
    }

    fn word_start(&self, i: usize) -> bool {
        !self.c[i].is_alphanumeric() || is_han(self.c[i]) || i == 0 || is_han(self.c[i - 1]) || !self.c[i - 1].is_alphanumeric()
    }

    fn find(&self, w: &[char], at_word: bool) -> Option<usize> {
        self.c.windows(w.len()).enumerate().position(|(i, x)| x == w && (!at_word || self.word_start(i)))
    }

    /// 原文连续出现。英文词从词的中间对上的要差一些
    pub fn literal(&self, w: &[char]) -> Hit {
        if w.is_empty() {
            return Hit::default();
        }
        if let Some(i) = self.find(w, true) {
            return Hit::run(1., i, w.len());
        }
        self.find(w, false).map(|i| Hit::run(if w.len() < 3 { 0.3 } else { 0.8 }, i, w.len())).unwrap_or_default()
    }

    /// 搜索词和这段文字有多像
    pub fn matches(&self, term: &Term) -> Hit {
        let w = term.c.as_slice();
        let mut best = self.literal(w);
        if best.score >= 1. {
            return best;
        }
        if self.c.is_empty() {
            return best;
        }
        if term.han {
            best.better(self.pieces(term));
            best.better(self.scattered(w));
            best.better(self.homophones(term));
        } else {
            for (_, near) in &term.near[0] {
                near.iter().filter_map(|n| self.find(n, true).map(|i| Hit::run(0.72, i, n.len()))).for_each(|h| best.better(h));
            }
            best.better(self.misspelt(w));
            if w.len() >= 2 && w.iter().all(char::is_ascii_lowercase) {
                best.better(self.pinyin(w));
            }
        }
        best
    }

    /// "牙医复查":拆成"牙医"和"复查",两段都有;某一段也可以是近义词
    fn pieces(&self, term: &Term) -> Hit {
        let w = term.c.as_slice();
        let mut hit = Hit::default();
        let mut i = 0;
        while i < w.len() {
            // (盖住几个字, 每个字的分量, 位置, 对上几个字)
            let mut best: Option<(usize, f32, usize, usize)> = None;
            for n in (1..=w.len() - i).rev() {
                if let Some(at) = self.find(&w[i..i + n], false) {
                    // 单个字对上说明不了什么
                    best = Some((n, if n == 1 { 0.35 } else { 1. }, at, n));
                    break;
                }
            }
            // 两个字里有一个写成了同音字
            if best.is_none_or(|b| b.0 == 1) && i + 2 <= w.len() {
                let like = |at: usize, j: usize| if self.c[at + j] == w[i + j] { 1. } else { alike(&term.sounds[i + j], &self.sounds[at + j]) };
                let at = (0..self.sounds.len().saturating_sub(1)).find(|at| {
                    let (a, b) = (like(*at, 0), like(*at, 1));
                    a.max(b) == 1. && a.min(b) > 0.
                });
                if let Some(at) = at {
                    best = Some((2, 0.75, at, 2));
                }
            }
            for (n, near) in term.near[i].iter().copied() {
                if best.is_some_and(|b| b.0 as f32 * b.1 >= n as f32 * 0.8) {
                    break;
                }
                if let Some((at, len)) = near.iter().find_map(|x| self.find(x, true).map(|at| (at, x.len()))) {
                    best = Some((n, 0.8, at, len));
                }
            }
            let Some((n, k, at, len)) = best else {
                i += 1;
                continue;
            };
            hit.score += n as f32 * k;
            if n > 1 || !matches!(w[i], '的' | '了' | '和' | '在' | '是') {
                hit.at.extend(at..at + len);
            }
            i += n;
        }
        hit.score *= 0.9 / w.len() as f32;
        if hit.score < 0.3 { Hit::default() } else { hit }
    }

    /// "季报"→"季度报告":字按顺序都有,离得不远
    fn scattered(&self, w: &[char]) -> Hit {
        let room = if w.len() == 2 { 5 } else { w.len() * 4 };
        let mut best = Hit::default();
        if w.len() < 2 {
            return best;
        }
        for from in (0..self.c.len()).filter(|i| self.c[*i] == w[0]) {
            let mut at = vec![from];
            for i in from + 1..self.c.len().min(from + room) {
                if self.c[i] == w[at.len()] {
                    at.push(i);
                    if at.len() == w.len() {
                        break;
                    }
                }
            }
            if at.len() == w.len() {
                best.better(Hit { score: if w.len() == 2 { 0.5 } else { 0.62 }, at });
            }
        }
        best
    }

    /// "续签护罩"→"续签护照":有的字写成了同音字
    fn homophones(&self, term: &Term) -> Hit {
        let w = term.c.as_slice();
        let mut best = Hit::default();
        if w.len() < 2 || w.len() > 32 {
            return best;
        }
        for from in 0..(self.sounds.len() + 1).saturating_sub(w.len()) {
            let (mut sum, mut wrong) = (0., 0);
            for (i, c) in w.iter().enumerate() {
                let s = if self.c[from + i] == *c { 1. } else { alike(&term.sounds[i], &self.sounds[from + i]) };
                wrong += usize::from(s == 0.);
                // 四个字里允许有一个完全不对
                if wrong > w.len() / 4 {
                    break;
                }
                sum += s;
            }
            if wrong <= w.len() / 4 {
                best.better(Hit::run(0.9 * sum / w.len() as f32, from, w.len()));
            }
        }
        if best.score < 0.6 { Hit::default() } else { best }
    }

    fn misspelt(&self, w: &[char]) -> Hit {
        let mut best = Hit::default();
        if w.len() < 4 {
            return best;
        }
        let allowed = if w.len() >= 8 { 2 } else { 1 };
        let mut i = 0;
        while i < self.c.len() {
            let n = self.c[i..].iter().take_while(|c| c.is_alphanumeric() && !is_han(**c)).count();
            if n >= 3 {
                let word = &self.c[i..i + n];
                // 也可能只打了词的前一半
                for len in [n, n.min(w.len())] {
                    if len.abs_diff(w.len()) <= allowed {
                        let d = typos(w, &word[..len]);
                        if d <= allowed {
                            best.better(Hit::run(0.9 - 0.12 * d as f32, i, len));
                        }
                    }
                }
            }
            i += n.max(1);
        }
        best
    }

    fn pinyin(&self, w: &[char]) -> Hit {
        let q: String = w.iter().take(30).collect();
        let mut best = Hit::default();
        for from in (0..self.sounds.len()).filter(|i| !self.sounds[*i].is_empty()) {
            if let Some((end, whole, all)) = self.spell(from, &q) {
                let score = match (whole, all) {
                    (0, 2) => 0.46,
                    (0, _) => 0.7,
                    (1, 1) if q.len() >= 2 => 0.55,
                    (_, 1) => 0.,
                    _ => 0.5 + 0.4 * whole as f32 / all as f32,
                };
                best.better(Hit::run(score, from, end - from));
            }
        }
        if best.score == 0. && w.len() >= 4 {
            best = self.initials(w);
        }
        best
    }

    /// 从第 `i` 个字起,`q` 能不能拆成后面这些字的全拼或首字母:(到哪个字为止, 几个全拼, 一共几个)
    fn spell(&self, i: usize, q: &str) -> Option<(usize, usize, usize)> {
        if q.is_empty() {
            return Some((i, 0, 0));
        }
        let s = self.sounds.get(i)?;
        if s.is_empty() {
            let c = self.c[i];
            if c.is_ascii_alphanumeric() {
                let rest = q.strip_prefix(c)?;
                return self.spell(i + 1, rest).map(|(e, a, b)| (e, a + 1, b + 1));
            }
            return self.spell(i + 1, q);
        }
        let mut best: Option<(usize, usize, usize)> = None;
        let mut offer = |x: Option<(usize, usize, usize)>, whole: usize| {
            if let Some((e, a, b)) = x
                && best.is_none_or(|(_, a0, b0)| (a + whole) * b0 > a0 * (b + 1))
            {
                best = Some((e, a + whole, b + 1));
            }
        };
        for Sound { s: p, .. } in s {
            if let Some(rest) = q.strip_prefix(p) {
                offer(self.spell(i + 1, rest), 1);
            } else if q.len() >= 2 && p.starts_with(q) {
                // 最后一个字还没打完
                offer(Some((i + 1, 0, 0)), 1);
            }
            for n in [1, 2] {
                let head = p.get(..n).filter(|h| n == 1 || matches!(*h, "zh" | "ch" | "sh"));
                if let Some(rest) = head.filter(|h| h != p).and_then(|h| q.strip_prefix(h)) {
                    offer(self.spell(i + 1, rest), 0);
                }
            }
        }
        best
    }

    /// 不连续的首字母:"bxcl"→"报销上个月的差旅费"
    fn initials(&self, w: &[char]) -> Hit {
        let is = |i: usize, c: char| self.sounds[i].iter().any(|s| s.s.starts_with(c));
        let mut best = Hit::default();
        for from in (0..self.sounds.len()).filter(|i| is(*i, w[0])) {
            let mut at = vec![from];
            for i in from + 1..self.sounds.len().min(from + w.len() * 3) {
                if at.len() < w.len() && is(i, w[at.len()]) {
                    at.push(i);
                }
            }
            if at.len() == w.len() {
                best.better(Hit { score: 0.46, at });
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn score(text: &str, w: &str) -> f32 {
        Text::new(text).matches(&Term::new(w.chars().collect())).score
    }
    fn found(text: &str, w: &str) -> String {
        let t = Text::new(text);
        t.matches(&Term::new(w.chars().collect())).at.iter().map(|i| t.c[*i]).collect()
    }

    #[test]
    fn chinese() {
        let t = "给牙医打电话预约复查";
        assert_eq!(score(t, "预约复查"), 1.);
        assert_eq!(found(t, "牙医复查"), "牙医复查");
        assert_eq!(found(t, "预约副查"), "预约复查", "同音字");
        assert_eq!(found("整理季度报告", "季报"), "季报");
        assert_eq!(found("换厨房的灯泡", "换灯炮"), "换灯泡", "错字,又不连着");
        assert_eq!(found("订春节回家的火车票", "过年的车票"), "春节车票", "不标虚词");
        assert_eq!(found("换宽带套餐", "宽代套餐"), "宽带套餐");
        assert!(score("办居住证", "居主证") > 0.6);
        assert!(score("去健身房办卡", "锻炼") > 0.6, "近义词");
        assert_eq!(score(t, "火箭发射"), 0.);
        assert_eq!(score(t, "电影"), 0., "只有一个字一样不算");
        assert!(score("續簽護照", "续签护照") > 0.6, "繁体");
    }

    #[test]
    fn pinyin() {
        let t = "续签护照";
        assert!(score(t, "huzhao") > 0.85);
        assert!(score(t, "huzh") > 0.6, "没打完");
        assert!(score(t, "xqhz") > 0.6);
        assert!(score("报销上个月的差旅费", "bxcl") > 0.4);
        assert!(score("去银行", "yinhang") > 0.85, "多音字");
        assert!(score("学吉他:练习 F 和弦", "jita") > 0.85);
        assert_eq!(score(t, "mianbao"), 0.);
    }

    #[test]
    fn english() {
        let t = "Upgrade the Database to Postgres 17";
        assert_eq!(score(t, "database"), 1.);
        assert_eq!(score(t, "data"), 1.);
        assert!(score(t, "databse") > 0.7);
        assert!(score(t, "postgers") > 0.7, "字母颠倒");
        assert!(score(t, "数据库升级") > 0.6);
        assert!(score("Cancel Netflix subscription", "取消会员") > 0.6);
        assert!(score("approve", "pr") < 0.4, "短词要从词头对上");
        assert_eq!(score(t, "coffee"), 0.);
        assert_eq!(score("CAFÉ", "cafe"), 1.);
    }

    #[test]
    fn typo_count() {
        let d = |a: &str, b: &str| typos(&a.chars().collect::<Vec<_>>(), &b.chars().collect::<Vec<_>>());
        assert_eq!([d("abc", "abc"), d("abc", "acb"), d("abc", "ab"), d("", "ab"), d("kitten", "sitting")], [0, 1, 1, 2, 3]);
    }
}
