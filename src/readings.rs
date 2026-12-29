//! The last usage of every account, kept between runs, and when to ask again.

use crate::files;
use crate::logins::Login;
use crate::platform::Usage;
use crate::server::FetchError;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::Path;

const FIRST_BACKOFF: SignedDuration = SignedDuration::from_mins(5);
const LAST_BACKOFF: SignedDuration = SignedDuration::from_mins(30);

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub read_at: Option<Timestamp>,
    #[serde(flatten)]
    pub usage: Usage,
    pub retry_at: Option<Timestamp>,
    #[serde(default)]
    pub failures: u32,
    /// The server refused the login, and a renewal did not help or was not needed. A reading that works ends this.
    #[serde(default)]
    pub renewed: bool,
}

impl Reading {
    pub fn due(&self, now: Timestamp, pace: SignedDuration) -> bool {
        self.read_at.is_none_or(|at| now.duration_since(at) >= pace) && self.retry_at.is_none_or(|at| at <= now)
    }

    /// `asked`: how long the server wants to be left alone.
    pub fn failed(&mut self, now: Timestamp, asked: Option<SignedDuration>) {
        let doubled = SignedDuration::from_secs(FIRST_BACKOFF.as_secs() << self.failures.min(8)).min(LAST_BACKOFF);
        self.failures += 1;
        self.retry_at = Some(now + asked.unwrap_or(doubled));
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Readings(pub BTreeMap<String, Reading>);

impl Readings {
    /// A broken file only costs one round of requests.
    pub fn load(path: &Path) -> Readings {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        files::write_atomic(path, &serde_json::to_vec_pretty(self)?)
    }

    /// Asks for every reading that is due. Returns the accounts it asked for, with the error if there was one.
    pub fn refresh(
        &mut self,
        logins: &[Login],
        now: Timestamp,
        pace: impl Fn(&Login, &Reading) -> SignedDuration,
        fetch: impl Fn(&Login) -> Result<Usage, FetchError>,
    ) -> Vec<(String, Option<FetchError>)> {
        let mut asked = Vec::new();
        for login in logins.iter().filter(|l| l.usable && l.expires_at > now) {
            let reading = self.0.entry(login.id.clone()).or_default();
            if !reading.due(now, pace(login, reading)) {
                continue;
            }
            let error = match fetch(login) {
                Ok(usage) => {
                    *reading = Reading { read_at: Some(now), usage, ..Reading::default() };
                    None
                }
                Err(e) => {
                    reading.failed(now, if let FetchError::RateLimited(asked) = &e { *asked } else { None });
                    Some(e)
                }
            };
            asked.push((login.id.clone(), error));
        }
        asked
    }
}
