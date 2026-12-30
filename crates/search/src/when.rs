//! 搜索词里的时间和状态:"上周加的""12月的""做完的"。记不清名字时,常常记得大概什么时候。

use chrono::{Datelike as _, Days, Months, NaiveDate, TimeZone as _};
use plan::Task;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cue {
    /// 在这段日子里到期、完成或新建
    Between(NaiveDate, NaiveDate),
    Done,
    Open,
    Late,
    Star,
}

impl Cue {
    pub fn fits(self, t: &Task, today: NaiveDate) -> bool {
        match self {
            Cue::Between(a, b) => {
                let on = |ms: i64| chrono::Local.timestamp_millis_opt(ms).single().map(|d| d.date_naive());
                [t.due, t.done.and_then(on), on(t.created)].into_iter().flatten().any(|d| a <= d && d <= b)
            }
            Cue::Done => t.is_done(),
            Cue::Open => !t.is_done(),
            Cue::Late => !t.is_done() && t.due.is_some_and(|d| d < today),
            Cue::Star => t.star,
        }
    }
}

/// 长的在前:"上个月"不能先被别的认走
const STATES: [(&str, Cue); 17] = [
    ("已经完成的", Cue::Done),
    ("已经做完的", Cue::Done),
    ("还没完成的", Cue::Open),
    ("还没做的", Cue::Open),
    ("没完成的", Cue::Open),
    ("未完成的", Cue::Open),
    ("没做完的", Cue::Open),
    ("没做的", Cue::Open),
    ("未完成", Cue::Open),
    ("已完成", Cue::Done),
    ("完成的", Cue::Done),
    ("做完的", Cue::Done),
    ("做过的", Cue::Done),
    ("过期的", Cue::Late),
    ("逾期的", Cue::Late),
    ("重要的", Cue::Star),
    ("加星的", Cue::Star),
];

fn span(word: &str, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    let day = |n: i64| today + chrono::Duration::days(n);
    let week = |n: i64| {
        let monday = today - Days::new(today.weekday().num_days_from_monday().into()) + chrono::Duration::days(7 * n);
        (monday, monday + Days::new(6))
    };
    let month = |first: NaiveDate| (first, first + Months::new(1) - Days::new(1));
    let this = today.with_day(1)?;
    let year = |y: i32| Some((NaiveDate::from_ymd_opt(y, 1, 1)?, NaiveDate::from_ymd_opt(y, 12, 31)?));
    Some(match word {
        "今天" => (today, today),
        "昨天" => (day(-1), day(-1)),
        "前天" => (day(-2), day(-2)),
        "明天" => (day(1), day(1)),
        "后天" => (day(2), day(2)),
        "上周" | "上星期" | "上礼拜" | "上个星期" | "上个礼拜" => week(-1),
        "这周" | "本周" | "这星期" | "这个星期" | "这礼拜" => week(0),
        "下周" | "下星期" | "下礼拜" | "下个星期" | "下个礼拜" => week(1),
        "上个月" | "上月" => month(this - Months::new(1)),
        "这个月" | "本月" => month(this),
        "下个月" | "下月" => month(this + Months::new(1)),
        "最近" | "前几天" | "这几天" => (day(-10), day(3)),
        "前阵子" | "前段时间" => (day(-60), day(-5)),
        "去年" => year(today.year() - 1)?,
        "今年" => year(today.year())?,
        "明年" => year(today.year() + 1)?,
        _ => return None,
    })
}

/// 开头是不是"12月""12月5日""5号":(占几个字节, 日子)
fn date_at(s: &str, today: NaiveDate) -> Option<(usize, NaiveDate, NaiveDate)> {
    let number = |s: &str| {
        let n = s.bytes().take_while(u8::is_ascii_digit).count();
        (1..=2).contains(&n).then(|| s[..n].parse::<u32>().ok().map(|v| (n, v))).flatten()
    };
    let (n, a) = number(s)?;
    // 没说哪一年:取离今天最近的那个
    let near = |m: u32, d: u32| {
        (today.year() - 1..=today.year() + 1).filter_map(|y| NaiveDate::from_ymd_opt(y, m, d)).min_by_key(|x| (*x - today).num_days().abs())
    };
    if let Some(rest) = s[n..].strip_prefix('月') {
        let used = n + '月'.len_utf8();
        if let Some((k, d)) = number(rest)
            && let Some(c) = rest[k..].chars().next().filter(|c| matches!(c, '日' | '号'))
        {
            let d = near(a, d)?;
            return Some((used + k + c.len_utf8(), d, d));
        }
        let used = used + if rest.starts_with('份') { '份'.len_utf8() } else { 0 };
        let first = near(a, 1)?;
        return Some((used, first, first + Months::new(1) - Days::new(1)));
    }
    let c = s[n..].chars().next().filter(|c| matches!(c, '日' | '号'))?;
    let d = today.with_day(a)?;
    Some((n + c.len_utf8(), d, d))
}

