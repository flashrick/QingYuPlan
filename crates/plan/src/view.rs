//! 智能视图:每个视图显示哪些任务、怎么分组,以及日期的说法。

use chrono::{Datelike, Days, NaiveDate, NaiveTime, Weekday};

use crate::{Draft, INBOX, Model, Task};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum View {
    /// 今天到期和已过期的
    Today,
    /// 今天起 7 天内的(含已过期的),一天一组
    Week,
    /// 有日期的,按日期分组
    Planned,
    /// 加了星的
    Important,
    /// 全部未完成的,按清单分组
    All,
    /// 已完成的,新的在上
    Done,
    /// 一个清单(含收集箱)
    List(String),
}

impl View {
    pub fn title(&self, m: &Model) -> String {
        match self {
            View::Today => "今天".into(),
            View::Week => "7 天内".into(),
            View::Planned => "计划".into(),
            View::Important => "重要".into(),
            View::All => "全部".into(),
            View::Done => "已完成".into(),
            View::List(id) => m.list_name(id).to_string(),
        }
    }

    /// 在这个视图里新建的任务。"已完成"里不能新建
    pub fn draft(&self, title: String, today: NaiveDate) -> Option<Draft> {
        let mut d = Draft { title, list: INBOX.into(), ..Draft::default() };
        match self {
            View::Today | View::Week | View::Planned => d.due = Some(today),
            View::Important => d.star = true,
            View::All => {}
            View::Done => return None,
            View::List(id) => d.list = id.clone(),
        }
        Some(d)
    }

    /// 能不能拖动排序:只有清单里的顺序是手动的
    pub fn reorderable(&self) -> bool {
        matches!(self, View::List(_))
    }

    /// 侧栏上的数字:未完成的任务数("已完成"不显示)
    pub fn count(&self, m: &Model, today: NaiveDate) -> usize {
        match self {
            View::Done => 0,
            _ => m.tasks.iter().filter(|t| !t.is_done() && self.has(t, today)).count(),
        }
    }

    fn has(&self, t: &Task, today: NaiveDate) -> bool {
        match self {
            View::Today => t.due.is_some_and(|d| d <= today),
            View::Week => t.due.is_some_and(|d| d < week_from(today)),
            View::Planned => t.due.is_some(),
            View::Important => t.star,
            View::All => true,
            View::Done => t.is_done(),
            View::List(id) => t.list == *id,
        }
    }
}

/// 一组任务;`title` 为空时不显示组名
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Group {
    pub title: String,
    pub tasks: Vec<String>,
}

/// 一个视图的内容
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Page {
    pub groups: Vec<Group>,
    /// 折叠在下面的"已完成"
    pub done: Vec<String>,
}

impl Page {
    pub fn open_count(&self) -> usize {
        self.groups.iter().map(|g| g.tasks.len()).sum()
    }
}

/// 按日期,同一天的有钟点的在前
fn by_time(t: &&Task) -> (Option<NaiveDate>, bool, Option<NaiveTime>) {
    (t.due, t.time.is_none(), t.time)
}

/// 星期几开头的一周:周一到周日
fn week_end(today: NaiveDate) -> NaiveDate {
    today + Days::new(6 - u64::from(today.weekday().num_days_from_monday()))
}

/// "7 天内"的下一天:今天算第一天
fn week_from(today: NaiveDate) -> NaiveDate {
    today + Days::new(7)
}

/// 一天的组名:今天 · 12月28日 周一
fn day_title(due: NaiveDate, today: NaiveDate) -> String {
    let date = format!("{}月{}日 {}", due.month(), due.day(), weekday(due));
    match (due - today).num_days() {
        ..=-1 => "已过期".into(),
        0 => format!("今天 · {date}"),
        1 => format!("明天 · {date}"),
        _ => date,
    }
}

/// 按日期排好的任务,组名相同的放在一起
fn grouped(open: Vec<&Task>, name: impl Fn(&Task) -> String) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for t in open {
        let title = name(t);
        match groups.last_mut() {
            Some(g) if g.title == title => g.tasks.push(t.id.clone()),
            _ => groups.push(Group { title, tasks: vec![t.id.clone()] }),
        }
    }
    groups
}

fn bucket(due: NaiveDate, today: NaiveDate) -> &'static str {
    if due < today {
        "已过期"
    } else if due == today {
        "今天"
    } else if due == today + Days::new(1) {
        "明天"
    } else if due <= week_end(today) {
        "本周"
    } else {
        "以后"
    }
}

