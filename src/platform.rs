//! What altctl must know about a kind of account. Everything else is the same for all of them.
//!
//! To add one: a file beside the other platform files with an `impl Platform`, a `pub mod`, and a place in `ALL`. Then its
//! usage is on the screen. With an `impl Switching` too it has its commands, its store and its renewals.

pub mod agy;
pub mod claude;
pub mod codex;
pub mod copilot;

use crate::files::Paths;
use crate::grants::{Answer, Grant};
use crate::server::{Api, FetchError, RenewError};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::any::Any;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The screen and the questions show them in this order.
pub static ALL: [&dyn Platform; 4] = [&claude::Claude, &codex::Codex, &copilot::Copilot, &agy::Agy];

pub fn find(key: &str) -> Option<&'static dyn Platform> {
    ALL.into_iter().find(|p| p.key() == key)
}

/// How the user writes a command for a platform.
pub fn command(key: &str, name: &str) -> String {
    format!("altctl {name} {key}")
}

/// The platforms that have something on this computer.
pub fn used(paths: &Paths) -> impl Iterator<Item = Place> {
    ALL.map(|p| paths.at(p)).into_iter().filter(Place::is_used)
}

/// What the files of a program hold about one account. Only the file of the platform knows the keys in it,
/// and it keeps the ones that it does not know.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Credential {
    /// With the tokens.
    pub login: Map<String, Value>,
    /// What the program keeps apart from the tokens. Null if there is nothing, or if it was never seen.
    #[serde(default)]
    pub account: Value,
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("<credential>")
    }
}

/// What a credential says about itself.
#[derive(Debug, Default)]
pub struct About {
    /// The same after every renewal and every new sign-in. Also a file name, see `plain`. None: it does not say.
    pub id: Option<String>,
    /// Empty: it does not say.
    pub email: String,
    pub plan: Option<String>,
    /// The end of the token that asks for the usage.
    pub expires_at: Timestamp,
    /// When the account must sign in again, however often its token was renewed.
    pub login_ends_at: Option<Timestamp>,
    /// Nobody can use it: the program took the tokens out.
    pub blank: bool,
}

/// May this stand in the id of an account? Every part of an id must.
pub fn plain(part: &str) -> bool {
    !part.is_empty() && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

/// Any text as a part of an id. Two texts never become the same one.
pub fn encoded(text: &str) -> String {
    let byte = |b: u8| if b.is_ascii_alphanumeric() || b == b'-' { char::from(b).to_string() } else { format!("_{b:02x}") };
    text.bytes().map(byte).collect()
}

/// A limit that empties at a time. Every platform and every plan has its own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub minutes: i64,
    /// Percent.
    pub used: f64,
    /// To the minute: the order of the accounts must not follow parts of a second. None: it starts with the next message.
    pub resets_at: Option<Timestamp>,
}

impl Span {
    /// Of a day or more: the owner needs what is left of it.
    pub fn is_long(&self) -> bool {
        self.minutes >= 24 * 60
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub plan: Option<String>,
    /// The shortest first. No default: notes of an older version without it must be read again, not taken for empty ones.
    pub spans: Vec<Span>,
}

/// A platform on this computer.
#[derive(Clone)]
pub struct Place {
    pub platform: &'static dyn Platform,
    /// Of the user.
    pub home: PathBuf,
    /// What altctl notes about its accounts.
    pub state: PathBuf,
    /// Their logins.
    pub store: PathBuf,
}

impl Paths {
    pub fn at(&self, platform: &'static dyn Platform) -> Place {
        let (state, store) = (".local/state/altctl", ".local/share/altctl");
        let of = |dir: &str| self.home.join(dir).join(platform.key());
        Place { platform, home: self.home.clone(), state: of(state), store: of(store) }
    }
}

/// How to try out the installed version of a program, before altctl touches its files.
pub struct Trial {
    pub version: String,
    /// In Python. It ends with 0 when all is as it was, and with 3 when this computer cannot run it.
    pub script: &'static str,
}

pub trait Platform: Sync {
    /// In commands and in the config, and the name of its directories.
    fn key(&self) -> &'static str;

