//! What another program, such as a panel, may change: the caps of an account, and when the rules choose it. Every
//! change says which version of the rules it was made for, so that it never undoes an edit that nobody saw.

use crate::config::Config;
use crate::edit::{Change, with_change};
use crate::engine;
use crate::files::{self, Paths, step};
use crate::platform::{self, Place};
use crate::temporary::{Temporaries, Temporary, end_of_week};
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Why there was no change. Another program needs to tell them apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Code {
    /// The rules are not the ones any more that the change was made for.
    Conflict,
    /// Nobody knows when the week of the account ends.
    UnknownReset,
    Failed,
}

#[derive(Debug, PartialEq)]
pub struct Refusal {
    pub code: Code,
    pub why: String,
}

impl From<String> for Refusal {
    fn from(why: String) -> Refusal {
        Refusal { code: Code::Failed, why }
    }
}

/// The config, and the caps that take its place for a while.
#[derive(Debug)]
pub struct Rules {
    text: String,
    pub config: Config,
    temporary: BTreeMap<&'static str, Temporaries>,
}

impl Rules {
    pub fn load(paths: &Paths) -> Result<Rules, String> {
        let bad = |e: String| format!("{}: {e}", paths.config.display());
        let text = fs::read_to_string(&paths.config).map_err(|e| bad(e.to_string()))?;
        let config = Config::parse(&text).map_err(bad)?;
        let temporary = platform::ALL.into_iter().map(|p| (p.key(), Temporaries::or_none(&paths.at(p)).0)).collect();
        Ok(Rules { text, config, temporary })
    }

    pub fn temporary(&self, place: &Place) -> &Temporaries {
        static NONE: Temporaries = Temporaries(BTreeMap::new());
        self.temporary.get(place.platform.key()).unwrap_or(&NONE)
    }

    /// The same as long as nobody changes something. Temporary caps that ended do not count, whether they are still there or not.
    pub fn revision(&self, now: Timestamp) -> String {
        let mut hasher = DefaultHasher::new();
        self.text.hash(&mut hasher);
        for (key, all) in &self.temporary {
            for (id, temporary) in all.0.iter().filter(|(_, t)| t.ends_at > now) {
                (key, id, serde_json::to_string(temporary).unwrap_or_default()).hash(&mut hasher);
            }
        }
        format!("{:016x}", hasher.finish())
    }

    fn expect(&self, revision: Option<&str>, now: Timestamp) -> Result<(), Refusal> {
        match revision {
            Some(r) if r != self.revision(now) => {
                Err(Refusal { code: Code::Conflict, why: "the rules changed since then. Look at them again, then repeat the change".into() })
            }
            _ => Ok(()),
        }
    }

    /// Writes what differs from `old`. Every file is whole at any moment. A crash between the two leaves rules that are
    /// neither the old nor the new ones, and no `undo`.
    fn save(&self, paths: &Paths, place: &Place, old: &Rules) -> Result<(), String> {
        let (new, before) = (self.temporary(place), old.temporary(place));
        if self.text != old.text {
            files::write_atomic(&paths.config, self.text.as_bytes()).map_err(|e| format!("{}: {e}", paths.config.display()))?;
        }
        step("config-changed");
        if new != before { new.save(place) } else { Ok(()) }
    }
}

/// How to take the last change back: what was there, and after which rules that still makes sense.
#[derive(Serialize, Deserialize)]
struct Undo {
    after: String,
    platform: String,
    config: String,
    temporary: Temporaries,
}

fn undo_file(paths: &Paths) -> std::path::PathBuf {
    paths.state().join("undo.json")
}

pub struct Done {
    pub rules: Rules,
    /// False: it was so already.
    pub changed: bool,
}

/// `dry`: only says what would follow.
fn finish(paths: &Paths, place: &Place, old: Rules, new: Rules, dry: bool, now: Timestamp) -> Result<Done, Refusal> {
    let changed = (&new.text, new.temporary(place)) != (&old.text, old.temporary(place));
    if changed && !dry {
        let undo = Undo {
            after: new.revision(now),
            platform: place.platform.key().into(),
            config: old.text.clone(),
            temporary: old.temporary(place).clone(),
        };
        let bytes = serde_json::to_vec(&undo).map_err(|e| e.to_string())?;
        files::write_atomic(&undo_file(paths), &bytes).map_err(|e| format!("undo: {e}"))?;
        step("undo-noted");
        new.save(paths, place, &old)?;
    }
    Ok(Done { rules: new, changed })
}

