//! 任务的时间:日期加可选的钟点、循环、提醒。
//!
//! 循环的任务始终只有一条。数据库里存的是"最近一次动过它时是哪一次",[`settle`] 按现在的时间
//! 推算出当前该做哪一次:到了下一次,完成状态和子任务自己恢复成没做。推算只看数据和现在的时间,
//! 不写数据库,所以几台电脑各自算出的结果一样,也不会因为过了午夜就产生一堆同步操作。
//!
//! 提醒也是推算出来的([`alert`]):到了时间、又没有处理过(`ack`)的就该弹出。
//!
//! 时间全部是本地时间,不带时区:在别的时区打开,"下午 3 点"还是下午 3 点。

use chrono::{DateTime, Datelike, Days, Duration, Local, Months, NaiveDate, NaiveDateTime, NaiveTime, Timelike};

use crate::Task;

/// 界面上能选的提醒:提前几分钟
pub const REMINDERS: [i64; 10] = [0, 5, 15, 30, 60, 120, 1440, 2 * 1440, 3 * 1440, 7 * 1440];
/// 循环的间隔最大是多少
pub const MAX_EVERY: u32 = 999;
/// 找提醒时最多往后看几次循环(每分钟循环、又提前几天提醒时才会碰到)
const LOOK_AHEAD: usize = 11_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Unit {
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Year,
}

impl Unit {
    pub const ALL: [Unit; 6] = [Unit::Minute, Unit::Hour, Unit::Day, Unit::Week, Unit::Month, Unit::Year];

    pub fn name(self) -> &'static str {
        match self {
            Unit::Minute => "分钟",
            Unit::Hour => "小时",
            Unit::Day => "天",
            Unit::Week => "周",
            Unit::Month => "个月",
            Unit::Year => "年",
        }
    }

    fn code(self) -> char {
        match self {
            Unit::Minute => 'm',
            Unit::Hour => 'h',
            Unit::Day => 'd',
            Unit::Week => 'w',
            Unit::Month => 'M',
            Unit::Year => 'y',
        }
    }

    /// 一天里可能有好几次,必须有准确时间
    pub fn within_day(self) -> bool {
        matches!(self, Unit::Minute | Unit::Hour)
    }
}

/// 每 `every` 个 `unit` 一次。存成 `2h`、`1M31`(每月 31 日)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Repeat {
    pub every: u32,
    pub unit: Unit,
    /// 按月、按年时原定的是几号:1 月 31 日的下一次是 2 月 28 日,再下一次还要回到 3 月 31 日
    day: Option<u32>,
}

impl Repeat {
    pub fn new(every: u32, unit: Unit) -> Repeat {
        Repeat { every: every.clamp(1, MAX_EVERY), unit, day: None }
    }

    /// 第一次在 `d`
    pub fn from(self, d: NaiveDate) -> Repeat {
        Repeat { day: matches!(self.unit, Unit::Month | Unit::Year).then_some(d.day()), ..self }
    }

    pub fn same(&self, o: &Repeat) -> bool {
        (self.every, self.unit) == (o.every, o.unit)
    }

    pub(crate) fn parse(s: &str) -> Option<Repeat> {
        let n = s.find(|c: char| !c.is_ascii_digit())?;
        let every: u32 = s[..n].parse().ok().filter(|n| (1..=MAX_EVERY).contains(n))?;
        let code = s[n..].chars().next()?;
        let unit = Unit::ALL.into_iter().find(|u| u.code() == code)?;
        let day = s[n + code.len_utf8()..].parse().ok().filter(|d| (1..=31).contains(d));
        Some(Repeat { every, unit, day })
    }

    pub(crate) fn code(&self) -> String {
        format!("{}{}{}", self.every, self.unit.code(), self.day.map(|d| d.to_string()).unwrap_or_default())
    }

    /// 每天、每 2 小时、每月
    pub fn text(&self) -> String {
        match (self.every, self.unit) {
            (1, Unit::Day) => "每天".into(),
            (1, Unit::Week) => "每周".into(),
            (1, Unit::Month) => "每月".into(),
            (1, Unit::Year) => "每年".into(),
            (1, u) => format!("每{}", u.name()),
            (n, u) => format!("每 {n} {}", u.name()),
        }
    }

