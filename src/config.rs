//! `~/.config/altctl/config.toml`. An unknown key is an error, so that a typo never drops a cap.

use crate::files::{self, Paths};
use crate::platform;
use crate::policy::{Calendar, Caps, Limits, Role, Start, Step};
use jiff::civil::{Date, Time, Weekday};
use jiff::tz::TimeZone;
use serde::Deserialize;
use std::fs;
use toml_edit::{ArrayOfTables, DocumentMut, Item, Table, value};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    timezone: String,
    #[serde(default)]
    holidays: Vec<String>,
    work: Work,
    default: Defaults,
    #[serde(default)]
    accounts: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Work {
    days: Vec<String>,
    start: String,
    end: String,
}

/// What holds for every account without a value of its own.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Defaults {
    five_hour: f64,
    five_hour_work: f64,
    weekly: f64,
    /// For the accounts without steps of their own.
    #[serde(default)]
    steps: Vec<Step>,
    #[serde(default = "yes")]
    redeem: bool,
}

fn first() -> String {
    platform::ALL[0].key().into()
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    email: String,
    /// The same email can have an account on more than one.
    #[serde(default = "first")]
    platform: String,
    #[serde(default)]
    fallback: bool,
    #[serde(default = "yes")]
    auto: bool,
    five_hour: Option<f64>,
    five_hour_work: Option<f64>,
    weekly: Option<f64>,
    steps: Option<Vec<Step>>,
    redeem: Option<bool>,
}

/// Does altctl spend a full reset of this account without the user?
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Auto {
    On,
    Off,
    /// Its 7d cap is always lower than the 100% that a reset waits for.
    Never(f64),
}

#[derive(Debug)]
pub struct Config {
    pub calendar: Calendar,
    default: Defaults,
    accounts: Vec<Entry>,
}

impl Config {
    pub fn load(paths: &Paths) -> Result<Config, String> {
        let text = fs::read_to_string(&paths.config).map_err(|e| format!("{}: {e}", paths.config.display()))?;
        Config::parse(&text).map_err(|e| format!("{}: {e}", paths.config.display()))
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let file: File = toml::from_str(text).map_err(|e| e.to_string())?;
        let time = |s: &str| s.parse::<Time>().map_err(|e| format!("time {s:?}: {e}"));
        let calendar = Calendar {
            tz: TimeZone::get(&file.timezone).map_err(|e| format!("timezone: {e}"))?,
            work_days: file.work.days.iter().map(|d| weekday(d)).collect::<Result<_, _>>()?,
            work_start: time(&file.work.start)?,
            work_end: time(&file.work.end)?,
            holidays: file.holidays.iter().map(|d| d.parse::<Date>().map_err(|e| format!("holiday {d:?}: {e}"))).collect::<Result<_, _>>()?,
        };
        if calendar.work_start >= calendar.work_end {
            return Err("work: start must be before end".into());
        }
        let usual = &file.default;
        check("default", [usual.five_hour, usual.five_hour_work, usual.weekly].map(Some), &usual.steps)?;
        for (i, entry) in file.accounts.iter().enumerate() {
            if file.accounts[..i].iter().any(|e| e.is(&entry.platform, &entry.email)) {
                return Err(format!("accounts: entry {} repeats an email", i + 1));
            }
            match platform::find(&entry.platform) {
                None => return Err(format!("accounts: entry {} has an unknown platform", i + 1)),
                // Nobody shall believe that a cap protects an account when altctl only shows it.
                Some(p) if !p.has_rules() => return Err(format!("accounts: entry {}: there are no rules for {}", i + 1, p.program())),
                Some(p) => p.misnamed(&entry.email).map_or(Ok(()), |why| Err(format!("accounts: entry {}: {why}", i + 1)))?,
            }
            if entry.fallback && !entry.auto {
                return Err(format!("accounts: entry {} cannot be the fallback and have auto = false", i + 1));
            }
            let steps = entry.steps.as_deref().unwrap_or_default();
            check(&format!("accounts: entry {}", i + 1), [entry.five_hour, entry.five_hour_work, entry.weekly], steps)?;
        }
        Ok(Config { calendar, default: file.default, accounts: file.accounts })
    }

    /// Does the file have an entry for this account?
    pub fn names(&self, platform: &str, email: &str) -> bool {
        self.entry(platform, email).is_some()
    }

    fn entry(&self, platform: &str, email: &str) -> Option<&Entry> {
        self.accounts.iter().find(|e| e.is(platform, email))
    }

    /// May a saved limit reset of this account be spent?
    pub fn redeems(&self, platform: &str, email: &str) -> bool {
        // An account that only the user may choose keeps its resets for the user.
        let entry = self.entry(platform, email);
        entry.and_then(|e| e.redeem).unwrap_or(self.default.redeem && entry.is_none_or(|e| e.auto))
    }

    pub fn auto(&self, platform: &str, email: &str) -> Auto {
        let limits = self.rules_for(platform, email).1;
        let later = limits.steps.iter().filter(|s| s.from != Start::Reset).filter_map(|s| s.weekly);
        match later.fold(limits.first().weekly, f64::max) {
            highest if highest < 100.0 => Auto::Never(highest),
            _ if self.redeems(platform, email) => Auto::On,
            _ => Auto::Off,
        }
    }