/// 跟在时间后面、去掉也不影响意思的字
const TAILS: [&str; 12] = ["新建的", "添加的", "加的", "写的", "记的", "建的", "到期的", "要办的", "要做的", "要交的", "的那个", "的"];
/// 不帮助查找的词
const FILLERS: [&str; 14] =
    ["是什么来着", "叫什么来着", "来着", "那个", "有个", "一个", "好像是", "好像", "关于", "有关", "之前", "以前", "什么的", "的事情"];

/// 拆成 (剩下的词, 时间和状态)。剩下的词可能是空的
pub(crate) fn parse(query: &str, today: NaiveDate) -> (String, Vec<Cue>) {
    let mut rest = String::new();
    let mut cues = Vec::new();
    let mut s = query;
    'next: while let Some(c) = s.chars().next() {
        // "三个月的合同"里没有"个月";只认前面不是数字的
        let after_digit = rest.ends_with(|c: char| c.is_ascii_digit());
        let mut found = STATES.iter().find(|(w, _)| s.starts_with(w)).map(|(w, cue)| (w.len(), *cue));
        if found.is_none() {
            found = s.char_indices().map(|(i, c)| i + c.len_utf8()).take(4).collect::<Vec<_>>().into_iter().rev().find_map(|n| span(&s[..n], today).map(|(a, b)| (n, Cue::Between(a, b))));
        }
        if found.is_none() && !after_digit {
            found = date_at(s, today).map(|(n, a, b)| (n, Cue::Between(a, b)));
        }
        if let Some((n, cue)) = found {
            cues.push(cue);
            s = &s[n..];
            if let Some(t) = TAILS.iter().find(|t| s.starts_with(**t)) {
                s = &s[t.len()..];
            }
            rest.push(' ');
            continue;
        }
        for f in FILLERS {
            if let Some(r) = s.strip_prefix(f) {
                s = r;
                rest.push(' ');
                continue 'next;
            }
        }
        rest.push(c);
        s = &s[c.len_utf8()..];
    }
    let mut rest = rest.split_whitespace().collect::<Vec<_>>().join(" ");
    if cues.is_empty() && rest.is_empty() {
        rest = query.trim().into();
    }
    (rest, cues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cues() {
        // 周六
        let today = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let p = |s: &str| parse(s, today);
        assert_eq!(p("上周加的那个证件"), ("证件".into(), vec![Cue::Between(d(2026, 12, 14), d(2026, 12, 20))]));
        assert_eq!(p("上个月的报销"), ("报销".into(), vec![Cue::Between(d(2026, 11, 1), d(2026, 11, 30))]));
        assert_eq!(p("1月5日 请假"), ("请假".into(), vec![Cue::Between(d(2027, 1, 5), d(2027, 1, 5))]));
        assert_eq!(p("11月份买的东西").1, vec![Cue::Between(d(2026, 11, 1), d(2026, 11, 30))]);
        assert_eq!(p("做完的 体检"), ("体检".into(), vec![Cue::Done]));
        assert_eq!(p("下周"), (String::new(), vec![Cue::Between(d(2026, 12, 28), d(2027, 1, 3))]));
        assert_eq!(p("13月 99号"), ("13月 99号".into(), vec![]));
        assert_eq!(p("那个"), ("那个".into(), vec![]));
        assert_eq!(p("v2.0 文档"), ("v2.0 文档".into(), vec![]));
        assert_eq!(p("给牙医打电话"), ("给牙医打电话".into(), vec![]));
    }
}
