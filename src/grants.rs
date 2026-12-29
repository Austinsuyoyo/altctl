//! Saved limit resets ("grants"): what altctl knows of them, and that none is spent twice.
//! Asking for them and spending them is `platform::Resets`.

use crate::files;
use crate::platform::Place;
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fs;
use std::io::{self, Read};

/// With the same request id the server counts a repeated claim once.
const TRIES: u32 = 3;
const LOOK_EVERY: SignedDuration = SignedDuration::from_hours(1);
/// At the limit a claim needs an answer that is not older than this.
const LOOK_AT_LIMIT: SignedDuration = SignedDuration::from_mins(5);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    /// Empties the week, and 5h with it.
    #[default]
    Full,
    /// Empties only what the model Fable used. Never spent without the user.
    Fable,
}

/// A saved reset. Other kinds than these two are not kept. A field with a default came later than the first files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    #[serde(default)]
    pub kind: Kind,
    #[serde(default = "one")]
    pub left: i64,
    pub usable_now: bool,
    pub ends_at: Option<Timestamp>,
    /// Percent of the Fable limit, when the server said it.
    #[serde(default)]
    pub used: Option<f64>,
    /// What Fable used goes back to the week too.
    #[serde(default)]
    pub gives_back: bool,
}

fn one() -> i64 {
    1
}

impl Grant {
    pub fn lasts(&self, now: Timestamp) -> bool {
        self.ends_at.is_none_or(|at| at > now)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Seen {
    at: Timestamp,
    grants: Vec<Grant>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Claim {
    request_id: String,
    tries: u32,
    /// What the server said for good.
    result: Option<String>,
}

/// Kept on disk, so that a crash never makes a second claim out of one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Grants {
    #[serde(default)]
    seen: BTreeMap<String, Seen>,
    #[serde(default)]
    claims: BTreeMap<String, Claim>,
}

#[derive(Debug, PartialEq)]
pub enum Claimed {
    /// The limits are empty now, by this claim or by an earlier try of it.
    Reset,
    No(String),
}

/// What a server says to a claim.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Reset,
    /// It refuses this one for good.
    No(String),
    /// Nobody knows whether it worked.
    Lost(String),
}

fn key(account: &str, grant: &str) -> String {
    format!("{account}/{grant}")
}

impl Grants {
    pub fn load(place: &Place) -> Result<Grants, String> {
        // Not an empty one when it is broken: that would forget the claims.
        let bytes = files::read(&place.state.join("grants.json")).map_err(|e| format!("grants: {e}"))?;
        bytes.map_or(Ok(Grants::default()), |b| serde_json::from_slice(&b).map_err(|_| "grants.json has another shape".into()))
    }

    pub fn save(&self, place: &Place) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        files::write_atomic(&place.state.join("grants.json"), &bytes).map_err(|e| format!("grants: {e}"))
    }

    /// Every reset that the account has, in the order of the server.
    pub fn saved(&self, account: &str, now: Timestamp) -> Vec<Grant> {
        self.seen.get(account).into_iter().flat_map(|s| &s.grants).filter(|g| g.lasts(now)).cloned().collect()
    }

    /// The full reset that would be spent next.
    pub fn next(&self, account: &str, now: Timestamp) -> Option<&Grant> {
        let open = |g: &&Grant| {
            g.kind == Kind::Full && g.lasts(now) && self.claims.get(&key(account, &g.id)).is_none_or(|c| c.result.is_none() && c.tries < TRIES)
        };
        self.seen.get(account)?.grants.iter().find(open)
    }

    pub fn look_due(&self, account: &str, at_limit: bool, now: Timestamp) -> bool {
        let pace = if at_limit && self.next(account, now).is_some() { LOOK_AT_LIMIT } else { LOOK_EVERY };
        self.seen.get(account).is_none_or(|s| now.duration_since(s.at) >= pace)
    }

    /// After an error the old answer stays, and the next look waits as after a good one.
    pub fn looked(&mut self, account: &str, answer: Option<Vec<Grant>>, now: Timestamp) {
        let seen = self.seen.entry(account.into()).or_insert(Seen { at: now, grants: Vec::new() });
        seen.at = now;
        if let Some(grants) = answer {
            seen.grants = grants;
        }
    }

    /// The user wants this one again, and the server says that there is one left: a new claim, not a repeated one.
    pub fn reopen(&mut self, account: &str, grant: &str) {
        self.claims.retain(|k, c| *k != key(account, grant) || c.result.is_none());
    }

    /// Spends a reset. The claim is on the disk before the server hears of it. `send` gets the request id.
    pub fn claim(&mut self, place: &Place, account: &str, grant: &str, send: impl FnOnce(&str) -> Answer) -> Result<Claimed, String> {
        let claim = match self.claims.entry(key(account, grant)) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => e.insert(Claim { request_id: request_id().map_err(|e| e.to_string())?, tries: 0, result: None }),
        };
        claim.tries += 1;
        let request = claim.request_id.clone();
        self.save(place)?;
        files::step("claiming");
        let answer = send(&request);
        files::step("claimed");
        let (result, claimed) = match answer {
            Answer::Lost(e) => return Err(e),
            Answer::Reset => ("reset".into(), Claimed::Reset),
            Answer::No(why) => (why.clone(), Claimed::No(why)),
        };
        if let Some(claim) = self.claims.get_mut(&key(account, grant)) {
            claim.result = Some(result);
        }
        // What is left of it shows with the next look.
        self.seen.remove(account);
        self.save(place)?;
        Ok(claimed)
    }
}

fn request_id() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
