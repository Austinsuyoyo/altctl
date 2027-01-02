//! The rules. Pure functions of the time, the accounts and the calendar: no files, no network, no platform names.
//!
//! A limit of a day or more is a long one. The owner of an account needs what is left of it, so the caps of the week
//! protect it. A shorter one is empty again soon; its cap leaves the owner some of it during work.

use crate::platform::Span;
use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan};
use serde::Serialize;

const DAY: i64 = 24 * 60;
const WEEK: SignedDuration = SignedDuration::from_hours(7 * 24);
/// An older reading no longer proves that the owner of an account has quota left. Only the fallback goes on without one.
pub const STALE_AFTER: SignedDuration = SignedDuration::from_mins(15);
/// Between two moves that nothing forced.
pub const COOLDOWN: SignedDuration = SignedDuration::from_mins(5);
/// Points under every cap that an unforced move needs, so that the target is not left again at once.
pub const ROOM: f64 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Usual,
    /// Where to wait when no account may be used.
    Fallback,
    /// Only the user chooses it.
    Manual,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Caps {
    /// For the short limits.
    pub five_hour: f64,
    /// Used instead of `five_hour` while the window reaches into working hours.
    pub five_hour_work: f64,
    /// For the long limits.
    pub weekly: f64,
}

/// When a step starts. The week of an account goes from one weekly reset to the next, whatever day that is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Start {
    Reset,
    /// Every weekday and time comes once between two resets.
    Day(Weekday, Time),
    /// This many days before the day of the next reset.
    Before(i64, Time),
}

/// Changes caps from a moment of the week on. The caps that it does not name stay as they were.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub from: Start,
    pub five_hour: Option<f64>,
    pub five_hour_work: Option<f64>,
    pub weekly: Option<f64>,
}

impl Step {
    pub fn caps(&self) -> [Option<f64>; 3] {
        [self.five_hour, self.five_hour_work, self.weekly]
    }

    fn after(&self, old: Caps) -> Caps {
        Caps {
            five_hour: self.five_hour.unwrap_or(old.five_hour),
            five_hour_work: self.five_hour_work.unwrap_or(old.five_hour_work),
            weekly: self.weekly.unwrap_or(old.weekly),
        }
    }
}

/// The caps from this moment to the next stage, or to the reset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    /// `Timestamp::MIN`: nobody knows when the week started.
    pub from: Timestamp,
    pub caps: Caps,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Limits {
    pub caps: Caps,
    /// In any order.
    pub steps: Vec<Step>,
}

impl Limits {
    /// The caps right after a reset.
    pub fn first(&self) -> Caps {
        self.steps.iter().filter(|s| s.from == Start::Reset).fold(self.caps, |caps, s| s.after(caps))
    }

    /// The week that ends at `resets_at`, in the order of the time. Of a longer limit it is the last one.
    /// `early`: the days before the reset count from one day earlier.
    pub fn week(&self, resets_at: Timestamp, early: bool, calendar: &Calendar) -> Vec<Stage> {
        let start = resets_at.saturating_sub(WEEK).unwrap_or(Timestamp::MIN);
        let later = self.steps.iter().filter(|s| s.from != Start::Reset);
        let mut later: Vec<(Timestamp, &Step)> = later.map(|s| (calendar.start(s.from, start, resets_at, early), s)).collect();
        later.sort_by_key(|(at, _)| *at);
        let mut last = Stage { from: start, caps: self.first() };
        let mut stages = Vec::new();
        for (from, step) in later.into_iter().filter(|(at, _)| *at < resets_at) {
            if from > last.from {
                stages.push(last);
            }
            last = Stage { from, caps: step.after(last.caps) };
        }
        stages.push(last);
        stages
    }

    /// When each of the steps starts in the week that ends at `resets_at`. None: not in this week.
    pub fn starts(&self, resets_at: Timestamp, early: bool, calendar: &Calendar) -> Vec<Option<Timestamp>> {
        let start = resets_at.saturating_sub(WEEK).unwrap_or(Timestamp::MIN);
        self.steps.iter().map(|s| Some(calendar.start(s.from, start, resets_at, early)).filter(|at| *at < resets_at)).collect()
    }
}