    /// What people call the program that uses the login.
    fn program(&self) -> &'static str;

    /// How to change the account that the program uses. None: altctl only shows the usage.
    fn switching(&self) -> Option<&dyn Switching>;

    /// The login that the program uses now. None: nobody is signed in.
    /// An error stops every switch: a login that altctl does not understand is never replaced.
    fn live(&self, home: &Path) -> Result<Option<Credential>, String>;

    fn about(&self, credential: &Credential) -> About;

    fn usage(&self, home: &Path, api: &Api, credential: &Credential) -> Result<Usage, FetchError>;

    /// Does the program renew its login when it is asked for the usage? Then the end of the active token does not matter.
    fn renews_when_asked(&self) -> bool {
        false
    }

    /// What is wrong with this `email` of an entry in the config. None: an account can have it.
    fn misnamed(&self, _email: &str) -> Option<&'static str> {
        None
    }

    /// None: the platform has no saved limit resets, or altctl does not know them.
    fn resets(&self, _home: &Path) -> Result<Option<Box<dyn Resets>>, String> {
        Ok(None)
    }
}

impl dyn Platform {
    /// Do the rules choose among its accounts?
    pub fn has_rules(&self) -> bool {
        self.switching().is_some()
    }
}

/// Everything that changes the login of a program.
pub trait Switching {
    /// Does a program that is open go on with the new account after a switch? If not, a switch is for the next start.
    fn follows(&self) -> bool;

    /// Makes this the login that the program uses. The caller has the guard of `hold_still`.
    fn write(&self, home: &Path, credential: &Credential) -> Result<(), String>;

    /// Keeps the program from changing its login as long as the guard lives. No network while somebody has it.
    fn hold_still(&self, home: &Path) -> Result<Box<dyn Any>, String>;

    /// The words that the user can write after `altctl login <agent>`.
    fn sign_in_options(&self) -> &'static [&'static str] {
        &[]
    }

    /// The program's own sign-in, with its files in `dir` and not in the home of the user. `how`: some of the options.
    fn sign_in(&self, dir: &Path, how: &[&str]) -> Result<Command, String>;

    /// The login that a sign-in left in `dir`. None: nobody signed in.
    fn signed_in(&self, dir: &Path) -> Result<Option<Credential>, String>;

    /// New tokens for a login that the program does not use. The old ones may work only once.
    fn renew(&self, home: &Path, api: &Api, credential: &Credential, now: Timestamp) -> Result<Credential, RenewError>;

    /// An idle login is renewed when less than this is left of its token.
    fn fresh(&self) -> SignedDuration {
        SignedDuration::from_mins(10)
    }

    /// Takes a login that is not in use out of the files of the program, if it keeps such ones.
    fn forget(&self, _home: &Path, _credential: &Credential) -> Result<(), String> {
        Ok(())
    }

    /// Repairs what a crash left in the files of the program. `known`: the copy of the live login in the store.
    fn mend(&self, _place: &Place, _live: &Credential, _known: Option<&Credential>) -> Result<(), String> {
        Ok(())
    }

    /// Is a program open that started before this switch, and goes on with the account of before?
    fn left_behind(&self, _home: &Path, _switched: Timestamp) -> bool {
        false
    }

    /// None: there is nothing to try out.
    fn trial(&self, _home: &Path) -> Option<Trial> {
        None
    }
}

/// Limit resets that the platform gave to an account, to be spent at any time.
pub trait Resets {
    fn look(&self, api: &Api, credential: &Credential, now: Timestamp) -> Result<Vec<Grant>, FetchError>;

    /// `request`: the server counts a claim with the same one only once.
    fn claim(&self, api: &Api, credential: &Credential, grant: &str, request: &str) -> Answer;
}
