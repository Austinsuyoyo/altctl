//! Words for people: names of accounts, reasons, notes.

use crate::grants::Kind;
use crate::policy::{Block, Decision, Verdict, Why};
use jiff::Timestamp;
use jiff::tz::TimeZone;
use std::collections::BTreeMap;

/// Leaves room for the longest text at its right.
const NAME: usize = 18;

pub fn cut(name: &str, width: usize) -> String {
    if name.chars().count() > width { name.chars().take(width - 1).chain(['~']).collect() } else { name.into() }
}

/// The part before the @, unless two accounts share it.
pub fn names(emails: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    short_names(emails).into_iter().map(|(id, name)| (id, cut(&name, NAME))).collect()
}

/// The same, as long as they are.
pub fn short_names(emails: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let local = |email: &str| email.split('@').next().unwrap_or(email).to_string();
    let shared = |email: &str| emails.values().filter(|e| local(e) == local(email)).count() > 1;
    emails.iter().map(|(id, email)| (id.clone(), if shared(email) { email.clone() } else { local(email) })).collect()
}

/// The name of a limit: "5h", "7d", "30d"
pub fn length(minutes: i64) -> String {
    match (minutes % 1440, minutes % 60) {
        (0, _) => format!("{}d", minutes / 1440),
        (_, 0) => format!("{}h", minutes / 60),
        _ => format!("{minutes}m"),
    }
}

fn block(block: Block) -> String {
    match block {
        Block::Manual => "manual only".into(),
        Block::LoginNeeded => "sign in again".into(),
        Block::NoReading => "usage unknown".into(),
        Block::StaleReading => "usage too old".into(),
        Block::Cap(minutes) => format!("{} cap reached", length(minutes)),
    }
}

/// Says why a usable account is not chosen when little is left of it.
pub fn state(v: &Verdict) -> String {
    match v.block {
        Some(b) => block(b),
        None if v.has_room() => "usable".into(),
        None => "usable, nearly at a cap".into(),
    }
}

pub fn why(why: Why) -> &'static str {
    match why {
        Why::Best => "best account now",
        Why::Held => "held by you",
        Why::ByHand => "you choose",
        Why::CoolingDown => "waits after the last move",
        Why::SoonerReset => "its week resets sooner",
        Why::RunningOut => "active account is almost used up",
        Why::ActiveBlocked => "active account is blocked",
        Why::WaitOnFallback => "all blocked, wait on fallback",
        Why::Stuck => "all blocked, no fallback",
    }
}

pub fn name<'a>(names: &'a BTreeMap<String, String>, id: &'a str) -> &'a str {
    names.get(id).map_or(id, String::as_str)
}

pub fn headline(decision: &Decision, names: &BTreeMap<String, String>) -> String {
    match &decision.switch_to {
        Some(id) => format!("would move to {}", name(names, id)),
        None => "would stay".into(),
    }
}

pub fn kind(kind: Kind) -> &'static str {
    match kind {
        Kind::Full => "Full reset",
        Kind::Fable => "Fable reset",
    }
}

pub fn day(at: Timestamp, tz: &TimeZone) -> String {
    at.to_zoned_datetime(tz.clone()).strftime("%a %m-%d %H:%M").to_string()
}