    fn step(&self, at: NaiveDateTime, times: u32) -> Option<NaiveDateTime> {
        if times == 0 {
            return Some(at);
        }
        let n = self.every.checked_mul(times)?;
        match self.unit {
            Unit::Minute => at.checked_add_signed(Duration::minutes(n.into())),
            Unit::Hour => at.checked_add_signed(Duration::hours(n.into())),
            Unit::Day => at.checked_add_days(Days::new(n.into())),
            Unit::Week => at.checked_add_days(Days::new(u64::from(n) * 7)),
            Unit::Month | Unit::Year => {
                let months = if self.unit == Unit::Year { n.checked_mul(12)? } else { n };
                // 先从 1 号加,再放到原定的那一号;那个月没有这一号时用最后一天
                let first = at.date().with_day(1)?.checked_add_months(Months::new(months))?;
                let want = self.day.unwrap_or(at.day());
                let day = (1..=want).rev().find_map(|d| first.with_day(d))?;
                Some(day.and_time(at.time()))
            }
        }
    }

    pub fn next(&self, at: NaiveDateTime) -> Option<NaiveDateTime> {
        self.step(at, 1)
    }

    /// 从 `at` 起,已经到了的最近一次
    fn latest(&self, at: NaiveDateTime, now: NaiveDateTime) -> NaiveDateTime {
        let begun = |t: NaiveDateTime| self.start(t) <= now;
        // 先按间隔的最大长度估一个不会过头的次数,再一次一次走
        let longest = match self.unit {
            Unit::Minute => 1,
            Unit::Hour => 60,
            Unit::Day => 1440,
            Unit::Week => 7 * 1440,
            Unit::Month => 31 * 1440,
            Unit::Year => 366 * 1440,
        } * i64::from(self.every);
        let skip = ((now - at).num_minutes() / longest - 1).clamp(0, 10_000_000);
        let mut t = u32::try_from(skip).ok().and_then(|n| self.step(at, n)).filter(|t| begun(*t)).unwrap_or(at);
        while let Some(n) = self.next(t).filter(|n| begun(*n)) {
            t = n;
        }
        t
    }

    /// 这一次从什么时候算开始:按天以上的从当天零点
    fn start(&self, at: NaiveDateTime) -> NaiveDateTime {
        if self.unit.within_day() { at } else { at.date().and_time(NaiveTime::MIN) }
    }
}

/// 任务的时间安排
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct When {
    pub due: Option<NaiveDate>,
    pub time: Option<NaiveTime>,
    pub repeat: Option<Repeat>,
    /// 提前几分钟提醒,从小到大
    pub remind: Vec<i64>,
}

impl When {
    pub fn of(t: &Task) -> When {
        When { due: t.due, time: t.time, repeat: t.repeat, remind: t.remind.clone() }
    }

    /// 钟点、循环、提醒都要有日期;按小时、分钟循环要有钟点。缺的补上
    pub fn tidy(mut self, now: NaiveDateTime) -> When {
        let needs_time = self.repeat.is_some_and(|r| r.unit.within_day());
        if self.due.is_none() {
            if self.time.is_none() && self.repeat.is_none() && self.remind.is_empty() {
                return self;
            }
            self.due = Some(now.date());
        }
        if needs_time && self.time.is_none() {
            self.time = Some(minute(now).time());
        }
        self.repeat = self.repeat.zip(self.due).map(|(r, d)| r.from(d));
        self.remind.sort_unstable();
        self.remind.dedup();
        self
    }

    /// 去掉日期:依附于它的也一起去掉
    pub fn none() -> When {
        When::default()
    }
}

pub fn minute(t: NaiveDateTime) -> NaiveDateTime {
    t.with_second(0).and_then(|t| t.with_nanosecond(0)).unwrap_or(t)
}

/// 毫秒时间戳 → 本地时间
pub fn local(ms: i64) -> NaiveDateTime {
    DateTime::from_timestamp_millis(ms).map_or(NaiveDateTime::MIN, |t| t.with_timezone(&Local).naive_local())
}

