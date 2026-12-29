//! GitHub Copilot CLI: its config file and its server. docs/copilot-login.md says how Copilot CLI uses them.

use super::{About, Credential, Platform, Span, Switching, Usage, encoded, plain};
use crate::files::{self, step};
use crate::json;
use crate::server::{Api, FetchError, RenewError, agent, checked};
use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, TimestampRound, Unit};
use serde_json::{Map, Value, json as value};
use std::any::Any;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const GITHUB: &str = "github.com";
const API: &str = "https://api.github.com";
/// The quota is one of a calendar month, whatever its length.
const MONTH: i64 = 30 * 24 * 60;
const HEADER: &str = "// User settings belong in settings.json.\n// This file is managed automatically.\n";

pub struct Copilot;

fn folder(home: &Path) -> PathBuf {
    home.join(".copilot")
}

fn config_file(home: &Path) -> PathBuf {
    folder(home).join("config.json")
}

/// Copilot CLI reads config.json as JSONC (comments and all), like VS Code.
fn strip_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let (mut string, mut escape) = (false, false);
    while let Some(c) = chars.next() {
        if string {
            out.push(c);
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                string = false;
            }
            continue;
        }
        if c == '"' {
            string = true;
            out.push(c);
        } else if c == '/' && chars.peek() == Some(&'/') {
            chars.next();
            for n in chars.by_ref() {
                if n == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else if c == '/' && chars.peek() == Some(&'*') {
            chars.next();
            let mut previous = '\0';
            for n in chars.by_ref() {
                if previous == '*' && n == '/' {
                    break;
                }
                previous = n;
                if n == '\n' {
                    out.push('\n');
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn read_config(path: &Path) -> Result<Option<Map<String, Value>>, String> {
    let Some(bytes) = files::read(path).map_err(|e| format!("{}: {e}", path.display()))? else { return Ok(None) };
    let text = std::str::from_utf8(&bytes).map_err(|_| format!("{}: not text", path.display()))?;
    let parsed: Value = serde_json::from_str(&strip_comments(text)).map_err(|e| format!("{}: {}", path.display(), json::error(&e)))?;
    match parsed {
        Value::Object(map) => Ok(Some(map)),
        _ => Err(format!("{} has another shape", path.display())),
    }
}

/// The keys of authTokens that belong to one account; another login can have a longer name.
fn token_keys(host: &str, login: &str) -> (String, String) {
    let base = format!("{host}:{login}");
    (base.clone(), format!("{base}:github"))
}

/// The active account and its tokens, or None when nobody is signed in.
fn credential_in(config: &Map<String, Value>) -> Result<Option<Credential>, String> {
    let users = match config.get("loggedInUsers") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(users)) => users,
        Some(_) => return Err("loggedInUsers has another shape".into()),
    };
    if users.is_empty() {
        return Ok(None);
    }
    let last = config.get("lastLoggedInUser").filter(|v| v.is_object());
    let user = match last {
        Some(last) => {
            let (host, login) = (last["host"].as_str().unwrap_or_default(), last["login"].as_str().unwrap_or_default());
            users.iter().find(|u| is_user(u, host, login)).ok_or("lastLoggedInUser is not one of loggedInUsers")?
        }
        None if users.len() == 1 => &users[0],
        None => return Err("lastLoggedInUser is missing".into()),
    };
    let (host, login) = match (user["host"].as_str(), user["login"].as_str()) {
        (Some(h), Some(l)) if !h.is_empty() && !l.is_empty() => (h, l),
        _ => return Err("a login in loggedInUsers has another shape".into()),
    };
    let (base, github) = token_keys(host, login);
    let mut tokens = Map::new();
    if let Some(all) = config.get("authTokens") {
        let all = all.as_object().ok_or("authTokens has another shape")?;
        for (key, value) in all {
            if *key == base || *key == github {
                tokens.insert(key.clone(), value.clone());
            }
        }
    }
    if tokens.is_empty() {
        return Err("Copilot CLI keeps its login in the system keyring, where altctl cannot replace it. Put \"storeTokenPlaintext\": true \
                    into ~/.copilot/settings.json, then sign in again in Copilot CLI itself: copilot login"
            .into());
    }
    // Both spellings stand for the same token; some sign-ins write only one of them.
    let has_token = |v: &Value| v["token"].as_str().is_some_and(|t| !t.is_empty());
    match (tokens.get(&base).filter(|v| has_token(v)).cloned(), tokens.get(&github).filter(|v| has_token(v)).cloned()) {
        (Some(one), None) => {
            tokens.insert(github, one);
        }
        (None, Some(one)) => {
            tokens.insert(base, one);
        }
        _ => {}
    }
    Ok(Some(Credential { login: tokens, account: user.clone() }))
}

fn token_in<'a>(credential: &'a Credential, host: &str, login: &str) -> &'a str {
    let (base, github) = token_keys(host, login);
    credential.login.get(&github).or_else(|| credential.login.get(&base)).and_then(|v| v["token"].as_str()).unwrap_or_default()
}

/// Whose login this is: the host with its scheme, and the name there.
fn who(credential: &Credential) -> (&str, &str) {
    let of = |key: &str| credential.account[key].as_str().unwrap_or_default();
    (of("host"), of("login"))
}

fn host_name(host: &str) -> &str {
    host.strip_prefix("https://").unwrap_or(host).trim_end_matches('/')
}

/// The GitHub login, and on another host than github.com also the host.
fn account_id(host: &str, login: &str) -> Option<String> {
    if host_name(host) == GITHUB {
        return plain(login).then(|| login.into());
    }
    (!host.is_empty() && !login.is_empty()).then(|| encoded(&format!("{login}@{}", host_name(host))))
}

fn is_user(user: &Value, host: &str, login: &str) -> bool {
    user["host"].as_str() == Some(host) && user["login"].as_str().is_some_and(|l| l.eq_ignore_ascii_case(login))
}

fn write_config(home: &Path, config: Map<String, Value>) -> Result<(), String> {
    let file = config_file(home);
    let mut bytes = HEADER.as_bytes().to_vec();
    serde_json::to_writer_pretty(&mut bytes, &Value::Object(config)).map_err(|e| json::error(&e))?;
    bytes.push(b'\n');
    files::private_dir(&folder(home)).and_then(|()| files::write_atomic(&file, &bytes)).map_err(|e| format!("{}: {e}", file.display()))
}

impl Platform for Copilot {
    fn key(&self) -> &'static str {
        "copilot"
    }

    fn program(&self) -> &'static str {
        "Copilot CLI"
    }

    fn switching(&self) -> Option<&dyn Switching> {
        Some(self)
    }

    fn live(&self, home: &Path) -> Result<Option<Credential>, String> {
        let Some(config) = read_config(&config_file(home))? else { return Ok(None) };
        credential_in(&config)
    }

    fn about(&self, credential: &Credential) -> About {
        let (host, login) = who(credential);
        About {
            id: account_id(host, login),
            email: login.into(),
            plan: None,
            expires_at: Timestamp::MAX,
            login_ends_at: None,
            blank: token_in(credential, host, login).is_empty(),
        }
    }

    fn usage(&self, _home: &Path, api: &Api, credential: &Credential) -> Result<Usage, FetchError> {
        let (host, login) = who(credential);
        // A token goes only to the server that it came from.
        if host_name(host) != GITHUB {
            return Err(FetchError::Failed(format!("usage: altctl asks only {GITHUB}, and this login is from {}", host_name(host))));
        }
        let reply = agent(Duration::from_secs(10))
            .get(format!("{}/copilot_internal/user", api.at(API)))
            .header("authorization", format!("token {}", token_in(credential, host, login)))
            .header("accept", "application/json")
            .header("user-agent", concat!("altctl/", env!("CARGO_PKG_VERSION")))
            .call();
        parse_usage(&checked(reply, "usage")?).map_err(FetchError::Failed)
    }

    fn misnamed(&self, email: &str) -> Option<&'static str> {
        email.contains('@').then_some("altctl knows an account of Copilot CLI by its GitHub login; write that one as the email")
    }
}