#[derive(Clone, Debug)]
pub struct Account {
    pub id: String,
    pub role: Role,
    /// None: there are no rules for this account, so nothing protects its limits.
    pub limits: Option<Limits>,
    pub login_ok: bool,
    pub read_at: Option<Timestamp>,
    /// The last request for the usage failed, so more may be used by now than the reading says.
    pub blind: bool,
    /// The shortest first.
    pub spans: Vec<Span>,
    pub full_reset: bool,
}

#[derive(Clone, Debug)]
pub struct Calendar {
    pub tz: TimeZone,
    pub work_days: Vec<Weekday>,
    pub work_start: Time,
    pub work_end: Time,
    pub holidays: Vec<Date>,
}

impl Calendar {
    fn at(&self, date: Date, time: Time) -> Timestamp {
        self.tz.to_timestamp(date.to_datetime(time)).unwrap_or(Timestamp::MAX)
    }

    fn date(&self, at: Timestamp) -> Date {
        at.to_zoned_datetime(self.tz.clone()).date()
    }

    fn touches_work(&self, from: Timestamp, to: Timestamp) -> bool {
        let last = self.date(to);
        let mut day = self.date(from);
        while day <= last {
            if self.work_days.contains(&day.weekday())
                && !self.holidays.contains(&day)
                && from < self.at(day, self.work_end)
                && self.at(day, self.work_start) < to
            {
                return true;
            }
            day = day.saturating_add(1.day());
        }
        false
    }