fn newest_done(mut v: Vec<&Task>) -> Vec<String> {
    v.sort_by_key(|t| std::cmp::Reverse(t.done));
    v.into_iter().map(|t| t.id.clone()).collect()
}

pub fn page(m: &Model, view: &View, today: NaiveDate) -> Page {
    let mut open: Vec<&Task> = m.tasks.iter().filter(|t| !t.is_done() && view.has(t, today)).collect();
    let ids = |v: Vec<&Task>| v.into_iter().map(|t| t.id.clone()).collect::<Vec<_>>();
    let one = |v: Vec<&Task>| if v.is_empty() { vec![] } else { vec![Group { title: String::new(), tasks: ids(v) }] };
    let done = || newest_done(m.tasks.iter().filter(|t| t.is_done() && view.has(t, today)).collect());
    match view {
        View::Done => {
            let all = newest_done(m.tasks.iter().filter(|t| t.is_done()).collect());
            Page { groups: if all.is_empty() { vec![] } else { vec![Group { title: String::new(), tasks: all }] }, done: vec![] }
        }
        View::Today => {
            open.sort_by_key(by_time);
            // 今天完成的才列在下面,以前的不堆在这里
            let done = m.tasks.iter().filter(|t| t.due == Some(today) && t.is_done()).collect();
            Page { groups: one(open), done: newest_done(done) }
        }
        View::Week => {
            open.sort_by_key(by_time);
            Page { groups: grouped(open, |t| day_title(t.due.unwrap_or(today), today)), done: vec![] }
        }
        View::Planned => {
            open.sort_by_key(by_time);
            Page { groups: grouped(open, |t| bucket(t.due.unwrap_or(today), today).into()), done: vec![] }
        }
        View::All => {
            let lists = std::iter::once(INBOX).chain(m.lists.iter().map(|l| l.id.as_str()));
            let groups = lists
                .map(|id| Group { title: m.list_label(id), tasks: ids(open.iter().copied().filter(|t| t.list == id).collect()) })
                .filter(|g| !g.tasks.is_empty())
                .collect();
            Page { groups, done: vec![] }
        }
        View::Important | View::List(_) => Page { groups: one(open), done: done() },
    }
}

pub fn weekday(d: NaiveDate) -> &'static str {
    match d.weekday() {
        Weekday::Mon => "周一",
        Weekday::Tue => "周二",
        Weekday::Wed => "周三",
        Weekday::Thu => "周四",
        Weekday::Fri => "周五",
        Weekday::Sat => "周六",
        Weekday::Sun => "周日",
    }
}

/// 日期的说法:昨天、今天、明天、周五(6 天内)、12月31日、2027年1月5日
pub fn due_text(d: NaiveDate, today: NaiveDate) -> String {
    match (d - today).num_days() {
        -1 => "昨天".into(),
        0 => "今天".into(),
        1 => "明天".into(),
        2..=6 => weekday(d).into(),
        _ if d.year() == today.year() => format!("{}月{}日", d.month(), d.day()),
        _ => format!("{}年{}月{}日", d.year(), d.month(), d.day()),
    }
}

/// 日期加钟点:今天 15:00
pub fn when_text(t: &Task, today: NaiveDate) -> Option<String> {
    let day = due_text(t.due?, today);
    Some(t.time.map_or(day.clone(), |t| format!("{day} {}", t.format("%H:%M"))))
}

/// 完整一些的日期:今天、明天、1月4日 周一;跨年时加年份
pub fn long_text(d: NaiveDate, today: NaiveDate) -> String {
    match (d - today).num_days() {
        -1..=1 => due_text(d, today),
        _ if d.year() == today.year() || (0..60).contains(&(d - today).num_days()) => format!("{}月{}日 {}", d.month(), d.day(), weekday(d)),
        _ => format!("{}年{}月{}日 {}", d.year(), d.month(), d.day(), weekday(d)),
    }
}

/// 过期了多久:过期 2 天;今天的钟点刚过去是"已过期"
pub fn late_text(due: NaiveDate, today: NaiveDate) -> String {
    match (today - due).num_days() {
        n if n > 0 => format!("过期 {n} 天"),
        _ => "已过期".into(),
    }
}