pub(crate) fn stamp(t: NaiveDateTime) -> String {
    t.format("%Y-%m-%dT%H:%M").to_string()
}
pub(crate) fn parse_stamp(s: &str) -> Option<NaiveDateTime> {
    NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").ok()
}
pub(crate) fn parse_time(s: &str) -> Option<NaiveTime> {
    NaiveTime::parse_from_str(s, "%H:%M").ok()
}
pub(crate) fn parse_remind(s: &str) -> Vec<i64> {
    let mut v: Vec<i64> = s.split(',').filter_map(|n| n.trim().parse().ok()).filter(|n| (0..=60 * 1440).contains(n)).collect();
    v.sort_unstable();
    v.dedup();
    v
}
pub(crate) fn remind_code(v: &[i64]) -> String {
    v.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

/// 提前多久:5 分钟、1 小时、2 天
pub fn span_text(min: i64) -> String {
    match min {
        m if m > 0 && m % (7 * 1440) == 0 => format!("{} 周", m / (7 * 1440)),
        m if m > 0 && m % 1440 == 0 => format!("{} 天", m / 1440),
        m if m > 0 && m % 60 == 0 => format!("{} 小时", m / 60),
        m => format!("{m} 分钟"),
    }
}

pub fn remind_text(min: i64) -> String {
    if min == 0 { "准时".into() } else { format!("提前 {}", span_text(min)) }
}

impl Task {
    /// 这一次的时间;没有钟点的按 `all_day` 算
    pub fn at(&self, all_day: NaiveTime) -> Option<NaiveDateTime> {
        Some(self.due?.and_time(self.time.unwrap_or(all_day)))
    }

    /// 过了时间还没做:有钟点的看钟点,没有的过了当天才算
    pub fn is_late(&self, now: NaiveDateTime) -> bool {
        !self.is_done()
            && match (self.due, self.time) {
                (Some(d), Some(t)) => d.and_time(t) < minute(now),
                (Some(d), None) => d < now.date(),
                _ => false,
            }
    }

    /// 是循环里的哪一次。子任务的完成状态记着它,换了一次就不算数了
    pub(crate) fn turn(&self) -> Option<String> {
        self.repeat?;
        Some(turn_of(self.due?, self.time))
    }

    /// 循环的下一次
    pub fn next_at(&self, all_day: NaiveTime) -> Option<NaiveDateTime> {
        self.repeat?.next(self.at(all_day)?)
    }
}

pub(crate) fn turn_of(d: NaiveDate, t: Option<NaiveTime>) -> String {
    match t {
        Some(t) => stamp(d.and_time(t)),
        None => crate::date_text(d),
    }
}

/// 循环的任务推到现在该做的那一次。返回有没有变
pub(crate) fn settle(t: &mut Task, now: NaiveDateTime, all_day: NaiveTime) -> bool {
    let (Some(r), Some(at)) = (t.repeat, t.at(all_day)) else { return false };
    let mut to = at;
    if let Some(done) = t.done {
        let Some(next) = r.next(at) else { return false };
        // 做完了的保持"已完成",直到下一次开始;下一次的提醒先到的话提前露出来
        let done = local(done);
        let called = t.remind.iter().map(|m| next - Duration::minutes(*m)).any(|w| w > done && w <= now);
        if !called && r.start(next) > now {
            return false;
        }
        to = next;
    }
    to = r.latest(to, now);
    if to == at && t.done.is_none() {
        return false;
    }
    move_to(t, to);
    true
}

fn move_to(t: &mut Task, to: NaiveDateTime) {
    t.due = Some(to.date());
    if t.time.is_some() {
        t.time = Some(to.time());
    }
    t.done = None;
    for s in &mut t.steps {
        s.done = false;
    }
}

/// 该弹出的一条提醒
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alert {
    pub task: String,
    /// 提醒的是哪一次
    pub on: NaiveDateTime,
    /// 本该什么时候提醒
    pub fired: NaiveDateTime,
}

/// 往后依次是:这一次(没做完时)、下一次……
fn turns(t: &Task, all_day: NaiveTime) -> impl Iterator<Item = NaiveDateTime> + use<> {
    let repeat = t.repeat;
    let mut at = t.at(all_day);
    if t.is_done() {
        at = at.and_then(|a| repeat?.next(a));
    }
    std::iter::successors(at, move |a| repeat?.next(*a)).take(LOOK_AHEAD)
}

/// 任务现在有没有该弹出的提醒。错过了好几个时只要最近的一个
pub fn alert(t: &Task, now: NaiveDateTime, all_day: NaiveTime) -> Option<Alert> {
    if let Some(s) = t.snooze.filter(|_| !t.is_done()) {
        // 推迟之后只等推迟的时间
        let on = t.at(all_day).unwrap_or(s);
        if s <= now {
            return Some(Alert { task: t.id.clone(), on, fired: s });
        }
    }
    let far = Duration::minutes(*t.remind.last()?);
    let mut best: Option<Alert> = None;
    for on in turns(t, all_day).take_while(|on| *on - far <= now) {
        for m in &t.remind {
            let fired = on - Duration::minutes(*m);
            if fired <= now && t.ack.is_none_or(|a| fired > a) && best.as_ref().is_none_or(|b| fired > b.fired) {
                best = Some(Alert { task: t.id.clone(), on, fired });
            }
        }
    }
    best
}

/// 下一次提醒在什么时候(还没到的)
pub fn next_alert(t: &Task, now: NaiveDateTime, all_day: NaiveTime) -> Option<NaiveDateTime> {
    let snooze = t.snooze.filter(|s| !t.is_done() && *s > now);
    let far = t.remind.last().map(|m| Duration::minutes(*m));
    let mut best = snooze;
    if let Some(far) = far {
        for on in turns(t, all_day) {
            if best.is_some_and(|b| on - far >= b) {
                break;
            }
            for m in &t.remind {
                let fired = on - Duration::minutes(*m);
                if fired > now && best.is_none_or(|b| fired < b) {
                    best = Some(fired);
                }
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::{Fake, draft};
    use crate::{INBOX, Model};

    fn t(s: &str) -> NaiveDateTime {
        parse_stamp(s).unwrap()
    }
    fn nine() -> NaiveTime {
        NaiveTime::from_hms_opt(9, 0, 0).unwrap()
    }
    fn ms(s: &str) -> i64 {
        t(s).and_local_timezone(Local).unwrap().timestamp_millis()
    }

    #[test]
    fn repeat_steps() {
        let next = |r: &str, from: &str, n: usize| {
            let r = Repeat::parse(r).unwrap();
            (0..n).scan(t(from), |at, _| {
                *at = r.next(*at)?;
                Some(stamp(*at))
            })
            .collect::<Vec<_>>()
        };
        assert_eq!(next("1M26", "2026-12-26T09:00", 2), ["2027-01-26T09:00", "2027-02-26T09:00"]);
        // 月底:没有 31 号的月份用最后一天,之后回到 31 号
        assert_eq!(next("1M31", "2027-01-31T09:00", 3), ["2027-02-28T09:00", "2027-03-31T09:00", "2027-04-30T09:00"]);
        assert_eq!(next("1y29", "2028-02-29T09:00", 4)[3], "2032-02-29T09:00");
        assert_eq!(next("90m", "2026-12-26T23:00", 1), ["2026-12-27T00:30"]);
        assert_eq!(next("2h", "2026-12-26T23:00", 1), ["2026-12-27T01:00"]);
        assert_eq!(next("3d", "2026-12-30T08:00", 1), ["2027-01-02T08:00"]);
        assert_eq!(next("2w", "2026-12-26T08:00", 1), ["2027-01-09T08:00"]);
        for s in ["", "d", "0d", "1000d", "3", "3x", "天"] {
            assert_eq!(Repeat::parse(s), None, "{s}");
        }
        for s in ["15m", "2h", "1d", "1w", "1M31", "1y29"] {
            assert_eq!(Repeat::parse(s).unwrap().code(), s);
        }
        assert_eq!(Repeat::new(1, Unit::Month).text(), "每月");
        assert_eq!(Repeat::new(3, Unit::Month).text(), "每 3 个月");
        assert_eq!(Repeat::new(1, Unit::Hour).text(), "每小时");
    }

    /// 直接跳到最近一次,和一次一次走的结果一样
    #[test]
    fn latest_is_exact() {
        for r in ["7m", "5h", "1d", "3d", "2w", "1M31", "5M30", "1y29"] {
            let r = Repeat::parse(r).unwrap();
            let from = t("2024-01-31T10:00");
            for now in ["2024-01-31T09:00", "2024-02-29T10:00", "2025-03-30T23:59", "2026-12-26T00:00"].map(t) {
                let mut slow = from;
                while let Some(n) = r.next(slow).filter(|n| r.start(*n) <= now) {
                    slow = n;
                }
                assert_eq!(r.latest(from, now), slow, "{r:?} {now}");
            }
        }
    }

    fn one(w: When, now: &str) -> Fake {
        let mut f = Fake::at(t(now));
        f.task("a", draft("A", INBOX), 1);
        for s in ["s0", "s1"] {
            let e = f.model().add_step(s, "a", s, 1);
            f.put(e);
        }
        let e = f.model().set_when("a", w, t(now));
        f.put(e);
        f
    }
    fn when(due: &str, time: Option<&str>, repeat: Option<&str>, remind: &[i64]) -> When {
        When {
            due: due.parse().ok(),
            time: time.and_then(parse_time),
            repeat: repeat.and_then(Repeat::parse),
            remind: remind.to_vec(),
        }
    }
    fn state(m: &Model) -> (String, bool, usize) {
        let t = m.task("a").unwrap();
        (turn_of(t.due.unwrap(), t.time), t.is_done(), t.progress().0)
    }

    /// 每天的任务:今天做完了,明天又变成没做,子任务也是
    #[test]
    fn daily_comes_back() {
        let mut f = one(when("2026-12-26", None, Some("1d"), &[]), "2026-12-26T08:00");
        let e = f.model().set_step_done("a", "s0", true);
        f.put(e);
        let e = f.model().set_done("a", true, ms("2026-12-26T20:00"));
        f.put(e);
        f.now = t("2026-12-26T23:59");
        assert_eq!(state(&f.model()), ("2026-12-26".into(), true, 1));
        f.now = t("2026-12-27T00:00");
        assert_eq!(state(&f.model()), ("2026-12-27".into(), false, 0));
        // 隔了几天才打开、昨天做了一半的,也是今天的那一次
        let e = f.model().set_step_done("a", "s1", true);
        f.put(e);
        assert_eq!(state(&f.model()).2, 1);
        f.now = t("2026-12-30T07:00");
        assert_eq!(state(&f.model()), ("2026-12-30".into(), false, 0));
        // 今天不做:明天再说
        let e = f.model().skip("a", None, f.now);
        f.put(e);
        assert_eq!(state(&f.model()), ("2026-12-31".into(), false, 0));
        f.now = t("2026-12-31T07:00");
        assert_eq!(state(&f.model()), ("2026-12-31".into(), false, 0));
    }

    #[test]
    fn monthly_and_hourly() {
        let mut f = one(when("2026-12-26", None, Some("1M"), &[]), "2026-12-26T08:00");
        f.now = t("2027-01-20T08:00");
        assert_eq!(state(&f.model()).0, "2026-12-26", "没做的留着，显示已过期");
        f.now = t("2027-01-26T08:00");
        assert_eq!(state(&f.model()).0, "2027-01-26");

        let mut f = one(when("2026-12-26", Some("10:00"), Some("2h"), &[]), "2026-12-26T08:00");
        let e = f.model().set_done("a", true, ms("2026-12-26T10:05"));
        f.put(e);
        f.now = t("2026-12-26T11:59");
        assert!(state(&f.model()).1);
        f.now = t("2026-12-26T12:00");
        assert_eq!(state(&f.model()), ("2026-12-26T12:00".into(), false, 0));
        f.now = t("2026-12-27T01:30");
        assert_eq!(state(&f.model()).0, "2026-12-27T00:00");
        // 一点点往前推,和隔很久再推,结果一样
        let mut m = f.model();
        for h in ["2026-12-27T02:00", "2026-12-27T07:10", "2026-12-28T05:00"] {
            m.settle(t(h), nine());
            f.now = t(h);
            assert_eq!(m, f.model());
        }
    }

    fn fired(m: &Model, now: &str) -> Option<(String, String)> {
        alert(m.task("a").unwrap(), t(now), nine()).map(|a| (stamp(a.fired), stamp(a.on)))
    }

    #[test]
    fn alerts() {
        let at = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        let mut f = one(when("2026-12-26", Some("15:00"), None, &[5, 60, 1440]), "2026-12-26T08:00");
        let m = f.model();
        assert_eq!(fired(&m, "2026-12-26T13:59"), None, "设置时已经过了的不补");
        assert_eq!(next_alert(m.task("a").unwrap(), t("2026-12-26T08:00"), nine()), Some(t("2026-12-26T14:00")));
        assert_eq!(fired(&m, "2026-12-26T14:00"), at("2026-12-26T14:00", "2026-12-26T15:00"));
        // 关着电脑错过了:只提醒最近的一个
        assert_eq!(fired(&m, "2026-12-27T10:00"), at("2026-12-26T14:55", "2026-12-26T15:00"));
        // 知道了
        let m = f.put(Model::dismiss("a", t("2026-12-26T14:01")));
        assert_eq!(fired(&m, "2026-12-26T14:30"), None);
        assert_eq!(fired(&m, "2026-12-26T14:55"), at("2026-12-26T14:55", "2026-12-26T15:00"));
        // 推迟:到点再来;做完了就不来了
        let m = f.put(Model::snooze("a", t("2026-12-26T14:56"), t("2026-12-26T15:26")));
        assert_eq!(fired(&m, "2026-12-26T15:25"), None);
        assert_eq!(next_alert(m.task("a").unwrap(), t("2026-12-26T15:00"), nine()), Some(t("2026-12-26T15:26")));
        assert_eq!(fired(&m, "2026-12-26T15:26"), at("2026-12-26T15:26", "2026-12-26T15:00"));
        let e = m.set_done("a", true, ms("2026-12-26T15:27"));
        let m = f.put(e);
        assert_eq!(fired(&m, "2026-12-26T15:30"), None);
        assert_eq!(next_alert(m.task("a").unwrap(), t("2026-12-26T15:30"), nine()), None);

        // 没有钟点:按设置里的时间
        let f = one(when("2026-12-28", None, None, &[1440]), "2026-12-26T08:00");
        assert_eq!(fired(&f.model(), "2026-12-27T08:59"), None);
        assert_eq!(fired(&f.model(), "2026-12-27T09:00"), at("2026-12-27T09:00", "2026-12-28T09:00"));
    }

    #[test]
    fn repeating_alerts() {
        let at = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        let mut f = one(when("2026-12-26", Some("15:00"), Some("1d"), &[0, 30]), "2026-12-26T08:00");
        f.now = t("2026-12-26T15:00");
        assert_eq!(fired(&f.model(), "2026-12-26T15:00"), at("2026-12-26T15:00", "2026-12-26T15:00"));
        // 今天不做 → 明天再提醒
        let e = f.model().skip("a", None, f.now);
        let m = f.put(e);
        assert_eq!(fired(&m, "2026-12-26T23:00"), None);
        f.now = t("2026-12-27T14:30");
        assert_eq!(fired(&f.model(), "2026-12-27T14:30"), at("2026-12-27T14:30", "2026-12-27T15:00"));
        // 做完了:同一天的下一个提醒也不来
        let e = f.model().set_done("a", true, ms("2026-12-27T14:31"));
        f.put(e);
        f.now = t("2026-12-27T15:00");
        assert_eq!(fired(&f.model(), "2026-12-27T15:00"), None);
        assert_eq!(next_alert(f.model().task("a").unwrap(), f.now, nine()), Some(t("2026-12-28T14:30")));
        // 隔天早上打开:昨天错过的不再追着提醒
        f.now = t("2026-12-30T08:00");
        assert_eq!(fired(&f.model(), "2026-12-30T08:00"), None);

        // 每天、提前一天提醒:做完今天的不会马上跳到明天
        let mut f = one(when("2026-12-26", Some("14:00"), Some("1d"), &[1440]), "2026-12-26T08:00");
        f.now = t("2026-12-26T15:00");
        assert_eq!(fired(&f.model(), "2026-12-26T15:00"), at("2026-12-26T14:00", "2026-12-27T14:00"));
        let e = f.model().set_done("a", true, ms("2026-12-26T15:00"));
        let m = f.put(e);
        assert_eq!(state(&m), ("2026-12-26T14:00".into(), true, 0));

        // 每月、提前两天提醒:上个月的做完了,提醒一到就露出来
        let mut f = one(when("2026-12-26", None, Some("1M"), &[2 * 1440]), "2026-12-26T08:00");
        let e = f.model().set_done("a", true, ms("2026-12-26T10:00"));
        f.put(e);
        f.now = t("2027-01-24T08:59");
        assert!(state(&f.model()).1);
        f.now = t("2027-01-24T09:00");
        assert_eq!(state(&f.model()), ("2027-01-26".into(), false, 0));
        assert_eq!(fired(&f.model(), "2027-01-24T09:00"), at("2027-01-24T09:00", "2027-01-26T09:00"));
    }

    #[test]
    fn tidy_fills_in() {
        let now = t("2026-12-26T14:23");
        let w = When { repeat: Some(Repeat::new(2, Unit::Hour)), ..When::default() }.tidy(now);
        assert_eq!((w.due, w.time), (Some(now.date()), Some(now.time())));
        let w = When { repeat: Some(Repeat::new(1, Unit::Month)), due: "2027-01-31".parse().ok(), ..When::default() }.tidy(now);
        assert_eq!((w.repeat.unwrap().code().as_str(), w.time), ("1M31", None));
        let w = When { remind: vec![60, 5, 60], ..When::default() }.tidy(now);
        assert_eq!((w.due, w.remind), (Some(now.date()), vec![5, 60]));
        assert_eq!(When::none().tidy(now), When::none());
        assert_eq!([0, 5, 60, 120, 1440, 10080].map(remind_text), ["准时", "提前 5 分钟", "提前 1 小时", "提前 2 小时", "提前 1 天", "提前 1 周"]);
    }
}
