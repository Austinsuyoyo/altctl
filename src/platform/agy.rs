//! Antigravity CLI (agy): its login file, and the installed agy for everything that needs Google. altctl itself sends no
//! token of it anywhere. docs/agy-login.md says how agy uses the file, and what its terms say about this.

use super::{About, Credential, Platform, Span, Switching, Trial, Usage, encoded};
use crate::files::{self, Paths, step};
use crate::json;
use crate::program::{self, NOT_FOUND, TOO_SLOW};
use crate::server::{Api, FetchError, RenewError};
use jiff::{Timestamp, TimestampRound, Unit};
use serde_json::{Map, Value};
use std::any::Any;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

const FOLDER: &str = ".gemini/antigravity-cli";
const LOGIN: &str = "antigravity-oauth-token-unified";
/// Empty. Without it agy says that nobody is signed in.
const SESSION: &str = "antigravity-oauth-token-unified-session";
/// In seconds. It answers in about one.
const PATIENCE: u32 = 30;
/// These make agy use another login than the one in its file.
const OTHER_LOGINS: [&str; 3] = ["AGY_ADC_AUTH", "AGY_ACCOUNT", "GOOGLE_APPLICATION_CREDENTIALS"];
/// What Google says of a login that works no more, in the log of agy. What agy itself says is the same without network.
const REVOKED: &str = "\"invalid_grant\"";
const APART: &str = "agy-";

pub struct Agy;

fn token<'a>(credential: &'a Credential, key: &str) -> &'a str {
    credential.login.get("token").and_then(|t| t.get(key)).and_then(Value::as_str).unwrap_or_default()
}

fn read(home: &Path) -> Result<Option<Credential>, String> {
    let path = home.join(FOLDER).join(LOGIN);
    let Some(bytes) = files::read(&path).map_err(|e| format!("{}: {e}", path.display()))? else { return Ok(None) };
    let login: Map<String, Value> = serde_json::from_slice(&bytes).map_err(|e| format!("{}: {}", path.display(), json::error(&e)))?;
    Ok(login.get("token").is_some_and(Value::is_object).then_some(Credential { login, account: Value::Null }))
}

fn write(home: &Path, login: &Map<String, Value>) -> Result<(), String> {
    let folder = home.join(FOLDER);
    let bytes = serde_json::to_vec(login).map_err(|e| json::error(&e))?;
    let write = || {
        files::private_dir(&folder)?;
        // First the one that says nothing without the other.
        files::write_atomic(&folder.join(SESSION), b"")?;
        files::write_atomic(&folder.join(LOGIN), &bytes)
    };
    write().map_err(|e| format!("{}: {e}", folder.display()))
}

/// Another home for agy, so that it neither sees nor changes the login of the user.
fn apart(command: &mut Command, home: &Path) {
    command.env("HOME", home);
    for (name, folder) in [("XDG_CONFIG_HOME", ".config"), ("XDG_CACHE_HOME", ".cache"), ("XDG_DATA_HOME", ".local/share")] {
        command.env(name, home.join(folder));
    }
    // The keyring of the desktop is the same one in every home.
    command.env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
    only_its_file(command);
}

fn only_its_file(command: &mut Command) {
    for name in OTHER_LOGINS {
        command.env_remove(name);
    }
}

/// A home with the login of an account that is not active. It goes away with this, or with the next one after a crash.
struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn of(user: &Path, login: &Map<String, Value>) -> Result<Home, String> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let state = Paths::under(user).at(&Agy).state;
        for old in fs::read_dir(&state).into_iter().flatten().flatten() {
            let pid = old.file_name().to_str().and_then(|n| n.strip_prefix(APART)?.split('-').next().map(String::from));
            if pid.is_some_and(|pid| !Path::new("/proc").join(pid).exists()) {
                let _ = fs::remove_dir_all(old.path());
            }
        }
        let home = Home(state.join(format!("{APART}{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))));
        write(&home.0, login)?;
        Ok(home)
    }

    fn asks(&self, user: &Path) -> std::io::Result<Output> {
        let mut command = program::limited(user, PATIENCE);
        command.args(["agy", "usage", "--json"]);
        apart(&mut command, &self.0);
        command.output()
    }

    fn was_revoked(&self) -> bool {
        let log = files::read(&self.0.join(FOLDER).join("cli.log")).ok().flatten().unwrap_or_default();
        String::from_utf8_lossy(&log).contains(REVOKED)
    }
}

/// What it printed, if it worked.
fn answer(out: std::io::Result<Output>) -> Result<String, String> {
    let out = out.map_err(|e| e.to_string())?;
    match out.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&out.stdout).into()),
        Some(TOO_SLOW) => Err("agy did not answer".into()),
        Some(NOT_FOUND) => Err("agy is not installed".into()),
        // Without network it also says that nobody is signed in, so its words tell nothing about the login.
        _ => Err(format!("agy ended with {}", out.status)),
    }
}