/// 下周一
pub fn next_monday(today: NaiveDate) -> NaiveDate {
    week_end(today) + Days::new(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::INBOX_NAME;
    use crate::testutil::{Fake, draft};

    fn day(m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, m, d).unwrap()
    }

    /// 2026-12-23 是周三
    const TODAY: (u32, u32) = (12, 23);

    fn sample() -> Fake {
        let mut f = Fake::default();
        let e = f.model().add_list("w", "工作", "", "", 1);
        f.put(e);
        for (id, list, due) in [
            ("late", "w", Some(day(12, 20))),
            ("today", INBOX, Some(day(12, 23))),
            ("tomorrow", "w", Some(day(12, 24))),
            ("sunday", "w", Some(day(12, 27))),
            ("next", INBOX, Some(day(12, 28))),
            ("none", "w", None),
        ] {
            f.task(id, Draft { due, ..draft(id, list) }, 1);
        }
        f.put(Model::set_star("none", true));
        f
    }

    fn all(p: &Page) -> Vec<&str> {
        p.groups.iter().flat_map(|g| g.tasks.iter().map(String::as_str)).collect()
    }

    #[test]
    fn views() {
        let mut f = sample();
        let today = day(TODAY.0, TODAY.1);
        let m = f.model();
        assert_eq!(all(&page(&m, &View::Today, today)), ["late", "today"]);
        assert_eq!(View::Today.count(&m, today), 2);
        // 7 天:23 日到 29 日,每天一组
        let p = page(&m, &View::Week, today);
        let titles: Vec<_> = p.groups.iter().map(|g| (g.title.as_str(), g.tasks.join(","))).collect();
        assert_eq!(
            titles,
            [
                ("已过期", "late".to_string()),
                ("今天 · 12月23日 周三", "today".into()),
                ("明天 · 12月24日 周四", "tomorrow".into()),
                ("12月27日 周日", "sunday".into()),
                ("12月28日 周一", "next".into()),
            ]
        );
        assert_eq!(View::Week.count(&m, today), 5);
        assert_eq!(View::Week.count(&m, day(12, 21)), 4, "28 日已经是第 8 天");
        let p = page(&m, &View::Planned, today);
        let titles: Vec<_> = p.groups.iter().map(|g| (g.title.as_str(), g.tasks.len())).collect();
        assert_eq!(titles, [("已过期", 1), ("今天", 1), ("明天", 1), ("本周", 1), ("以后", 1)]);
        assert_eq!(all(&page(&m, &View::Important, today)), ["none"]);
        let p = page(&m, &View::All, today);
        assert_eq!(p.groups.iter().map(|g| g.title.as_str()).collect::<Vec<_>>(), [INBOX_NAME, "工作"]);
        assert_eq!(p.open_count(), 6);

        let m = f.put(m.set_done("today", true, 100));
        let m = f.put(m.set_done("tomorrow", true, 200));
        let p = page(&m, &View::Today, today);
        assert_eq!((all(&p), p.done.clone()), (vec!["late"], vec!["today".to_string()]));
        assert_eq!(all(&page(&m, &View::Done, today)), ["tomorrow", "today"]);
        let p = page(&m, &View::List("w".into()), today);
        assert_eq!(p.done, ["tomorrow"]);
        assert_eq!(View::List("w".into()).count(&m, today), 3);
    }

    #[test]
    fn drafts() {
        let today = day(12, 23);
        assert_eq!(View::Today.draft("x".into(), today).unwrap().due, Some(today));
        assert_eq!(View::Week.draft("x".into(), today).unwrap().due, Some(today));
        assert!(View::Important.draft("x".into(), today).unwrap().star);
        assert_eq!(View::List("w".into()).draft("x".into(), today).unwrap().list, "w");
        assert_eq!(View::Done.draft("x".into(), today), None);
    }

    #[test]
    fn dates() {
        let today = day(12, 23);
        let t = |m, d| due_text(day(m, d), today);
        assert_eq!([t(12, 22), t(12, 23), t(12, 24), t(12, 27), t(12, 29), t(12, 30), t(3, 5)], ["昨天", "今天", "明天", "周日", "周二", "12月30日", "3月5日"]);
        assert_eq!(due_text(NaiveDate::from_ymd_opt(2027, 1, 5).unwrap(), today), "2027年1月5日");
        assert_eq!(next_monday(today), day(12, 28));
        let far = |y, m, d| long_text(NaiveDate::from_ymd_opt(y, m, d).unwrap(), today);
        assert_eq!([far(2026, 12, 24), far(2026, 12, 28), far(2027, 1, 4), far(2027, 5, 4)], ["明天", "12月28日 周一", "1月4日 周一", "2027年5月4日 周二"]);
        assert_eq!([late_text(day(12, 21), today), late_text(today, today)], ["过期 2 天", "已过期"]);
        assert_eq!(next_monday(day(12, 28)), NaiveDate::from_ymd_opt(2027, 1, 4).unwrap());
    }
}