impl Switching for Copilot {
    /// Copilot CLI watches its home directory and reloads the active login when config.json changes.
    fn follows(&self) -> bool {
        true
    }

    fn write(&self, home: &Path, credential: &Credential) -> Result<(), String> {
        let user = credential.account.as_object().ok_or("the login has no user")?;
        let (host, login) = match (user.get("host").and_then(Value::as_str), user.get("login").and_then(Value::as_str)) {
            (Some(h), Some(l)) if !h.is_empty() && !l.is_empty() => (h, l),
            _ => return Err("the login has no user".into()),
        };
        let mut config = read_config(&config_file(home))?.unwrap_or_default();
        let tokens = config.entry("authTokens").or_insert_with(|| Value::Object(Map::new()));
        let tokens = tokens.as_object_mut().ok_or("authTokens has another shape")?;
        for (key, value) in &credential.login {
            tokens.insert(key.clone(), value.clone());
        }
        let (base, github) = token_keys(host, login);
        if let Some(token) = tokens.get(&github).or_else(|| tokens.get(&base)).cloned() {
            tokens.entry(base).or_insert_with(|| token.clone());
            tokens.entry(github).or_insert(token);
        } else {
            return Err("the login has no token".into());
        }
        let users = config.entry("loggedInUsers").or_insert_with(|| Value::Array(Vec::new()));
        let users = users.as_array_mut().ok_or("loggedInUsers has another shape")?;
        let row = Value::Object(user.clone());
        match users.iter().position(|u| is_user(u, host, login)) {
            Some(at) => users[at] = row,
            None => users.push(row),
        }
        config.insert("lastLoggedInUser".into(), value!({ "host": host, "login": login }));
        write_config(home, config)?;
        step("login-written");
        Ok(())
    }

