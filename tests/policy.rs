use altctl::config::Config;
use altctl::platform::Span;
use altctl::policy::{Account, Block, Calendar, Caps, Decision, Input, Limit, Limits, Start, Step, Verdict, Why, decide, describe, judge};
use jiff::civil::{DateTime, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

const EXAMPLE: &str = include_str!("../config.example.toml");
const OWN: &str = "me@example.com";
const FIXED: &str = "work@example.com";
const FRIDAY: &str = "friday@example.com";
const SATURDAY: &str = "saturday@example.com";
const MANUAL: &str = "private@example.com";
/// The next weekly reset after Sunday 2027-01-10 13:00, a week without holidays.
const RESETS: [(&str, &str); 5] = [
    (OWN, "2027-01-17T13:00"),
    (FIXED, "2027-01-11T18:00"),
    (FRIDAY, "2027-01-15T15:00"),
    (SATURDAY, "2027-01-16T07:00"),
    (MANUAL, "2027-01-12T16:00"),
];

fn t(s: &str) -> Timestamp {
    s.parse::<DateTime>().unwrap().to_zoned_datetime(TimeZone::get("Asia/Taipei").unwrap()).unwrap().timestamp()
}

fn mins(n: i64) -> SignedDuration {
    SignedDuration::from_mins(n)
}

fn config() -> Config {
    Config::parse(EXAMPLE).unwrap()
}

/// An unused account that was read at `now`; its week resets at the first slot after `now`.
fn account(email: &str, now: Timestamp) -> Account {
    let (role, limits) = config().rules_for("claude", email);
    let mut reset = t(RESETS.iter().find(|r| r.0 == email).unwrap().1);
    while reset <= now {
        reset += SignedDuration::from_hours(168);
    }
    while reset - SignedDuration::from_hours(168) > now {
        reset -= SignedDuration::from_hours(168);
    }
    Account {
        id: email.into(),
        role,
        limits: Some(limits),
        login_ok: true,
        read_at: Some(now),
        blind: false,
        spans: vec![span(SHORT, 0.0, None), span(WEEK, 0.0, Some(reset))],
        full_reset: false,
    }
}

fn used(email: &str, now: Timestamp, five: f64, week: f64) -> Account {
    let mut a = account(email, now);
    (a.spans[0].used, a.spans[1].used) = (five, week);
    a
}

const SHORT: i64 = 300;
const WEEK: i64 = 7 * 1440;

fn span(minutes: i64, used: f64, resets_at: Option<Timestamp>) -> Span {
    Span { minutes, used, resets_at }
}

fn steps(a: &mut Account) -> &mut Vec<Step> {
    &mut a.limits.as_mut().unwrap().steps
}

fn limit(v: &Verdict, minutes: i64) -> &Limit {
    v.limits.iter().find(|l| l.minutes == minutes).unwrap()
}

/// The caps of the week and of 5 hours.
fn caps(v: &Verdict) -> (f64, f64) {
    (limit(v, WEEK).cap, limit(v, SHORT).cap)
}

fn verdict(a: &Account, now: Timestamp) -> Verdict {
    judge(a, now, &config().calendar)
}

fn pick(accounts: &[Account], active: &str, now: Timestamp) -> Decision {
    decide(&Input { now, calendar: &config().calendar, accounts, active: Some(active), last_switch: None, hold: None })
}

#[test]
fn accounts_follow_the_next_weekly_reset() {
    let table = [
        ("2027-01-10T13:00", [FIXED, FRIDAY, SATURDAY, OWN]),
        ("2027-01-11T17:59", [FIXED, FRIDAY, SATURDAY, OWN]),
        ("2027-01-11T18:00", [FRIDAY, SATURDAY, OWN, FIXED]),
        ("2027-01-15T14:59", [FRIDAY, SATURDAY, OWN, FIXED]),
        ("2027-01-15T15:00", [SATURDAY, OWN, FIXED, FRIDAY]),
        ("2027-01-16T06:59", [SATURDAY, OWN, FIXED, FRIDAY]),
        ("2027-01-16T07:00", [OWN, FIXED, FRIDAY, SATURDAY]),
        ("2027-01-17T12:59", [OWN, FIXED, FRIDAY, SATURDAY]),
        ("2027-01-17T13:00", [FIXED, FRIDAY, SATURDAY, OWN]),
    ];
    for (at, order) in table {
        let now = t(at);
        let accounts: Vec<Account> = RESETS.iter().map(|r| account(r.0, now)).collect();
        let decision = pick(&accounts, MANUAL, now);
        let got: Vec<&str> = decision.verdicts.iter().map(|v| v.id.as_str()).filter(|id| *id != MANUAL).collect();
        assert_eq!(got, order, "{at}");
        assert_eq!(decision.switch_to.as_deref(), Some(order[0]), "{at}");
    }
}

#[test]
fn a_countdown_step_starts_some_days_before_the_reset_day() {
    let cases = [
        (FRIDAY, 1, false, "2027-01-13T23:59", "2027-01-14T00:00", "2027-01-15T15:00"),
        (FRIDAY, 1, true, "2027-01-12T23:59", "2027-01-13T00:00", "2027-01-15T15:00"),
        (SATURDAY, 1, false, "2027-01-14T23:59", "2027-01-15T00:00", "2027-01-16T07:00"),
        (SATURDAY, 1, true, "2027-01-13T23:59", "2027-01-14T00:00", "2027-01-16T07:00"),
        (FRIDAY, 0, false, "2027-01-14T23:59", "2027-01-15T00:00", "2027-01-15T15:00"),
        (FRIDAY, 0, true, "2027-01-13T23:59", "2027-01-14T00:00", "2027-01-15T15:00"),
        (FRIDAY, 3, false, "2027-01-11T23:59", "2027-01-12T00:00", "2027-01-15T15:00"),
        (FRIDAY, 3, true, "2027-01-10T23:59", "2027-01-11T00:00", "2027-01-15T15:00"),
    ];
    for (email, days, full_reset, before, start, reset) in cases {
        let at = |s: &str| {
            let mut a = account(email, t(s));
            a.full_reset = full_reset;
            steps(&mut a)[0].from = Start::Before(days, Time::midnight());
            caps(&verdict(&a, t(s))).0
        };
        assert_eq!([at(before), at(start), at(reset)], [20.0, 100.0, 20.0], "{email} {before}");
    }
    // Seven days are the whole week, from one reset to the next.
    for at in ["2027-01-08T15:00", "2027-01-12T10:00", "2027-01-15T14:59"] {
        let mut a = account(FRIDAY, t(at));
        steps(&mut a)[0].from = Start::Before(7, Time::midnight());
        assert_eq!(caps(&verdict(&a, t(at))).0, 100.0, "{at}");
    }
    for at in ["2027-01-10T13:00", "2027-01-11T17:59"] {
        assert_eq!(caps(&verdict(&account(FIXED, t(at)), t(at))).0, 90.0);
    }
}

fn step(from: Start, weekly: f64) -> Step {
    Step { from, five_hour: None, five_hour_work: None, weekly: Some(weekly) }
}

fn day(day: Weekday, time: &str) -> Start {
    Start::Day(day, time.parse().unwrap())
}

/// The week of FIXED goes from Monday 18:00 to Monday 18:00, so Monday stands at both ends of it.
#[test]
fn a_week_has_as_many_steps_as_you_like() {
    use Weekday::{Friday, Monday, Wednesday};
    // Not in the order of the time.
    let all = vec![
        step(day(Friday, "18:00"), 90.0),
        step(day(Monday, "20:00"), 35.0),
        Step { five_hour_work: Some(20.0), weekly: None, ..step(day(Monday, "09:00"), 0.0) },
        step(Start::Reset, 30.0),
        step(day(Wednesday, "00:00"), 45.0),
        step(Start::Before(1, "12:00".parse().unwrap()), 80.0),
    ];
    let table = [
        ("2027-01-11T17:59", 80.0, 20.0),
        ("2027-01-11T18:00", 30.0, 40.0),
        ("2027-01-11T19:59", 30.0, 40.0),
        ("2027-01-11T20:00", 35.0, 40.0),
        ("2027-01-12T23:59", 35.0, 40.0),
        ("2027-01-13T00:00", 45.0, 40.0),
        ("2027-01-15T17:59", 45.0, 40.0),
        ("2027-01-15T18:00", 90.0, 40.0),
        ("2027-01-17T11:59", 90.0, 40.0),
        ("2027-01-17T12:00", 80.0, 40.0),
        ("2027-01-18T08:59", 80.0, 40.0),
        ("2027-01-18T09:00", 80.0, 20.0),
        ("2027-01-18T17:59", 80.0, 20.0),
        ("2027-01-18T18:00", 30.0, 40.0),
    ];
    for (at, weekly, work) in table {
        let mut a = account(FIXED, t(at));
        *steps(&mut a) = all.clone();
        // This window reaches into working hours at any time.
        let calendar = Calendar { work_days: vec![t(at).to_zoned_datetime(config().calendar.tz).weekday()], ..config().calendar };
        let calendar = Calendar { work_start: Time::midnight(), work_end: Time::MAX, holidays: Vec::new(), ..calendar };
        let v = judge(&a, t(at), &calendar);
        assert_eq!(caps(&v), (weekly, work), "{at}");
    }
}

#[test]
fn a_step_at_the_end_of_the_week_is_the_start_of_it() {
    let week = |steps: Vec<Step>| {
        let limits = Limits { caps: Caps { five_hour: 97.0, five_hour_work: 40.0, weekly: 20.0 }, steps };
        let week = limits.week(t("2027-01-18T18:00"), false, &config().calendar);
        week.iter().map(|s| (s.from, s.caps.weekly)).collect::<Vec<_>>()
    };
    let start = t("2027-01-11T18:00");
    assert_eq!(week(vec![]), [(start, 20.0)]);
    assert_eq!(week(vec![step(day(Weekday::Monday, "18:00"), 50.0)]), [(start, 50.0)]);
    assert_eq!(week(vec![step(day(Weekday::Monday, "17:59"), 50.0)]), [(start, 20.0), (t("2027-01-18T17:59"), 50.0)]);
    // Seven days before the day of the reset is before the week, and the evening of that day is after it.
    assert_eq!(week(vec![step(Start::Before(7, Time::midnight()), 50.0)]), [(start, 50.0)]);
    assert_eq!(week(vec![step(Start::Before(0, "18:00".parse().unwrap()), 50.0)]), [(start, 20.0)]);
    // Without a known reset only the first caps are sure.
    let mut a = account(FIXED, start);
    *steps(&mut a) = vec![step(day(Weekday::Monday, "18:00"), 100.0), step(Start::Reset, 30.0)];
    a.spans[1].resets_at = None;
    assert_eq!(caps(&verdict(&a, start)).0, 30.0);
}

#[test]
fn a_cap_is_reached_at_its_value() {
    let (tuesday, thursday, sunday) = (t("2027-01-12T20:00"), t("2027-01-14T20:00"), t("2027-01-10T20:00"));
    let cases = [
        (FRIDAY, tuesday, 0.0, 19.9, None),
        (FRIDAY, tuesday, 0.0, 20.0, Some(Block::Cap(WEEK))),
        (FRIDAY, thursday, 0.0, 99.9, None),
        (FRIDAY, thursday, 0.0, 100.0, Some(Block::Cap(WEEK))),
        (FIXED, sunday, 0.0, 89.9, None),
        (FIXED, sunday, 0.0, 90.0, Some(Block::Cap(WEEK))),
        (OWN, tuesday, 0.0, 99.9, None),
        (OWN, tuesday, 0.0, 100.0, Some(Block::Cap(WEEK))),
        (OWN, tuesday, 96.9, 0.0, None),
        (OWN, tuesday, 97.0, 0.0, Some(Block::Cap(SHORT))),
        (FRIDAY, tuesday, 96.9, 0.0, None),
        (FRIDAY, tuesday, 97.0, 0.0, Some(Block::Cap(SHORT))),
    ];
    for (email, now, five, week, block) in cases {
        assert_eq!(verdict(&used(email, now, five, week), now).block, block, "{email} 5h {five} 7d {week}");
    }
}

#[test]
fn a_window_that_reaches_into_work_has_the_low_cap() {
    // Without a running window, a new one would end five hours from now.
    let cases = [
        (FRIDAY, "2027-01-12T04:00", 97.0),
        (FRIDAY, "2027-01-12T04:01", 40.0),
        (FRIDAY, "2027-01-12T08:50", 40.0),
        (FRIDAY, "2027-01-12T17:59", 40.0),
        (FRIDAY, "2027-01-12T18:00", 97.0),
        (FRIDAY, "2027-01-16T10:00", 97.0),
        (FRIDAY, "2027-01-17T23:00", 97.0),
        (FRIDAY, "2027-01-18T04:01", 40.0),
        (FIXED, "2027-01-11T10:00", 40.0),
        (OWN, "2027-01-12T10:00", 97.0),
        // The last day uses the account up, also during work.
        (FRIDAY, "2027-01-14T10:00", 97.0),
        // A holiday, before the last day.
        (SATURDAY, "2027-01-01T10:00", 97.0),
    ];
    for (email, at, cap) in cases {
        let mut a = account(email, t(at));
        if at.starts_with("2027-01-01") {
            steps(&mut a).clear();
        }
        assert_eq!(caps(&verdict(&a, t(at))).1, cap, "{email} {at}");
    }
    let now = t("2027-01-12T06:00");
    let mut running = account(FRIDAY, now);
    running.spans[0] = span(SHORT, 50.0, Some(t("2027-01-12T09:00")));
    assert_eq!(verdict(&running, now).block, None, "it ends when work starts");
    running.spans[0] = span(SHORT, 50.0, Some(t("2027-01-12T09:01")));
    assert_eq!(verdict(&running, now).block, Some(Block::Cap(SHORT)));
}

#[test]
fn without_a_usable_account_it_waits_on_the_fallback() {
    let now = t("2027-01-12T20:00");
    let spent = [used(OWN, now, 97.0, 50.0), used(FRIDAY, now, 0.0, 20.0), used(SATURDAY, now, 0.0, 20.0), account(MANUAL, now)];
    for active in [FRIDAY, SATURDAY, MANUAL] {
        let d = pick(&spent, active, now);
        assert_eq!((d.switch_to.as_deref(), d.why), (Some(OWN), Why::WaitOnFallback), "{active}");
    }
    let d = pick(&spent, OWN, now);
    assert_eq!((d.switch_to, d.why), (None, Why::WaitOnFallback));

    let mut no_fallback = spent.to_vec();
    no_fallback[0].login_ok = false;
    let d = pick(&no_fallback, FRIDAY, now);
    assert_eq!((d.switch_to, d.why), (None, Why::Stuck));
}

#[test]
fn a_sooner_reset_takes_over_from_a_usable_account() {
    let now = t("2027-01-12T20:00");
    let accounts = [account(OWN, now), account(FRIDAY, now), account(SATURDAY, now)];
    let d = pick(&accounts, OWN, now);
    assert_eq!((d.switch_to.as_deref(), d.why), (Some(FRIDAY), Why::SoonerReset));
    assert_eq!(pick(&accounts, FRIDAY, now).why, Why::Best);

    let calendar = config().calendar;
    let after = |minutes| {
        decide(&Input { now, calendar: &calendar, accounts: &accounts, active: Some(OWN), last_switch: Some(now - mins(minutes)), hold: None }).why
    };
    assert_eq!((after(4), after(5)), (Why::CoolingDown, Why::SoonerReset));

    // At the same time, or nobody knows when: a move would gain nothing.
    for reset in [accounts[0].spans[1].resets_at, None] {
        let mut same = [account(OWN, now), account(FRIDAY, now), account(SATURDAY, now)];
        same.iter_mut().for_each(|a| a.spans[1].resets_at = reset);
        for active in [OWN, FRIDAY, SATURDAY] {
            assert_eq!(pick(&same, active, now).why, Why::Best, "{active} {reset:?}");
        }
    }

    // Two points under a cap are not worth an unforced move.
    let tight = [account(OWN, now), used(FRIDAY, now, 0.0, 18.0), used(SATURDAY, now, 95.0, 0.0)];
    assert_eq!(pick(&tight, OWN, now).why, Why::Best);
    // A forced move prefers an account with room and still takes one without.
    let blocked = [used(OWN, now, 97.0, 0.0), used(FRIDAY, now, 0.0, 18.0), account(SATURDAY, now)];
    assert_eq!(pick(&blocked, OWN, now).switch_to.as_deref(), Some(SATURDAY));
    assert_eq!(pick(&blocked[..2], OWN, now).switch_to.as_deref(), Some(FRIDAY));
}

/// The server stops an account at 100%, and altctl reads that only afterwards.
#[test]
fn an_account_is_left_before_the_server_stops_it() {
    let now = t("2027-01-14T20:00");
    let calendar = config().calendar;
    // FRIDAY resets first and may be used up; SATURDAY has room.
    let from = |five: f64, week: f64, change: &dyn Fn(&mut [Account; 2])| {
        let mut accounts = [used(FRIDAY, now, five, week), account(SATURDAY, now)];
        let all = Caps { five_hour: 100.0, five_hour_work: 100.0, weekly: 100.0 };
        accounts[0].limits = Some(Limits { caps: all, steps: Vec::new() });
        change(&mut accounts);
        // A moment after the last move: this one does not wait.
        let d = decide(&Input { now, calendar: &calendar, accounts: &accounts, active: Some(FRIDAY), last_switch: Some(now), hold: None });
        (d.switch_to.is_some(), d.why)
    };
    let (stays, leaves) = ((false, Why::Best), (true, Why::RunningOut));
    let as_read = |five, week| from(five, week, &|_| ());
    assert_eq!((as_read(98.0, 98.0), as_read(0.0, 99.0), as_read(99.0, 0.0)), (stays, leaves, leaves));
    // Nobody knows how much was used since the last answer.
    let blind = |five, week| from(five, week, &|a| a[0].blind = true);
    assert_eq!((blind(94.0, 97.0), blind(0.0, 98.0), blind(95.0, 0.0)), (stays, leaves, leaves));
    // The others have no more to give.
    assert_eq!(from(0.0, 99.0, &|a| a[1].spans[1].used = 20.0), stays);
    assert_eq!(from(0.0, 99.0, &|a| a[1].spans[1].used = 18.0), stays);
    // A saved reset is spent at 100% and fills the week again. It is not there for the 5 hours.
    assert_eq!(from(0.0, 99.0, &|a| a[0].full_reset = true), stays);
    assert_eq!(from(99.0, 0.0, &|a| a[0].full_reset = true), leaves);
}

#[test]
fn a_forced_move_ignores_the_cooldown() {
    let now = t("2027-01-12T20:00");
    let accounts = [account(OWN, now), used(FRIDAY, now, 0.0, 20.0)];
    let d = decide(&Input { now, calendar: &config().calendar, accounts: &accounts, active: Some(FRIDAY), last_switch: Some(now), hold: None });
    assert_eq!((d.switch_to.as_deref(), d.why), (Some(OWN), Why::ActiveBlocked));
}

/// The user chose it in spite of its caps.
#[test]
fn a_hold_ends_only_when_the_account_cannot_work() {
    let now = t("2027-01-12T20:00");
    let calendar = config().calendar;
    let held = |id: &str, accounts: &[Account]| {
        let d = decide(&Input { now, calendar: &calendar, accounts, active: Some(OWN), last_switch: None, hold: Some(id) });
        (d.switch_to, d.why)
    };
    let fresh = [account(OWN, now), account(FRIDAY, now), account(MANUAL, now)];
    assert_eq!(held(OWN, &fresh), (None, Why::Held));
    assert_eq!(held(MANUAL, &fresh), (Some(MANUAL.into()), Why::Held));
    for id in [MANUAL, FRIDAY] {
        let with = |change: &dyn Fn(&mut Account)| {
            let mut accounts = [account(OWN, now), account(SATURDAY, now), account(id, now)];
            change(&mut accounts[2]);
            held(id, &accounts).1
        };
        // Over its caps, or without a recent reading.
        assert_eq!(with(&|a| (a.spans[0].used, a.spans[1].used) = (99.0, 99.0)), Why::Held);
        assert_eq!(with(&|a| a.read_at = Some(now - mins(60))), Why::Held);
        // Nothing is left, or nobody can sign in.
        assert_ne!(with(&|a| a.spans[0].used = 100.0), Why::Held);
        assert_ne!(with(&|a| a.spans[1].used = 100.0), Why::Held);
        assert_ne!(with(&|a| a.login_ok = false), Why::Held);
    }
    assert_eq!(held("gone", &fresh), (Some(FRIDAY.into()), Why::SoonerReset));
}

#[test]
fn an_account_at_a_cap_is_free_at_the_next_step_or_the_reset() {
    let now = t("2027-01-12T20:00");
    let free = |a: &Account| verdict(a, now).free_at(now);
    assert_eq!(free(&account(FRIDAY, now)), None);
    let mut a = used(FRIDAY, now, 0.0, 95.0);
    let reset = a.spans[1].resets_at;
    let step = |weekly: f64| Step { from: "-1d".to_string().try_into().unwrap(), five_hour: None, five_hour_work: None, weekly: Some(weekly) };
    *steps(&mut a) = vec![step(90.0)];
    assert_eq!(free(&a), reset);
    *steps(&mut a) = vec![step(100.0)];
    assert!(free(&a).is_some_and(|at| at > now && Some(at) < reset));
}

#[test]
fn only_the_fallback_goes_on_without_a_recent_reading() {
    let now = t("2027-01-12T20:00");
    let with = |email, change: fn(&mut Account, Timestamp)| {
        let mut a = account(email, now);
        change(&mut a, now);
        verdict(&a, now).block
    };
    assert_eq!(with(FRIDAY, |a, now| a.read_at = Some(now - mins(15))), None);
    assert_eq!(with(FRIDAY, |a, now| a.read_at = Some(now - mins(16))), Some(Block::StaleReading));
    assert_eq!(with(FRIDAY, |a, _| a.spans.truncate(1)), Some(Block::NoReading));
    assert_eq!(with(FRIDAY, |a, _| a.login_ok = false), Some(Block::LoginNeeded));
    assert_eq!(with(OWN, |a, _| a.read_at = None), None);
    assert_eq!(with(OWN, |a, _| a.login_ok = false), Some(Block::LoginNeeded));
}

#[test]
fn a_reset_since_the_reading_empties_the_window() {
    let now = t("2027-01-12T20:00");
    let mut a = used(FRIDAY, now, 97.0, 20.0);
    a.spans[0].resets_at = Some(now);
    a.spans[1].resets_at = Some(now - SignedDuration::from_hours(24 * 8));
    let v = verdict(&a, now);
    assert_eq!((limit(&v, SHORT).used, limit(&v, WEEK).used, v.block), (0.0, 0.0, None));
    assert_eq!(limit(&v, WEEK).resets_at, Some(now + SignedDuration::from_hours(24 * 6)), "the next slot, not the one that passed");
}

#[test]
fn a_reset_time_from_nowhere_does_no_harm() {
    let now = t("2027-01-12T20:00");
    for at in [Timestamp::MAX, Timestamp::MIN, Timestamp::UNIX_EPOCH] {
        let mut a = account(FRIDAY, now);
        a.spans = vec![span(SHORT, 50.0, Some(at)), span(WEEK, 10.0, Some(at))];
        verdict(&a, now);
        // Without work days nothing ends the search early.
        let calendar = Calendar { work_days: Vec::new(), ..config().calendar };
        assert_eq!(caps(&judge(&a, now, &calendar)).1, 97.0);
    }
}

/// Two weeks of work without a pause, minute by minute, at the speed that was measured: a 5h window
/// is full after 78 minutes and costs 15 points of the week.
#[test]
fn two_weeks_of_constant_work() {
    let start = t("2027-01-10T13:00");
    let config = config();
    let mut accounts: Vec<Account> = RESETS.iter().map(|r| account(r.0, start)).collect();
    let (mut active, mut last_switch) = (OWN.to_string(), None);
    let (mut switches, mut peak) = (0, std::collections::BTreeMap::<(String, bool), f64>::new());
    for minute in 0..14 * 24 * 60 {
        let now = start + mins(minute);
        for a in &mut accounts {
            for (w, period) in a.spans.iter_mut().zip([None, Some(SignedDuration::from_hours(168))]) {
                if w.resets_at.is_some_and(|at| at <= now) {
                    (w.used, w.resets_at) = (0.0, period.map(|p| w.resets_at.unwrap() + p));
                }
            }
            a.read_at = Some(now);
        }
        let d = decide(&Input { now, calendar: &config.calendar, accounts: &accounts, active: Some(&active), last_switch, hold: None });
        if let Some(to) = d.switch_to {
            assert_ne!(to, active);
            (active, last_switch, switches) = (to, Some(now), switches + 1);
        }
        let v = d.verdicts.iter().find(|v| v.id == active).unwrap();
        assert_ne!(active, MANUAL);
        assert!(v.block.is_none() || active == OWN, "{now}: works on {active}, {:?}", v.block);
        let a = accounts.iter_mut().find(|a| a.id == active).unwrap();
        let [five, week] = &mut a.spans[..] else { unreachable!() };
        if five.used < 100.0 && week.used < 100.0 {
            five.resets_at.get_or_insert(now + SignedDuration::from_hours(5));
            five.used += 100.0 / 78.0;
            week.used += 15.0 / 78.0;
        }
        let top = peak.entry((active.clone(), limit(v, WEEK).cap == 100.0)).or_default();
        *top = top.max(week.used);
    }
    let peak = |email: &str, open| peak.get(&(email.to_string(), open)).copied().unwrap_or(0.0);
    let step = 15.0 / 78.0;
    for email in [FRIDAY, SATURDAY] {
        assert!((19.0..20.0 + step).contains(&peak(email, false)), "{email} protected: {}", peak(email, false));
        assert!(peak(email, true) >= 99.0, "{email} came only to {}", peak(email, true));
    }
    assert!((80.0..90.0 + step).contains(&peak(FIXED, false)), "{}", peak(FIXED, false));
    assert!(peak(OWN, true) >= 90.0, "{}", peak(OWN, true));
    assert!((20..14 * 24).contains(&switches), "{switches} switches in two weeks");
}

/// Every platform and every plan has limits of its own.
#[test]
fn a_limit_of_any_length_is_a_short_or_a_long_one() {
    let now = t("2027-01-12T20:00");
    let blocks = |spans: Vec<Span>, rules: bool| {
        let mut a = account(FRIDAY, now);
        a.spans = spans;
        a.limits = a.limits.filter(|_| rules);
        verdict(&a, now)
    };
    let in_days = |days: i64| Some(now + SignedDuration::from_hours(24 * days));
    // Three hours are short, a day and 30 days are long.
    let v = blocks(vec![span(180, 50.0, None), span(1440, 5.0, in_days(1)), span(43_200, 19.0, in_days(20))], true);
    assert_eq!(
        (v.limits.iter().map(|l| l.cap).collect::<Vec<_>>(), v.block),
        (vec![97.0, 20.0, 20.0], None),
        "the longest one says when the last week is"
    );
    let v = blocks(vec![span(43_200, 20.0, in_days(20))], true);
    assert_eq!((limit(&v, 43_200).cap, v.block), (20.0, Some(Block::Cap(43_200))));
    // Its last week is the one with the steps.
    let v = blocks(vec![span(43_200, 20.0, Some(t("2027-01-13T10:00")))], true);
    assert_eq!((limit(&v, 43_200).cap, v.block), (100.0, None));
    // Without rules only a limit that is used up blocks, and a short one alone is enough.
    let v = blocks(vec![span(180, 99.0, None)], false);
    assert_eq!((limit(&v, 180).cap, v.block, v.week.len()), (100.0, None, 0));
    assert_eq!(blocks(vec![span(180, 100.0, None)], false).block, Some(Block::Cap(180)));
    assert_eq!(blocks(Vec::new(), false).block, Some(Block::NoReading));
    assert_eq!(blocks(vec![span(180, 0.0, None)], true).block, Some(Block::NoReading), "nobody knows what is left for the owner");
}

#[test]
fn without_rules_nothing_is_chosen() {
    let now = t("2027-01-12T20:00");
    let mut accounts = [used(OWN, now, 0.0, 100.0), account(FRIDAY, now)];
    accounts.iter_mut().for_each(|a| a.limits = None);
    let d = describe(&accounts, now, &config().calendar);
    assert_eq!((d.switch_to, d.why), (None, Why::ByHand));
    assert_eq!(d.verdicts.iter().map(|v| v.id.as_str()).collect::<Vec<_>>(), [FRIDAY, OWN]);
}