    /// An account that the file does not name has the defaults.
    pub fn rules_for(&self, platform: &str, email: &str) -> (Role, Limits) {
        let (entry, usual) = (self.entry(platform, email), &self.default);
        let role = match entry {
            Some(e) if e.fallback => Role::Fallback,
            Some(e) if !e.auto => Role::Manual,
            _ => Role::Usual,
        };
        let cap = |of: fn(&Entry) -> Option<f64>, usual: f64| entry.and_then(of).unwrap_or(usual);
        let caps = Caps {
            five_hour: cap(|e| e.five_hour, usual.five_hour),
            five_hour_work: cap(|e| e.five_hour_work, usual.five_hour_work),
            weekly: cap(|e| e.weekly, usual.weekly),
        };
        (role, Limits { caps, steps: entry.and_then(|e| e.steps.as_ref()).unwrap_or(&usual.steps).clone() })
    }
}

impl Entry {
    fn is(&self, platform: &str, email: &str) -> bool {
        self.platform == platform && self.email.eq_ignore_ascii_case(email)
    }
}

/// `caps` stand beside the steps and hold from the reset on.
fn check(place: &str, caps: [Option<f64>; 3], steps: &[Step]) -> Result<(), String> {
    if let Some(bad) = steps.iter().flat_map(Step::caps).chain(caps).flatten().find(|c| !(0.0..=100.0).contains(c)) {
        return Err(format!("{place}: a cap must be 0 to 100, not {bad}"));
    }
    for (i, step) in steps.iter().enumerate() {
        let at = i + 1;
        if step.caps().iter().all(Option::is_none) {
            return Err(format!("{place}: step {at} sets no cap"));
        }
        if steps[..i].iter().any(|s| s.from == step.from) {
            return Err(format!("{place}: step {at} starts when another one does"));
        }
        if step.from == Start::Reset && step.caps().iter().zip(caps).any(|(a, b)| a.is_some() && b.is_some()) {
            return Err(format!("{place}: step {at}, from \"reset\", sets a cap that also stands beside the steps"));
        }
    }
    Ok(())
}

/// "reset", "wed", "fri 18:00", "-2d" or "-2d 18:00". Without a time it is 00:00.
impl TryFrom<String> for Start {
    type Error = String;

    fn try_from(text: String) -> Result<Start, String> {
        let bad = || format!("from {text:?} is not \"reset\", a day such as \"fri 18:00\", or 0 to 7 days before the reset such as \"-2d 18:00\"");
        if text == "reset" {
            return Ok(Start::Reset);
        }
        let (day, time) = text.split_once(' ').unwrap_or((&text, "00:00"));
        let time = time.parse::<Time>().map_err(|_| bad())?;
        match day.strip_prefix('-').and_then(|d| d.strip_suffix('d')) {
            Some(days) => days.parse().ok().filter(|d| (0..=7).contains(d)).map(|d| Start::Before(d, time)).ok_or_else(bad),
            None => weekday(day).map(|d| Start::Day(d, time)).map_err(|_| bad()),
        }
    }
}

/// The text of the file with this choice in it. All the rest, also the comments, stays as the user wrote it.
pub fn with_auto(text: &str, platform: &str, email: &str, on: bool) -> Result<String, String> {
    let mut file: DocumentMut = text.parse().map_err(|e: toml_edit::TomlError| e.to_string())?;
    let accounts = file.entry("accounts").or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    let accounts = accounts.as_array_of_tables_mut().ok_or("accounts is no list of [[accounts]]; change it with an editor")?;
    let of = |t: &Table, key: &str| t.get(key).and_then(Item::as_str).map(String::from);
    let named = |t: &Table| of(t, "email").is_some_and(|e| e.eq_ignore_ascii_case(email)) && of(t, "platform").unwrap_or_else(first) == platform;
    let at = accounts.iter().position(named);
    let at = at.unwrap_or_else(|| {
        let mut entry = Table::new();
        entry["email"] = value(email);
        if platform != first() {
            entry["platform"] = value(platform);
        }
        accounts.push(entry);
        accounts.len() - 1
    });
    let entry = accounts.get_mut(at).ok_or("accounts has no such entry")?;
    match entry.get_mut("redeem").and_then(Item::as_value_mut) {
        // Only the value, because a comment may stand behind it.
        Some(old) => {
            let decor = old.decor().clone();
            *old = on.into();
            *old.decor_mut() = decor;
        }
        None => entry["redeem"] = value(on),
    }
    let new = file.to_string();
    if Config::parse(&new)?.redeems(platform, email) == on { Ok(new) } else { Err("the choice has no effect; change it with an editor".into()) }
}

/// Writes the choice into the file. `altctl run` reads it in its next round.
pub fn set_auto(paths: &Paths, platform: &str, email: &str, on: bool) -> Result<(), String> {
    let name = paths.config.display();
    let text = fs::read_to_string(&paths.config).map_err(|e| format!("{name}: {e}"))?;
    let new = with_auto(&text, platform, email, on).map_err(|e| format!("{name}: {e}"))?;
    files::write_atomic(&paths.config, new.as_bytes()).map_err(|e| format!("{name}: {e}"))
}

fn weekday(name: &str) -> Result<Weekday, String> {
    Ok(match name {
        "mon" => Weekday::Monday,
        "tue" => Weekday::Tuesday,
        "wed" => Weekday::Wednesday,
        "thu" => Weekday::Thursday,
        "fri" => Weekday::Friday,
        "sat" => Weekday::Saturday,
        "sun" => Weekday::Sunday,
        _ => return Err(format!("work: unknown day {name:?}")),
    })
}
