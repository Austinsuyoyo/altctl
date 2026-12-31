//! Statements over all inputs. proptest prints and shrinks the input that breaks one.

use altctl::config::Config;
use altctl::platform::{Platform, Span, claude, codex};
use altctl::policy::{Account, Block, Calendar, Caps, Input, Limits, Role, Start, Step, Why, decide, judge};
use altctl::{json, report};
use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use proptest::prelude::*;

const EXAMPLE: &str = include_str!("../config.example.toml");
const HOUR: i64 = 3600;

fn calendar() -> Calendar {
    let time = |s: &str| s.parse::<Time>().unwrap();
    Calendar {
        tz: TimeZone::get("Asia/Taipei").unwrap(),
        work_days: vec![Weekday::Monday, Weekday::Tuesday, Weekday::Wednesday, Weekday::Thursday, Weekday::Friday],
        work_start: time("09:00"),
        work_end: time("18:00"),
        holidays: vec!["2027-01-01".parse::<Date>().unwrap(), "2027-02-08".parse::<Date>().unwrap()],
    }
}

prop_compose! {
    /// A minute between 2026-12-26 and 2027-04.
    fn moment()(minute in 0i64..140_000) -> Timestamp {
        Timestamp::from_second(1_798_214_400 + minute * 60).unwrap()
    }
}

prop_compose! {
    fn percent()(p in prop_oneof![Just(0.0), Just(17.0), Just(20.0), Just(40.0), Just(90.0), Just(97.0), Just(100.0), 0.0..101.0f64]) -> f64 { p }
}

const DAYS: [Weekday; 7] =
    [Weekday::Monday, Weekday::Tuesday, Weekday::Wednesday, Weekday::Thursday, Weekday::Friday, Weekday::Saturday, Weekday::Sunday];

prop_compose! {
    /// Quarters of an hour, so that some of them are the reset itself.
    fn step()(kind in 0..10, day in 0usize..7, quarter in prop_oneof![Just(0i8), 0i8..96], caps in prop::array::uniform3(prop::option::of(percent()))) -> Step {
        let time = Time::constant(quarter / 4, quarter % 4 * 15, 0, 0);
        let from = match kind {
            0 => Start::Reset,
            1..=5 => Start::Day(DAYS[day], time),
            _ => Start::Before(day as i64, time),
        };
        Step { from, five_hour: caps[0], five_hour_work: caps[1], weekly: caps[2] }
    }
}

fn caps(role: Role) -> Caps {
    let usual = role == Role::Usual;
    Caps { five_hour: 97.0, five_hour_work: if usual { 40.0 } else { 97.0 }, weekly: if usual { 20.0 } else { 100.0 } }
}

prop_compose! {
    fn account(now: Timestamp, id: usize)(
        role in prop_oneof![2 => Just(Role::Fallback), 5 => Just(Role::Usual), 1 => Just(Role::Manual)],
        steps in prop::collection::vec(step(), 0..5), login_ok in prop::bool::weighted(0.9), full_reset: bool,
        read in prop::option::weighted(0.95, 0i64..20), blind: bool, five in percent(), week in percent(),
        five_reset in prop::option::of(-HOUR..5 * HOUR), week_reset in prop::option::weighted(0.95, -9 * 24 * HOUR..7 * 24 * HOUR), quarter: bool,
    ) -> Account {
        let at = |s: i64| now + SignedDuration::from_secs(s);
        // A reading has whole minutes. Real weeks reset at a full hour, when steps start too.
        let week_reset = week_reset.map(|s| s - at(s).as_second().rem_euclid(if quarter { 900 } else { 60 }));
        Account {
            id: format!("a{id}"), role, limits: Some(Limits { caps: caps(role), steps }), login_ok, full_reset,
            read_at: read.map(|m| at(-60 * m)), blind,
            spans: vec![Span { minutes: 300, used: five, resets_at: five_reset.map(at) }, Span { minutes: 7 * 1440, used: week, resets_at: week_reset.map(at) }],
        }
    }
}

prop_compose! {
    fn world()(now in moment(), n in 1usize..7)(
        accounts in (0..n).map(|i| account(now, i)).collect::<Vec<_>>(), now in Just(now),
        active in prop::option::weighted(0.95, 0..n), hold in prop::option::weighted(0.2, 0..n), last in prop::option::of(0i64..20),
    ) -> (Timestamp, Vec<Account>, Option<String>, Option<String>, Option<Timestamp>) {
        let id = |i: usize| format!("a{i}");
        (now, accounts, active.map(id), hold.map(id), last.map(|m| now - SignedDuration::from_mins(m)))
    }
}

