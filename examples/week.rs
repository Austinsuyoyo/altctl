//! A made-up week under the real rules, as JSON for the pictures of the README: docs/pictures/make.py.
//!
//!     cargo run --example week docs/pictures/config.toml [account ...]

use altctl::config::Config;
use altctl::platform::Span;
use altctl::policy::{Account, Input, Role, decide, judge};
use jiff::civil::Weekday;
use jiff::{SignedDuration, Timestamp, ZonedDateTime};
use serde_json::json;

const TICK: i64 = 5;
const FIVE_HOURS: SignedDuration = SignedDuration::from_hours(5);
const WEEK: SignedDuration = SignedDuration::from_hours(7 * 24);
/// Percent of 5h that an hour of work with an agent uses, and how much of 7d goes with one percent of 5h.
const PER_HOUR: f64 = 21.0;
const WEEKLY_SHARE: f64 = 0.16;

/// An account with the time of its weekly reset, in the week of the picture.
struct Player {
    name: &'static str,
    resets_at: Timestamp,
    week: f64,
    five: f64,
    five_ends: Option<Timestamp>,
}

/// When somebody works with an agent.
fn busy(at: &ZonedDateTime) -> bool {
    let hour = f64::from(at.hour()) + f64::from(at.minute()) / 60.0;
    match at.weekday() {
        Weekday::Saturday | Weekday::Sunday => (14.0..19.0).contains(&hour) || (20.0..23.0).contains(&hour),
        _ => (9.5..12.0).contains(&hour) || (13.0..18.0).contains(&hour) || (20.5..23.5).contains(&hour),
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("the path of a config");
    let wanted: Vec<String> = args.collect();
    let config = Config::parse(&std::fs::read_to_string(path).unwrap()).unwrap();
    let tz = config.calendar.tz.clone();
    let at = |text: &str| tz.to_timestamp(text.parse::<jiff::civil::DateTime>().unwrap()).unwrap();
    // A Sunday evening, when the week of `work` starts.
    let start = at("2027-01-10T20:00");
    let player = |name, resets_at, week| Player { name, resets_at, week, five: 0.0, five_ends: None };
    let mut players = vec![
        player("personal", at("2027-01-11T10:00"), 62.0),
        player("work", start + WEEK, 0.0),
        player("team", at("2027-01-14T09:00"), 6.0),
        player("lab", at("2027-01-15T15:00"), 34.0),
    ];
    // Without names: all of them.
    players.retain(|p| wanted.is_empty() || wanted.iter().any(|w| w == p.name));
    let (mut active, mut last_switch, mut rows) = (Some("personal".to_string()), None, Vec::new());
    let ticks = WEEK.as_mins() / TICK;
    for tick in 0..=ticks {
        let now = start + SignedDuration::from_mins(tick * TICK);
        for p in &mut players {
            if p.resets_at <= now {
                (p.resets_at, p.week) = (p.resets_at + WEEK, 0.0);
            }
            if p.five_ends.is_some_and(|end| end <= now) {
                (p.five_ends, p.five) = (None, 0.0);
            }
        }
        let accounts: Vec<Account> = players
            .iter()
            .map(|p| {
                let (role, limits) = config.rules_for("claude", &format!("{}@example.com", p.name));
                let spans = vec![
                    Span { minutes: 300, used: p.five, resets_at: p.five_ends },
                    Span { minutes: 7 * 1440, used: p.week, resets_at: Some(p.resets_at) },
                ];
                Account { id: p.name.into(), role, limits: Some(limits), login_ok: true, read_at: Some(now), blind: false, spans, full_reset: false }
            })
            .collect();
        let decision = decide(&Input { now, calendar: &config.calendar, accounts: &accounts, active: active.as_deref(), last_switch, hold: None });
        if let Some(to) = decision.switch_to.clone() {
            (active, last_switch) = (Some(to), Some(now));
        }
        let zoned = now.to_zoned_datetime(tz.clone());
        let working = busy(&zoned);
        let states: serde_json::Map<_, _> = players
            .iter()
            .map(|p| {
                let v = decision.verdicts.iter().find(|v| v.id == p.name).unwrap();
                (p.name.into(), json!({ "five": p.five, "five_cap": v.limits[0].cap, "week": p.week, "week_cap": v.limits[1].cap }))
            })
            .collect();
        // The 5h cap of an account that nobody used in the last hours.
        let unused = Account { id: "new".into(), ..accounts[0].clone() };
        let limits = Some(config.rules_for("claude", "new@example.com").1);
        let spans = vec![Span { minutes: 300, used: 0.0, resets_at: None }, accounts[0].spans[1].clone()];
        let fresh = judge(&Account { role: Role::Usual, limits, spans, ..unused }, now, &config.calendar).limits[0].cap;
        rows.push(json!({ "fresh": fresh, "at": zoned.strftime("%Y-%m-%dT%H:%M").to_string(), "active": active, "working": working, "why": decision.why, "accounts": states }));
        if working && let Some(p) = players.iter_mut().find(|p| Some(p.name) == active.as_deref()) {
            let more = (PER_HOUR * TICK as f64 / 60.0).min(100.0 - p.five).min((100.0 - p.week) / WEEKLY_SHARE);
            p.five += more;
            p.week += more * WEEKLY_SHARE;
            p.five_ends = p.five_ends.or(Some(now + FIVE_HOURS));
        }
    }
    println!("{}", json!({ "tick": TICK, "rows": rows }));
}
