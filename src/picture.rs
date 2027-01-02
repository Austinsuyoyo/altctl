//! The facts behind the screen of `status` and `watch`, for every platform that is in use here.

use crate::config::{self, Auto, Config};
use crate::engine::{self, Mode, Round};
use crate::files::Paths;
use crate::lab;
use crate::logins::Login;
use crate::panel::Who;
use crate::platform;
use crate::screen::{Screen, Section};
use crate::server::Api;
use jiff::Timestamp;
use std::collections::BTreeMap;

struct Part {
    round: Round,
    temporary: BTreeMap<String, Timestamp>,
    login_ends: BTreeMap<String, Timestamp>,
    auto: BTreeMap<String, Auto>,
    alert: Option<String>,
}

pub struct Picture {
    parts: Vec<Part>,
    config: Config,
}

fn auto_of(round: &Round, config: &Config, login: &Login) -> Auto {
    let key = round.place.platform.key();
    match round.temporary.get(&login.id) {
        Some(temporary) => config.auto_with(key, &login.email, &temporary.limits()),
        None => config.auto(key, &login.email),
    }
}

/// Only a platform with saved resets has something to choose.
fn auto(round: &Round, config: &Config) -> BTreeMap<String, Auto> {
    let platform = round.place.platform;
    match platform.resets(&round.place.home) {
        Ok(None) => BTreeMap::new(),
        _ => round.logins.all.iter().map(|l| (l.id.clone(), auto_of(round, config, l))).collect(),
    }
}

impl Picture {
    pub fn load(paths: &Paths, api: &Api) -> Result<Picture, String> {
        let config = Config::load(paths)?;
        let rounds = Picture::rounds(paths, &config, api)?;
        Ok(Picture::new(rounds, config))
    }

    /// Looks at every platform that is in use. Trouble with one of them does not hide the others.
    pub fn rounds(paths: &Paths, config: &Config, api: &Api) -> Result<Vec<Round>, String> {
        let places: Vec<_> = platform::used(paths).collect();
        let look = |p| engine::round(p, config, api, Mode::Look).or_else(|e| if places.len() == 1 { Err(e) } else { Ok(Round::broken(p, e)) });
        places.iter().map(look).collect()
    }

    pub fn new(rounds: Vec<Round>, config: Config) -> Picture {
        let part = |round: Round| Part {
            temporary: round.temporary.iter().map(|(id, t)| (id.clone(), t.ends_at)).collect(),
            login_ends: round.logins.all.iter().filter_map(|l| Some((l.id.clone(), l.login_ends_at?))).collect(),
            auto: auto(&round, &config),
            alert: round.broken.clone().or_else(|| lab::allowed(&round.place).err()).or_else(|| round.no_temporary.clone()),
            round,
        };
        Picture { parts: rounds.into_iter().map(part).collect(), config }
    }

    /// Turns the automatic full reset of an account on or off, in the file of the user.
    pub fn change_auto(&mut self, paths: &Paths, who: &Who) -> Result<(), String> {
        let logins = self.parts.iter().filter(|p| p.round.place.platform.key() == who.platform).flat_map(|p| &p.round.logins.all);
        let login = logins.into_iter().find(|l| l.id == who.account).ok_or("this account is not here any more")?;
        // As the file is now: somebody may have changed it since.
        config::set_auto(paths, who.platform, &login.email, !Config::load(paths)?.redeems(who.platform, &login.email))?;
        self.config = Config::load(paths)?;
        for part in &mut self.parts {
            part.auto = auto(&part.round, &self.config);
        }
        Ok(())
    }

    pub fn screen<'a>(&'a self, width: usize, now: Timestamp, color: bool) -> Screen<'a> {
        let section = |Part { round, temporary, login_ends, auto, alert }: &'a Part| Section {
            key: round.place.platform.key(),
            program: round.place.platform.program(),
            left_behind: round.left_behind,
            decision: &round.decision,
            active: round.logins.active.as_deref(),
            names: &round.names,
            plans: &round.plans,
            login_ends,
            temporary,
            saved: &round.saved,
            auto,
            alert: alert.as_deref(),
        };
        Screen { sections: self.parts.iter().map(section).collect(), now, tz: &self.config.calendar.tz, width, color }
    }
}