    /// Copilot CLI keeps the tokens of all its accounts, also after a switch.
    fn forget(&self, home: &Path, credential: &Credential) -> Result<(), String> {
        let Some(mut config) = read_config(&config_file(home))? else { return Ok(()) };
        let before = config.clone();
        let (host, login) = who(credential);
        let (base, github) = token_keys(host, login);
        if let Some(Value::Object(tokens)) = config.get_mut("authTokens") {
            tokens.retain(|key, _| !key.eq_ignore_ascii_case(&base) && !key.eq_ignore_ascii_case(&github));
        }
        if let Some(Value::Array(users)) = config.get_mut("loggedInUsers") {
            users.retain(|u| !is_user(u, host, login));
        }
        if config == before { Ok(()) } else { write_config(home, config) }
    }

    /// Copilot CLI reads config.json under a lock of its own only while it writes; an atomic rename is enough for it to see.
    fn hold_still(&self, _home: &Path) -> Result<Box<dyn Any>, String> {
        Ok(Box::new(()))
    }

    fn sign_in_options(&self) -> &'static [&'static str] {
        &["--device-code", "--web-flow"]
    }

    fn sign_in(&self, dir: &Path, how: &[&str]) -> Result<Command, String> {
        let flow = how.first().copied().unwrap_or("--device-code");
        // Without this, Copilot CLI puts the token in the system keyring and altctl cannot move it.
        files::write_atomic(&dir.join("settings.json"), b"{\"storeTokenPlaintext\": true}\n").map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut command = Command::new("copilot");
        command.args(["login", flow]).env("COPILOT_HOME", dir);
        for name in ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN", "COPILOT_OFFLINE"] {
            command.env_remove(name);
        }
        Ok(command)
    }

    fn signed_in(&self, dir: &Path) -> Result<Option<Credential>, String> {
        let Some(config) = read_config(&dir.join("config.json"))? else { return Ok(None) };
        credential_in(&config)
    }

    /// A GitHub OAuth login has no refresh token in config.json. A refused one needs a new sign-in.
    fn renew(&self, _home: &Path, _api: &Api, _credential: &Credential, _now: Timestamp) -> Result<Credential, RenewError> {
        Err(RenewError::Dead)
    }

    fn fresh(&self) -> SignedDuration {
        SignedDuration::from_hours(24)
    }
}

/// When the quota empties. The server says it up to three times: with a time, only the day, and in seconds.
fn reset_at(body: &Value, chosen: &Value) -> Result<Option<Timestamp>, String> {
    let day = |t: &str| t.parse::<Date>().and_then(|d| TimeZone::UTC.to_timestamp(d.to_datetime(Time::midnight())));
    let said = ["quota_reset_date_utc", "quota_reset_date"].map(|key| body[key].as_str());
    let written = said.iter().flatten().find_map(|t| t.parse::<Timestamp>().or_else(|_| day(t)).ok());
    let seconds = || chosen["quota_reset_at"].as_i64().filter(|s| *s > 0).and_then(|s| Timestamp::from_second(s).ok());
    let at = written.or_else(seconds).and_then(|t| t.round(TimestampRound::new().smallest(Unit::Minute)).ok());
    if at.is_none() && said.iter().any(Option::is_some) { Err("usage: the quota has no valid reset time".into()) } else { Ok(at) }
}

/// The monthly Copilot quota that the CLI counts: premium requests when the plan has them, else chat or completions.
pub fn parse_usage(body: &str) -> Result<Usage, String> {
    let body: Value = serde_json::from_str(body).map_err(|_| "usage: not JSON".to_string())?;
    let snaps = body.get("quota_snapshots").and_then(Value::as_object).ok_or("usage: no quota_snapshots")?;
    let has_quota = |v: &Value| {
        v["unlimited"].as_bool() == Some(true)
            || v["has_quota"].as_bool() == Some(true)
            || v["entitlement"].as_f64().is_some_and(|n| n > 0.0)
            || v["remaining"].as_f64().is_some_and(|n| n > 0.0)
            || v["quota_remaining"].as_f64().is_some_and(|n| n > 0.0)
    };
    let chosen = ["premium_interactions", "chat", "completions"]
        .into_iter()
        .find_map(|key| snaps.get(key).filter(|v| has_quota(v)))
        .or_else(|| snaps.values().find(|v| has_quota(v)))
        .ok_or("usage: no quota")?;
    let used = if chosen["unlimited"].as_bool() == Some(true) {
        0.0
    } else if let Some(remaining) = chosen["percent_remaining"].as_f64() {
        (100.0 - remaining).clamp(0.0, 100.0)
    } else if let (Some(entitlement), Some(remaining)) = (chosen["entitlement"].as_f64(), chosen["remaining"].as_f64())
        && entitlement > 0.0
    {
        (100.0 * (1.0 - remaining / entitlement)).clamp(0.0, 100.0)
    } else if chosen["entitlement"].as_f64().is_some_and(|all| all > 0.0) {
        100.0
    } else {
        return Err("usage: quota has another shape".into());
    };
    let resets_at = reset_at(&body, chosen)?;
    Ok(Usage { plan: body["copilot_plan"].as_str().map(String::from), spans: vec![Span { minutes: MONTH, used, resets_at }] })
}