impl Platform for Agy {
    fn key(&self) -> &'static str {
        "agy"
    }

    fn program(&self) -> &'static str {
        "agy"
    }

    fn switching(&self) -> Option<&dyn Switching> {
        Some(self)
    }

    fn live(&self, home: &Path) -> Result<Option<Credential>, String> {
        read(home)
    }

    fn about(&self, credential: &Credential) -> About {
        let email = credential.login.get("id_token_email").and_then(Value::as_str).unwrap_or_default();
        About {
            id: (!email.is_empty()).then(|| encoded(email)),
            email: email.into(),
            expires_at: token(credential, "expiry").parse().unwrap_or(Timestamp::MIN),
            blank: token(credential, "refresh_token").is_empty(),
            ..About::default()
        }
    }

    fn renews_when_asked(&self) -> bool {
        true
    }

    fn usage(&self, home: &Path, _api: &Api, credential: &Credential) -> Result<Usage, FetchError> {
        let failed = |e: String| FetchError::Failed(format!("usage: {e}"));
        let is_active = read(home).ok().flatten().is_some_and(|live| self.about(&live).id == self.about(credential).id);
        let out = if is_active {
            // In the home of the user, where it can renew the login in place.
            let mut command = program::limited(home, PATIENCE);
            command.args(["agy", "usage", "--json"]).env("HOME", home);
            only_its_file(&mut command);
            command.output()
        } else {
            Home::of(home, &credential.login).map_err(failed)?.asks(home)
        };
        parse_usage(&answer(out).map_err(failed)?).map_err(FetchError::Failed)
    }
}

impl Switching for Agy {
    /// It reads the login when it starts and never looks again.
    fn follows(&self) -> bool {
        false
    }

    fn write(&self, home: &Path, credential: &Credential) -> Result<(), String> {
        write(home, &credential.login)?;
        step("login-written");
        Ok(())
    }

    /// An open agy renews its own token later, but it does not write it over the login of somebody else.
    fn hold_still(&self, home: &Path) -> Result<Box<dyn Any>, String> {
        let names = program::limited(home, 5).args(["busctl", "--user", "list"]).output().map(|o| o.stdout).unwrap_or_default();
        if String::from_utf8_lossy(&names).contains("org.freedesktop.secrets") {
            return Err("agy keeps its login in the keyring of the desktop, where altctl cannot replace it".into());
        }
        Ok(Box::new(()))
    }

    fn sign_in(&self, dir: &Path, _how: &[&str]) -> Result<Command, String> {
        let mut command = Command::new("agy");
        command.args(["login", "--no-browser"]);
        apart(&mut command, dir);
        Ok(command)
    }

    fn signed_in(&self, dir: &Path) -> Result<Option<Credential>, String> {
        read(dir)
    }

    /// agy does it, when it finds a token that ended.
    fn renew(&self, home: &Path, _api: &Api, credential: &Credential, _now: Timestamp) -> Result<Credential, RenewError> {
        let failed = |e: String| RenewError::Failed(format!("renew: {e}"));
        let mut login = credential.login.clone();
        if let Some(Value::Object(token)) = login.get_mut("token") {
            token.insert("expiry".into(), "2020-01-01T00:00:00Z".into());
        }
        let place = Home::of(home, &login).map_err(failed)?;
        let out = place.asks(home);
        // The usage can fail after the renewal worked.
        if let Some(new) = read(&place.0).ok().flatten().filter(|new| token(new, "access_token") != token(credential, "access_token")) {
            return Ok(new);
        }
        if place.was_revoked() {
            return Err(RenewError::Dead);
        }
        Err(failed(answer(out).err().unwrap_or_else(|| "agy kept the old token".into())))
    }

    fn left_behind(&self, home: &Path, switched: Timestamp) -> bool {
        program::open("agy", |variable| variable("HOME").as_deref() == Some(home)).iter().any(|started| *started < switched)
    }

    /// The file does not say its version, and to ask it takes a moment. The time of the last update tells them apart too.
    fn trial(&self, home: &Path) -> Option<Trial> {
        let updated: Timestamp = fs::metadata(home.join(".local/bin/agy")).ok()?.modified().ok()?.try_into().ok()?;
        Some(Trial { version: updated.strftime("of %Y-%m-%d %H:%M UTC").to_string(), script: include_str!("../../tests/lab/agy.py") })
    }
}

/// In minutes. None: altctl does not know this word.
fn length(window: &str) -> Option<i64> {
    Some(match window {
        "five_hour" | "5h" => 300,
        "daily" => 1440,
        "weekly" => 7 * 1440,
        "monthly" => 30 * 1440,
        _ => return None,
    })
}

/// Of the reply of `agy usage --json`. A group can have only a text, and a limit no number: agy leaves out what it does not know.
pub fn parse_usage(text: &str) -> Result<Usage, String> {
    let body: Value = serde_json::from_str(text).map_err(|_| "usage: not JSON".to_string())?;
    let groups = body["command"]["data"]["groups"].as_array().ok_or("usage: no groups")?;
    let mut spans = Vec::new();
    for bucket in groups.iter().filter_map(|g| g["buckets"].as_array()).flatten() {
        let (Some(rest), Some(minutes)) = (bucket["remaining_fraction"].as_f64(), bucket["window"].as_str().and_then(length)) else { continue };
        let minute = TimestampRound::new().smallest(Unit::Minute);
        let resets_at = bucket["reset_time"].as_str().map(|t| t.parse::<Timestamp>().and_then(|t| t.round(minute))).transpose();
        spans.push(Span {
            minutes,
            used: ((1.0 - rest) * 100.0).clamp(0.0, 100.0),
            resets_at: resets_at.map_err(|_| "usage: a limit has no valid reset time")?,
        });
    }
    if spans.is_empty() {
        return Err("usage: agy shows no limit that altctl can read".into());
    }
    spans.sort_by_key(|s| s.minutes);
    Ok(Usage { plan: None, spans })
}
