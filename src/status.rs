//! `altctl status --json`: everything that a panel needs, from the files alone. It can be asked every few seconds.
//! No part of a login goes in here: every value is named one by one.

use crate::change::Rules;
use crate::config::{Line, steps};
use crate::engine::{self, Seen};
use crate::files::{self, Paths};
use crate::logins::{From, Login};
use crate::platform::{self, Place};
use crate::policy::{Account, Block, Calendar, Caps, Limits, Verdict, Why};
use crate::temporary::{Temporaries, end_of_week};
use crate::{lab, report};
use jiff::Timestamp;
use jiff::civil::Weekday;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::File;

/// Rises when a value changes its meaning or goes away. A new one does not count.
pub const SCHEMA: u32 = 1;

/// What `altctl run` says about itself.
#[derive(Serialize, Deserialize)]
struct Round {
    at: Timestamp,
}

/// Held as long as `altctl run` lives, so that nobody has to guess from the time of its last round.
pub fn running(paths: &Paths) -> Option<File> {
    files::private_dir(&paths.state()).ok()?;
    let file = files::open(&paths.state().join("run.lock")).ok()?;
    file.try_lock().is_ok().then_some(file)
}

fn is_running(paths: &Paths) -> bool {
    // Nobody ran yet, or it cannot be read: both are no.
    File::open(paths.state().join("run.lock")).is_ok_and(|file| matches!(file.try_lock_shared(), Err(std::fs::TryLockError::WouldBlock)))
}

/// `altctl run` is through with every platform.
pub fn note_round(paths: &Paths) -> Result<(), String> {
    let bytes = serde_json::to_vec(&Round { at: Timestamp::now() }).map_err(|e| e.to_string())?;
    files::private_dir(&paths.state())
        .and_then(|()| files::write_atomic(&paths.state().join("round.json"), &bytes))
        .map_err(|e| format!("round: {e}"))
}

fn last_round(paths: &Paths) -> Option<Timestamp> {
    serde_json::from_slice::<Round>(&files::read(&paths.state().join("round.json")).ok()??).ok().map(|r| r.at)
}

fn day(day: Weekday) -> String {
    format!("{day:?}").to_lowercase().chars().take(3).collect()
}

fn block(block: Block) -> Value {
    match block {
        Block::Cap(minutes) => json!({ "why": "cap", "minutes": minutes }),
        other => json!({ "why": other }),
    }
}

/// The caps from the reset on and the steps after it, with the moment of each step in this week.
fn caps(caps: Caps, lines: &[Line], week: Option<Timestamp>, early: bool, calendar: &Calendar) -> Value {
    let limits = Limits { caps, steps: steps(lines) };
    let starts = week.map_or_else(|| vec![None; lines.len()], |at| limits.starts(at, early, calendar));
    let step = |(line, at): (&Line, Option<Timestamp>)| json!({ "from": line.from.text, "at": at, "five_hour": line.five_hour, "five_hour_work": line.five_hour_work, "weekly": line.weekly });
    json!({ "caps": caps, "steps": lines.iter().zip(starts).map(step).collect::<Vec<_>>() })
}

struct Facts<'a> {
    place: &'a Place,
    rules: &'a Rules,
    temporary: &'a Temporaries,
    seen: &'a Seen,
    now: Timestamp,
}

impl Facts<'_> {
    fn account(&self, login: &Login, account: &Account, v: &Verdict, name: &str) -> Value {
        let Facts { place, rules, temporary, seen, now } = self;
        let (key, calendar) = (place.platform.key(), &rules.config.calendar);
        let reading = seen.readings.0.get(&login.id);
        let week = v.long().and_then(|l| l.resets_at);
        let has_rules = place.platform.has_rules();
        let configured = has_rules.then(|| {
            let written = rules.config.written(key, &login.email);
            let mut all = caps(written.caps, &written.steps, week, account.full_reset, calendar);
            all["own"] = written.own.into();
            all["own_steps"] = written.own_steps.into();
            all
        });
        let temporary = temporary.of(&login.id, reading, *now).filter(|_| has_rules).map(|t| {
            let mut all = caps(t.caps(), &t.steps, week, account.full_reset, calendar);
            all["ends_at"] = json!(t.ends_at);
            all
        });
        let limit = |l: &crate::policy::Limit| {
            let cap = account.limits.is_some().then_some(l.cap);
            json!({ "minutes": l.minutes, "used": l.used, "cap": cap, "resets_at": l.resets_at })
        };
        json!({
            "id": login.id,
            "email": login.email,
            "name": name,
            "active": login.from == From::Live,
            "role": account.role,
            "usable": v.block.is_none(),
            "block": v.block.map(block),
            "running_out": v.running_out,
            "read_at": account.read_at,
            "unread_since_error": account.blind,
            "limits": v.limits.iter().map(limit).collect::<Vec<_>>(),
            "caps": v.week.iter().rfind(|s| s.from <= *now).or(v.week.first()).map(|s| s.caps),
            "configured": configured,
            "temporary": temporary,
            "temporary_until": end_of_week(reading, *now).filter(|_| has_rules),
            "login_ends_at": login.login_ends_at,
        })
    }
}

fn why(next: &(Option<String>, Why)) -> Value {
    json!({ "account": next.0, "why": next.1 })
}

/// One platform under these rules, which need not be the ones in the files.
pub fn platform(place: &Place, rules: &Rules, now: Timestamp) -> Value {
    let temporary = rules.temporary(place);
    let seen = engine::seen(place, &rules.config, temporary, now);
    let names = report::short_names(&seen.logins.all.iter().map(|l| (l.id.clone(), l.email.clone())).collect());
    let facts = Facts { place, rules, temporary, seen: &seen, now };
    let of = |v: &Verdict| {
        let (login, account) = seen.logins.all.iter().zip(&seen.accounts).find(|(l, _)| l.id == v.id)?;
        Some(facts.account(login, account, v, report::name(&names, &v.id)))
    };
    let mut problems = seen.logins.problems.clone();
    problems.extend(Temporaries::or_none(place).1);
    let switching = place.platform.switching();
    json!({
        "key": place.platform.key(),
        "program": place.platform.program(),
        "rules": place.platform.has_rules(),
        "follows": switching.map(|s| s.follows()),
        "active": seen.logins.active,
        "held": seen.held,
        "decision": why(&(seen.decision.switch_to.clone(), seen.decision.why)),
        "next": why(&seen.next),
        "left_behind": seen.left_behind,
        "alert": switching.and_then(|_| lab::allowed(place).err()),
        "problems": problems,
        "accounts": seen.decision.verdicts.iter().filter_map(of).collect::<Vec<_>>(),
    })
}

pub fn all(paths: &Paths) -> Result<Value, String> {
    let rules = Rules::load(paths)?;
    let (now, calendar) = (Timestamp::now(), &rules.config.calendar);
    Ok(json!({
        "schema": SCHEMA,
        "altctl": env!("CARGO_PKG_VERSION"),
        "now": now,
        "timezone": calendar.tz.iana_name(),
        "work": {
            "days": calendar.work_days.iter().map(|d| day(*d)).collect::<Vec<_>>(),
            "start": calendar.work_start.strftime("%H:%M").to_string(),
            "end": calendar.work_end.strftime("%H:%M").to_string(),
        },
        "revision": rules.revision(now),
        "run": { "alive": is_running(paths), "last_round": last_round(paths) },
        "platforms": platform::used(paths).map(|p| platform(&p, &rules, now)).collect::<Vec<_>>(),
    }))
}