    /// When this comes in the week from `start` to `end`. Never before `start`, but maybe after `end`.
    fn start(&self, from: Start, start: Timestamp, end: Timestamp, early: bool) -> Timestamp {
        match from {
            Start::Reset => start,
            Start::Day(day, time) => {
                let days = (0..=7).map(|n: i64| self.date(start).saturating_add(n.days())).filter(|d| d.weekday() == day);
                // The change to summer time can leave out the time of the reset itself. That is the start too.
                days.map(|d| self.at(d, time)).find(|at| (start..end).contains(at)).unwrap_or(start)
            }
            Start::Before(days, time) => self.at(self.date(end).saturating_sub((days + i64::from(early)).days()), time).max(start),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Block {
    Manual,
    LoginNeeded,
    NoReading,
    StaleReading,
    /// The limit of this many minutes is at its cap.
    Cap(i64),
}

/// How much of a limit is used, and how much may be.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Limit {
    pub minutes: i64,
    pub used: f64,
    pub cap: f64,
    pub resets_at: Option<Timestamp>,
}

impl Limit {
    pub fn is_long(&self) -> bool {
        self.minutes >= DAY
    }

    /// The server stops the account at 100%, whatever its cap is. A blind account gets some points more: that is what
    /// it can use until the next answer.
    fn is_running_out(&self, blind: bool) -> bool {
        let points = match (blind, self.is_long()) {
            (false, _) => 1.0,
            (true, true) => 2.0,
            (true, false) => 5.0,
        };
        self.used + points >= 100.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Verdict {
    pub id: String,
    pub role: Role,
    /// The shortest first. Empty: nobody could read them yet.
    pub limits: Vec<Limit>,
    /// The caps of the whole week. Empty: there are no rules for this account.
    #[serde(skip)]
    pub week: Vec<Stage>,
    pub block: Option<Block>,
    /// So little is left that the server may stop this account before altctl sees it.
    pub running_out: bool,
}

impl Verdict {
    /// The limit that the owner needs most.
    pub fn long(&self) -> Option<&Limit> {
        self.limits.iter().rfind(|l| l.is_long())
    }

    /// The limit that the block is about, or else the longest one.
    pub fn blocking(&self) -> Option<&Limit> {
        let at_cap = self.limits.iter().find(|l| self.block == Some(Block::Cap(l.minutes)));
        at_cap.or(self.limits.last())
    }

    /// Not only at a cap: the server itself allows no more.
    pub fn is_used_up(&self) -> bool {
        self.limits.iter().any(|l| l.used >= 100.0)
    }

    /// When a reset or the next step of its week makes an account usable that is at a cap now.
    pub fn free_at(&self, now: Timestamp) -> Option<Timestamp> {
        let limit = self.limits.iter().find(|l| self.block == Some(Block::Cap(l.minutes)))?;
        let step = self.week.iter().filter(|s| limit.is_long() && s.from > now && s.caps.weekly > limit.used).map(|s| s.from).min();
        step.into_iter().chain(limit.resets_at).min()
    }

    pub fn has_room(&self) -> bool {
        !self.running_out && self.limits.iter().all(|l| l.used + ROOM <= l.cap)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Why {
    /// The active account is the best one.
    Best,
    /// The user chose this account.
    Held,
    /// This platform has no rules: only the user chooses.
    ByHand,
    /// A better account exists, but the last move was a moment ago.
    CoolingDown,
    /// The target's week resets sooner.
    SoonerReset,
    /// The active account is almost empty, and another one has room.
    RunningOut,
    /// The active account may not be used now.
    ActiveBlocked,
    /// No account may be used: wait on the fallback, never on another one.
    WaitOnFallback,
    /// No account may be used, and no fallback can take over.
    Stuck,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Decision {
    /// The account to move to. None: stay.
    pub switch_to: Option<String>,
    pub why: Why,
    /// Every account, in the order in which they are preferred.
    pub verdicts: Vec<Verdict>,
}

pub struct Input<'a> {
    pub now: Timestamp,
    pub calendar: &'a Calendar,
    pub accounts: &'a [Account],
    pub active: Option<&'a str>,
    pub last_switch: Option<Timestamp>,
    pub hold: Option<&'a str>,
}

/// The limit as it is now: a reset that passed since the reading empties it.
pub fn current(span: &Span, now: Timestamp) -> Limit {
    let mut limit = Limit { minutes: span.minutes, used: span.used, cap: 100.0, resets_at: span.resets_at };
    if let Some(at) = span.resets_at.filter(|at| *at <= now) {
        limit.used = 0.0;
        // Only a long one repeats at a fixed time; the next short one starts with the next message.
        limit.resets_at = limit.is_long().then(|| {
            let period = span.minutes * 60;
            at + SignedDuration::from_secs(period * (now.duration_since(at).as_secs() / period + 1))
        });
    }
    limit
}

pub fn judge(account: &Account, now: Timestamp, calendar: &Calendar) -> Verdict {
    let mut limits: Vec<Limit> = account.spans.iter().map(|s| current(s, now)).collect();
    let long = limits.iter().rfind(|l| l.is_long()).cloned();
    let mut week = Vec::new();
    if let Some(rules) = &account.limits {
        // A saved full reset gives the days before the reset one more day: there is twice as much to use.
        let ends = long.as_ref().and_then(|l| l.resets_at);
        week = ends.map_or_else(|| vec![Stage { from: Timestamp::MIN, caps: rules.first() }], |at| rules.week(at, account.full_reset, calendar));
        let caps = week.iter().rfind(|s| s.from <= now).map_or_else(|| rules.first(), |s| s.caps);
        for limit in &mut limits {
            let end = limit.resets_at.unwrap_or(Timestamp::MAX).min(now + SignedDuration::from_mins(limit.minutes));
            limit.cap = match limit.is_long() {
                true => caps.weekly,
                false if calendar.touches_work(now, end) => caps.five_hour_work.min(caps.five_hour),
                false => caps.five_hour,
            };
        }
    }
    let stale = account.read_at.is_none_or(|at| now.duration_since(at) > STALE_AFTER);
    // Under the rules, without a long limit nobody knows what is left for the owner.
    let unknown = limits.is_empty() || (account.limits.is_some() && long.is_none());
    let block = if !account.login_ok {
        Some(Block::LoginNeeded)
    } else if account.role == Role::Manual {
        Some(Block::Manual)
    } else if account.role == Role::Usual && unknown {
        Some(Block::NoReading)
    } else if account.role == Role::Usual && stale {
        Some(Block::StaleReading)
    } else {
        limits.iter().rfind(|l| l.used >= l.cap).map(|l| Block::Cap(l.minutes))
    };
    // A saved reset is spent at 100% of the week, and then the account goes on.
    let running_out = limits.iter().any(|l| l.is_running_out(account.blind) && !(account.full_reset && l.is_long()));
    Verdict { id: account.id.clone(), role: account.role, limits, week, block, running_out }
}

/// What is left of a week that resets first is lost first.
fn end(v: &Verdict) -> Timestamp {
    v.long().and_then(|l| l.resets_at).unwrap_or(Timestamp::MAX)
}

/// Every account, in the order in which they are preferred: the one whose long limit resets first.
fn rank(accounts: &[Account], now: Timestamp, calendar: &Calendar) -> Vec<Verdict> {
    let mut verdicts: Vec<Verdict> = accounts.iter().map(|a| judge(a, now, calendar)).collect();
    verdicts.sort_by(|a, b| end(a).cmp(&end(b)).then_with(|| a.id.cmp(&b.id)));
    verdicts
}

/// For a platform without rules: how its accounts are, and no choice.
pub fn describe(accounts: &[Account], now: Timestamp, calendar: &Calendar) -> Decision {
    Decision { switch_to: None, why: Why::ByHand, verdicts: rank(accounts, now, calendar) }
}

pub fn decide(input: &Input) -> Decision {
    let verdicts = rank(input.accounts, input.now, input.calendar);
    let (switch_to, why) = choose(input, &verdicts);
    Decision { switch_to, why, verdicts }
}

/// What comes after the active account, once it is at a cap. A hold lasts longer than that, but it ends too.
pub fn next(input: &Input, decision: &Decision) -> (Option<String>, Why) {
    let mut verdicts = decision.verdicts.clone();
    for v in verdicts.iter_mut().filter(|v| input.active == Some(v.id.as_str()) && v.block.is_none()) {
        v.block = Some(Block::Cap(v.limits.last().map_or(0, |l| l.minutes)));
    }
    choose(&Input { hold: None, ..*input }, &verdicts)
}

fn choose(input: &Input, verdicts: &[Verdict]) -> (Option<String>, Why) {
    let find = |id: &str| verdicts.iter().find(|v| v.id == id);
    let is_active = |v: &Verdict| input.active == Some(v.id.as_str());
    let go = |v: &Verdict| if is_active(v) { None } else { Some(v.id.clone()) };

    // The user knows about the caps, and chose this account in spite of them. So only an account that cannot work ends it.
    let may_hold = |v: &&Verdict| v.block != Some(Block::LoginNeeded) && !v.is_used_up();
    if let Some(held) = input.hold.and_then(find).filter(may_hold) {
        return (go(held), Why::Held);
    }
    let usable = || verdicts.iter().filter(|v| v.block.is_none());
    if let Some(active) = input.active.and_then(find).filter(|v| v.block.is_none()) {
        if active.running_out
            && let Some(v) = usable().find(|v| v.has_room())
        {
            return (Some(v.id.clone()), Why::RunningOut);
        }
        // Not one that resets at the same time: a move may cost the user a restart.
        let better = usable().take_while(|v| end(v) < end(active)).find(|v| v.has_room());
        return match better {
            None => (None, Why::Best),
            Some(_) if input.last_switch.is_some_and(|at| input.now.duration_since(at) < COOLDOWN) => (None, Why::CoolingDown),
            Some(v) => (Some(v.id.clone()), Why::SoonerReset),
        };
    }
    if let Some(v) = usable().find(|v| v.has_room()).or_else(|| usable().next()) {
        return (Some(v.id.clone()), Why::ActiveBlocked);
    }
    let fallback = || verdicts.iter().filter(|v| v.role == Role::Fallback && v.block != Some(Block::LoginNeeded));
    match fallback().find(|v| is_active(v)).or_else(|| fallback().next()) {
        Some(v) => (go(v), Why::WaitOnFallback),
        None => (None, Why::Stuck),
    }
}