/// The rules once more, written from the design and not from the code: minute by minute, with local dates as text.
fn expected(a: &Account, now: Timestamp, c: &Calendar) -> (f64, f64) {
    let local = |t: Timestamp| t.to_zoned_datetime(c.tz.clone());
    let week = SignedDuration::from_hours(168);
    let reset = a.spans[1].resets_at.map(|mut at| {
        while at <= now {
            at += week;
        }
        at
    });
    let limits = a.limits.as_ref().unwrap();
    // The step that started last, for every cap by itself. Backwards from now to the last reset, by
    // quarters of an hour, because no step starts between them.
    let caps = |of: fn(&Step) -> Option<f64>, usual: f64| {
        let first = limits.steps.iter().rev().filter(|s| s.from == Start::Reset).find_map(of).unwrap_or(usual);
        let Some(reset) = reset else { return first };
        let starts = |s: &Step, at: Timestamp| {
            let l = local(at);
            let clock = |t: Time| (t.hour(), t.minute()) == (l.hour(), l.minute());
            match s.from {
                Start::Reset => false,
                Start::Day(day, time) => l.weekday() == day && clock(time),
                Start::Before(days, time) => {
                    let days = days + i64::from(a.full_reset);
                    let date = local(reset - SignedDuration::from_hours(24 * days)).date();
                    // A time before the week counts from its start.
                    let before = date.to_datetime(time) < local(reset - week).datetime();
                    (l.date() == date && clock(time)) || (before && at == reset - week)
                }
            }
        };
        let last = now - SignedDuration::from_secs(now.as_second().rem_euclid(900));
        let quarters = (0..).map(|n| last - SignedDuration::from_mins(15 * n)).take_while(|at| *at > reset - week);
        let mut moments = quarters.chain([reset - week]);
        moments.find_map(|at| limits.steps.iter().rev().filter(|s| starts(s, at)).find_map(of)).unwrap_or(first)
    };
    let usual = limits.caps;
    let (five_hour, five_hour_work) = (caps(|s| s.five_hour, usual.five_hour), caps(|s| s.five_hour_work, usual.five_hour_work));
    let running = a.spans[0].resets_at.filter(|at| *at > now);
    let end = running.unwrap_or(now + SignedDuration::from_hours(5));
    let mut work = false;
    let mut at = now;
    while at < end {
        let l = local(at);
        let off = ["2027-01-01", "2027-02-08"].contains(&l.date().to_string().as_str())
            || ["Saturday", "Sunday"].contains(&l.strftime("%A").to_string().as_str());
        work |= !off && (9..18).contains(&l.hour());
        at += SignedDuration::from_mins(1);
    }
    (if work { five_hour.min(five_hour_work) } else { five_hour }, caps(|s| s.weekly, usual.weekly))
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1500, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_caps_match_a_second_reading_of_the_design((now, accounts, ..) in world()) {
        let c = calendar();
        for a in &accounts {
            let v = judge(a, now, &c);
            prop_assert_eq!((v.limits[0].cap, v.limits[1].cap), expected(a, now, &c), "{:?}", a);
        }
    }

    #[test]
    fn a_decision_is_safe((now, accounts, active, hold, last_switch) in world()) {
        let c = calendar();
        let input = |accounts, active, last_switch| Input { now, calendar: &c, accounts, active, last_switch, hold: hold.as_deref() };
        let d = decide(&input(&accounts, active.as_deref(), last_switch));
        let find = |id: &str| d.verdicts.iter().find(|v| v.id == id).unwrap();
        prop_assert!(d.switch_to.is_none() || d.switch_to != active);
        let after = d.switch_to.as_deref().or(active.as_deref());
        if let Some(v) = after.map(find) {
            // Never on a blocked account that somebody lent, unless nothing else is there.
            let fine = v.block.is_none() || v.role == Role::Fallback || d.why == Why::Held || d.why == Why::Stuck;
            prop_assert!(fine, "{:?} on {:?}", d.why, v);
            if d.why == Why::Held {
                prop_assert!(!v.is_used_up());
            }
        }
        if d.switch_to.is_some() {
            prop_assert!(after.map(find).is_some_and(|v| v.block != Some(Block::LoginNeeded)));
        }
        // Somebody can work: then somebody does.
        if d.verdicts.iter().any(|v| v.block.is_none()) {
            prop_assert!(after.map(find).is_some_and(|v| v.block.is_none() || d.why == Why::Held), "{:?}", d);
        }

        // An account that may stop at any moment is left for one that goes on for a while.
        if d.why != Why::Held && d.verdicts.iter().any(|v| v.block.is_none() && v.has_room()) {
            prop_assert!(after.map(find).is_some_and(|v| !v.running_out), "{:?}", d);
        }

        // The order in which the accounts are listed says nothing.
        let mut turned = accounts.clone();
        turned.reverse();
        prop_assert_eq!(&decide(&input(&turned, active.as_deref(), last_switch)), &d);

        // Once it moved, it stays: no account sends it straight to another one, not even without the cooldown.
        if let Some(to) = d.switch_to.as_deref() {
            prop_assert_eq!(decide(&input(&accounts, Some(to), None)).switch_to, None);
        }
    }

    #[test]
    fn more_use_never_frees_an_account((now, accounts, ..) in world(), more in 0.0..50.0f64) {
        for a in &accounts {
            let mut b = a.clone();
            b.spans.iter_mut().for_each(|s| s.used += more);
            prop_assert!(judge(a, now, &calendar()).block.is_none() || judge(&b, now, &calendar()).block.is_some());
        }
    }

    #[test]
    fn setting_a_key_changes_nothing_else(rows in prop::collection::btree_map(".{0,6}", value(), 0..6), key in prop_oneof![Just("oauthAccount".to_string()), ".{0,6}"], new in value(), pretty: bool) {
        let text = if pretty { serde_json::to_vec_pretty(&rows) } else { serde_json::to_vec(&rows) }.unwrap();
        let out = json::set(&text, &key, &new).unwrap();
        let mut expected = rows.clone();
        expected.insert(key.clone(), new.clone());
        prop_assert_eq!(&serde_json::from_slice::<std::collections::BTreeMap<String, serde_json::Value>>(&out).unwrap(), &expected);
        prop_assert_eq!(&json::set(&out, &key, &new).unwrap(), &out, "a second time changes something");
        if let Some(old) = rows.get(&key).filter(|v| !v.is_object() && !v.is_array()) {
            prop_assert_eq!(json::set(&out, &key, old).unwrap(), json::set(&text, &key, old).unwrap());
        }
    }

    #[test]
    fn broken_input_is_an_error_without_a_token(cut in 0usize..400, at in 0usize..400, byte: u8, insert: bool) {
        let whole = br#"{"claudeAiOauth":{"accessToken":"sk-hidden-a","refreshToken":"sk-hidden-r","expiresAt":1800000000000,"accountUuid":"a","organizationUuid":"o"},"mcpOAuth":{"x":{"t":"sk-hidden-m"}}}"#;
        let mut text = whole.to_vec();
        if insert { text.insert(at.min(whole.len()), byte) } else if let Some(b) = text.get_mut(at) { *b = byte }
        text.truncate(cut.max(1));
        for e in [claude::parse_login(&text).err(), json::set(&text, "k", &1).err()].into_iter().flatten() {
            prop_assert!(!e.contains("sk-"), "{}", e);
        }
        if let Ok(Some(login)) = claude::parse_login(&text) {
            let about = claude::Claude.about(&login);
            let shown = format!("{:?} {:?}", login, about);
            prop_assert!(!shown.contains("sk-"), "{}", shown);
            // The id becomes a file name.
            prop_assert!(about.id.is_none_or(|id| id.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !id.starts_with('.')));
        }
    }

    #[test]
    fn any_text_from_outside_is_survived(text in ".{0,80}", at in 0usize..700, extra in "[\\[\\]{}\"=\\n0-9a-z.,-]{0,3}") {
        let _ = codex::parse_usage(&text);
        let _ = claude::parse_usage(&text);
        let _ = claude::parse_usage(&format!(r#"{{"five_hour":{{"utilization":1e300,"resets_at":"{text}"}},"seven_day":null}}"#));
        let _ = Config::parse(&text);
        let mut edited = EXAMPLE.to_string();
        edited.insert_str(at.min(EXAMPLE.len()), &extra);
        if let Ok(config) = Config::parse(&edited) {
            let (_, limits) = config.rules_for("claude", "nobody@example.org");
            let Caps { five_hour, five_hour_work, weekly } = limits.caps;
            let steps = limits.steps.iter().flat_map(Step::caps).flatten();
            prop_assert!(steps.chain([five_hour, five_hour_work, weekly]).all(|c| (0.0..=100.0).contains(&c)));
        }
    }

    #[test]
    fn a_name_stands_for_one_account(emails in prop::collection::btree_set("[a-c]{1,2}@[xy]\\.example", 1..8)) {
        let names = report::names(&emails.iter().enumerate().map(|(i, e)| (i.to_string(), e.clone())).collect());
        let different: std::collections::BTreeSet<_> = names.values().collect();
        prop_assert_eq!(different.len(), emails.len());
    }
}

fn value() -> impl Strategy<Value = serde_json::Value> {
    let leaf = prop_oneof![
        Just(serde_json::Value::Null),
        any::<bool>().prop_map(Into::into),
        any::<i64>().prop_map(Into::into),
        ".{0,8}".prop_map(Into::into)
    ];
    leaf.prop_recursive(3, 12, 4, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..4).prop_map(Into::into),
            prop::collection::btree_map(".{0,4}", inner, 0..4).prop_map(|m| m.into_iter().collect::<serde_json::Map<_, _>>().into())
        ]
    })
}