pub struct Wish<'a> {
    pub place: &'a Place,
    /// The id of the account.
    pub id: &'a str,
    /// The rules that the user saw. None: whatever they are.
    pub revision: Option<&'a str>,
}

/// Changes the rules of an account. `until_reset`: its caps only until its week ends. When the rules choose it is
/// never for a while.
pub fn set(paths: &Paths, wish: &Wish, change: &Change, until_reset: bool, dry: bool) -> Result<Done, Refusal> {
    let Wish { place, id, revision } = *wish;
    let _alone = (!dry).then(|| paths.alone_with_config()).transpose()?;
    let now = Timestamp::now();
    let old = Rules::load(paths)?;
    old.expect(revision, now)?;
    place.switching()?;
    let seen = engine::seen(place, &old.config, old.temporary(place), now);
    let login = seen.logins.find(id)?;
    let (key, email, reading) = (place.platform.key(), &login.email, seen.readings.0.get(id));
    let mut temporary = old.temporary.clone();
    let here = temporary.entry(key).or_default();
    let mut lasting = change.clone();
    if until_reset {
        if !change.has_caps() {
            return Err(Refusal::from("only caps and steps can end with the week, and there are none in this change".to_string()));
        }
        let ends_at = end_of_week(reading, now).ok_or(Refusal {
            code: Code::UnknownReset,
            why: format!("nobody knows when the week of {email} ends. It starts with the first message, or altctl run did not read it yet"),
        })?;
        let written = old.config.written(key, email);
        let (caps, steps) = match here.of(id, reading, now) {
            Some(t) => change.after(t.caps(), &t.steps),
            None => change.after(written.caps, &written.steps),
        };
        here.0.insert(id.into(), Temporary::new(ends_at, caps, steps)?);
        lasting = Change { auto: change.auto, fallback: change.fallback, ..Change::default() };
    } else if change.has_caps() {
        // They would hide the new ones until the reset.
        here.0.remove(id);
    }
    let text = if lasting == Change::default() { old.text.clone() } else { with_change(&old.text, key, email, &lasting)? };
    let config = Config::parse(&text)?;
    finish(paths, place, old, Rules { text, config, temporary }, dry, now)
}

/// Ends the temporary caps of an account now.
pub fn revert(paths: &Paths, wish: &Wish) -> Result<Done, Refusal> {
    let _alone = paths.alone_with_config()?;
    let now = Timestamp::now();
    let old = Rules::load(paths)?;
    old.expect(wish.revision, now)?;
    let mut temporary = old.temporary.clone();
    let was = temporary.get_mut(wish.place.platform.key()).and_then(|t| t.0.remove(wish.id));
    if was.is_none() {
        return Err(Refusal::from("this account has no temporary caps".to_string()));
    }
    let new = Rules { text: old.text.clone(), config: Config::parse(&old.text)?, temporary };
    finish(paths, wish.place, old, new, false, now)
}

/// Takes the last `set` or `revert` back, to the letter. Only as long as nothing else changed since.
pub fn undo(paths: &Paths, revision: Option<&str>) -> Result<(Place, Done), Refusal> {
    let _alone = paths.alone_with_config()?;
    let now = Timestamp::now();
    let old = Rules::load(paths)?;
    old.expect(revision, now)?;
    let noted = files::read(&undo_file(paths)).ok().flatten().and_then(|b| serde_json::from_slice::<Undo>(&b).ok());
    let noted = noted.filter(|u| u.after == old.revision(now)).ok_or("there is no change to take back".to_string())?;
    let place = platform::find(&noted.platform).map(|p| paths.at(p)).ok_or("there is no change to take back".to_string())?;
    let mut temporary = old.temporary.clone();
    temporary.insert(place.platform.key(), noted.temporary);
    let config = Config::parse(&noted.config)?;
    let new = Rules { text: noted.config, config, temporary };
    new.save(paths, &place, &old)?;
    let _ = files::remove(&undo_file(paths));
    Ok((place, Done { rules: new, changed: true }))
}
