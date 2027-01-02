//! Caps that hold only until the next weekly reset of an account. They stand beside the config and never in it: the
//! config says what holds in every other week, also when the computer is off at the reset.

use crate::config::{self, Line};
use crate::files::{self, Paths};
use crate::platform::Place;
use crate::policy::{Caps, Limits, current};
use crate::readings::{Reading, Readings};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The server can move a reset by some minutes. By more, and the account is in another week.
const SAME_WEEK: SignedDuration = SignedDuration::from_hours(1);
/// A week starts with the first message on some plans. Until then its end runs ahead of the clock.
const JUST_STARTED: SignedDuration = SignedDuration::from_mins(5);

/// All the caps of an account, and not only what differs: a later edit of the config is for the time after them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Temporary {
    pub ends_at: Timestamp,
    pub five_hour: f64,
    pub five_hour_work: f64,
    pub weekly: f64,
    /// The steps after the reset.
    pub steps: Vec<Line>,
}

impl Temporary {
    pub fn new(ends_at: Timestamp, caps: Caps, steps: Vec<Line>) -> Result<Temporary, String> {
        let Caps { five_hour, five_hour_work, weekly } = caps;
        let new = Temporary { ends_at, five_hour, five_hour_work, weekly, steps };
        new.check().map(|()| new)
    }

    pub fn caps(&self) -> Caps {
        Caps { five_hour: self.five_hour, five_hour_work: self.five_hour_work, weekly: self.weekly }
    }

    pub fn limits(&self) -> Limits {
        Limits { caps: self.caps(), steps: config::steps(&self.steps) }
    }

    fn check(&self) -> Result<(), String> {
        config::check("temporary caps", [self.five_hour, self.five_hour_work, self.weekly].map(Some), &config::steps(&self.steps))
    }

    fn holds(&self, reading: Option<&Reading>, now: Timestamp) -> bool {
        let resets_at = reading.and_then(|r| r.usage.spans.iter().rfind(|s| s.is_long())?.resets_at);
        now < self.ends_at && resets_at.is_none_or(|at| at <= self.ends_at + SAME_WEEK)
    }
}

/// When the week of an account ends. None: nobody knows yet.
pub fn end_of_week(reading: Option<&Reading>, now: Timestamp) -> Option<Timestamp> {
    let reading = reading?;
    let span = reading.usage.spans.iter().rfind(|s| s.is_long())?;
    let is_waiting = span.used <= 0.0 && span.resets_at?.duration_since(reading.read_at?) > SignedDuration::from_mins(span.minutes) - JUST_STARTED;
    current(span, now).resets_at.filter(|_| !is_waiting)
}

/// The ones of one platform, by the id of the account.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Temporaries(pub BTreeMap<String, Temporary>);

fn file(place: &Place) -> std::path::PathBuf {
    place.state.join("temporary.json")
}

impl Temporaries {
    pub fn load(place: &Place) -> Result<Temporaries, String> {
        let bad = |e: String| format!("{}: {e}. The caps of the config hold", file(place).display());
        let Some(bytes) = files::read(&file(place)).map_err(|e| bad(e.to_string()))? else { return Ok(Temporaries::default()) };
        let all: Temporaries = serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
        all.0.values().try_for_each(Temporary::check).map_err(bad)?;
        Ok(all)
    }

    /// None of them when the file is broken, with what is wrong.
    pub fn or_none(place: &Place) -> (Temporaries, Option<String>) {
        Temporaries::load(place).map_or_else(|e| (Temporaries::default(), Some(e)), |all| (all, None))
    }

    /// The caller is alone with the config.
    pub fn save(&self, place: &Place) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        files::private_dir(&place.state).and_then(|()| files::write_atomic(&file(place), &bytes)).map_err(|e| format!("temporary caps: {e}"))
    }

    pub fn of(&self, id: &str, reading: Option<&Reading>, now: Timestamp) -> Option<&Temporary> {
        self.0.get(id).filter(|t| t.holds(reading, now))
    }

    pub fn has_ended(&self, readings: &Readings, now: Timestamp) -> bool {
        self.0.iter().any(|(id, t)| !t.holds(readings.0.get(id), now))
    }

    pub fn in_force(mut self, readings: &Readings, now: Timestamp) -> BTreeMap<String, Temporary> {
        self.0.retain(|id, t| t.holds(readings.0.get(id), now));
        self.0
    }
}

pub fn forget_ended(place: &Place, readings: &Readings, now: Timestamp) -> Result<(), String> {
    let _alone = Paths::under(&place.home).alone_with_config()?;
    // Again: somebody may have set new ones meanwhile.
    let all = Temporaries::load(place)?;
    if all.has_ended(readings, now) { Temporaries(all.in_force(readings, now)).save(place) } else { Ok(()) }
}
