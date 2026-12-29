//! Claude Code: its login files, its locks and its server.
//! docs/claude-code-login.md says how Claude Code itself uses them.

mod resets;

use super::{About, Credential, Place, Platform, Resets, Span, Switching, Trial, Usage, plain};
use crate::files::{self, step};
use crate::server::{Api, FetchError, RenewError, agent, checked};
use crate::{json, lab};
use jiff::{SignedDuration, Timestamp, TimestampRound, Unit};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::any::Any;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

pub use resets::parse as parse_resets;

const LOGIN: &str = "claudeAiOauth";
const ACCOUNT: &str = "oauthAccount";
const TOKENS: &str = "https://platform.claude.com";
pub const API: &str = "https://api.anthropic.com";
/// The client that Claude Code signs in as; a refresh token works only for the client it was made for.
const CLIENT: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
/// Claude Code gives up on a lock after about 8 seconds and goes on with an old token.
const PATIENCE: Duration = Duration::from_secs(5);
/// Claude Code touches a lock that it holds every few seconds, so this one has no owner.
const ABANDONED: Duration = Duration::from_secs(120);
/// With one of these, Claude Code would sign in somewhere else or not at all.
const NOT_FOR_SIGN_IN: [&str; 4] = ["CLAUDE_SECURESTORAGE_CONFIG_DIR", "CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];

pub struct Claude;

fn login_file(home: &Path) -> PathBuf {
    home.join(".claude/.credentials.json")
}

fn config_file(home: &Path) -> PathBuf {
    home.join(".claude.json")
}

fn text<'a>(credential: &'a Credential, key: &str) -> &'a str {
    credential.login.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// The login in a file of Claude Code. None: nobody is signed in.
pub fn parse_login(bytes: &[u8]) -> Result<Option<Credential>, String> {
    let file: Map<String, Value> = serde_json::from_slice(bytes).map_err(|e| json::error(&e))?;
    match file.get(LOGIN) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(login)) => Ok(Some(Credential { login: login.clone(), account: Value::Null })),
        Some(_) => Err(format!("{LOGIN} has another shape")),
    }
}

/// `oauthAccount` counts only if it belongs to the login.
fn read(login: &Path, config: &Path) -> Result<Option<Credential>, String> {
    let found = files::read(login).map_err(|e| e.to_string())?.map_or(Ok(None), |b| parse_login(&b))?;
    let account = |c: &Credential| {
        let config: Map<String, Value> = serde_json::from_slice(&fs::read(config).ok()?).ok()?;
        config.get(ACCOUNT).filter(|a| a.get("accountUuid").and_then(Value::as_str) == Some(text(c, "accountUuid"))).cloned()
    };
    Ok(found.map(|c| Credential { account: account(&c).unwrap_or_default(), ..c }))
}

fn write_account(home: &Path, account: &Value) -> Result<Vec<u8>, String> {
    let file = config_file(home);
    let config = files::read(&file).map_err(|e| e.to_string())?;
    json::set(config.as_deref().unwrap_or(b"{}"), ACCOUNT, account).map_err(|e| format!("{}: {e}", file.display()))
}

/// The version of the installed Claude Code, which is the name of the file behind the link.
fn installed(home: &Path) -> Option<String> {
    let file = fs::canonicalize(home.join(".local/bin/claude")).ok()?;
    file.file_name()?
        .to_str()
        .filter(|v| v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)))
        .map(String::from)
}

impl Platform for Claude {
    fn key(&self) -> &'static str {
        "claude"
    }

    fn program(&self) -> &'static str {
        "Claude Code"
    }

    fn switching(&self) -> Option<&dyn Switching> {
        Some(self)
    }

    fn live(&self, home: &Path) -> Result<Option<Credential>, String> {
        read(&login_file(home), &config_file(home))
    }

    /// Account and organization: one person can have a seat in two organizations.
    fn about(&self, credential: &Credential) -> About {
        let time = |key: &str| credential.login.get(key).and_then(Value::as_i64).and_then(|ms| Timestamp::from_millisecond(ms).ok());
        let (account, organization) = (text(credential, "accountUuid"), text(credential, "organizationUuid"));
        let organization = if organization.is_empty() { "-" } else { organization };
        About {
            id: (plain(account) && plain(organization)).then(|| format!("{account}.{organization}")),
            email: credential.account["emailAddress"].as_str().unwrap_or_default().into(),
            plan: None,
            expires_at: time("expiresAt").unwrap_or(Timestamp::MIN),
            login_ends_at: time("refreshTokenExpiresAt"),
            // Claude Code empties the tokens of a login that the server refused.
            blank: text(credential, "accessToken").is_empty() || text(credential, "refreshToken").is_empty(),
        }
    }

    fn usage(&self, _home: &Path, api: &Api, credential: &Credential) -> Result<Usage, FetchError> {
        let reply = agent(Duration::from_secs(10))
            .get(format!("{}/api/oauth/usage", api.at(API)))
            .header("authorization", format!("Bearer {}", text(credential, "accessToken")))
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("user-agent", concat!("altctl/", env!("CARGO_PKG_VERSION")))
            .call();
        parse_usage(&checked(reply, "usage")?).map_err(FetchError::Failed)
    }

    fn resets(&self, home: &Path) -> Result<Option<Box<dyn Resets>>, String> {
        let version = installed(home).ok_or("no saved resets: Claude Code is not installed")?;
        Ok(Some(Box::new(resets::Saved { version })))
    }
}

impl Switching for Claude {
    fn follows(&self) -> bool {
        true
    }

    /// Both files, or none of them.
    fn write(&self, home: &Path, credential: &Credential) -> Result<(), String> {
        let (login_file, config_file) = (login_file(home), config_file(home));
        let before = files::read(&login_file).map_err(|e| e.to_string())?;
        let unknown = serde_json::json!({ "accountUuid": text(credential, "accountUuid") });
        let config = write_account(home, if credential.account.is_object() { &credential.account } else { &unknown })?;
        let login = json::set(before.as_deref().unwrap_or(b"{}"), LOGIN, &credential.login)?;
        files::write_atomic(&login_file, &login).map_err(|e| e.to_string())?;
        step("login-written");
        if let Err(e) = files::write_atomic(&config_file, &config) {
            let undone = match &before {
                Some(before) => files::write_atomic(&login_file, before),
                None => fs::remove_file(&login_file),
            };
            return Err(format!("{}: {e}{}", config_file.display(), if undone.is_err() { "; the login is already changed" } else { "" }));
        }
        step("config-written");
        Ok(())
    }

    fn hold_still(&self, home: &Path) -> Result<Box<dyn Any>, String> {
        Ok(Box::new(Locks::take(home)?))
    }

    fn sign_in(&self, dir: &Path, _how: &[&str]) -> Result<Command, String> {
        let mut command = Command::new("claude");
        command.args(["auth", "login", "--claudeai"]).env("CLAUDE_CONFIG_DIR", dir);
        for name in NOT_FOR_SIGN_IN {
            command.env_remove(name);
        }
        Ok(command)
    }

    fn signed_in(&self, dir: &Path) -> Result<Option<Credential>, String> {
        read(&dir.join(".credentials.json"), &dir.join(".claude.json"))
    }

    fn renew(&self, _home: &Path, api: &Api, credential: &Credential, now: Timestamp) -> Result<Credential, RenewError> {
        #[derive(Deserialize)]
        struct Reply {
            access_token: String,
            refresh_token: Option<String>,
            expires_in: i64,
            refresh_token_expires_in: Option<i64>,
        }
        let failed = |e: &str| RenewError::Failed(format!("renew: {e}"));
        let body = serde_json::json!({ "grant_type": "refresh_token", "refresh_token": text(credential, "refreshToken"), "client_id": CLIENT });
        let refused =
            |status, text: &str| (400..404).contains(&status) && serde_json::from_str::<Value>(text).is_ok_and(|v| v["error"] == "invalid_grant");
        let reply = crate::server::renew(&format!("{}/v1/oauth/token", api.at(TOKENS)), &body, refused)?;
        let reply: Reply = serde_json::from_str(&reply).map_err(|_| failed("the reply has another shape"))?;
        if reply.access_token.is_empty() || reply.refresh_token.as_deref() == Some("") {
            return Err(failed("the reply has an empty token"));
        }
        let ends = |seconds| Value::from(now.saturating_add(SignedDuration::from_secs(seconds)).unwrap_or(Timestamp::MAX).as_millisecond());
        let mut new = credential.clone();
        new.login.insert("accessToken".into(), reply.access_token.into());
        new.login.insert("expiresAt".into(), ends(reply.expires_in));
        if let Some(refresh) = reply.refresh_token {
            new.login.insert("refreshToken".into(), refresh.into());
        }
        if let Some(seconds) = reply.refresh_token_expires_in {
            new.login.insert("refreshTokenExpiresAt".into(), ends(seconds));
        }
        Ok(new)
    }

    /// A crash between the two files leaves an `oauthAccount` of another account.
    fn mend(&self, place: &Place, live: &Credential, known: Option<&Credential>) -> Result<(), String> {
        let Some(known) = known.filter(|k| live.account.is_null() && k.account.is_object() && lab::allowed(place).is_ok()) else { return Ok(()) };
        let _locks = Locks::take(&place.home)?;
        // Again under the locks: the account can have changed since.
        if self.live(&place.home)?.and_then(|l| self.about(&l).id) == self.about(live).id {
            files::write_atomic(&config_file(&place.home), &write_account(&place.home, &known.account)?).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn trial(&self, home: &Path) -> Option<Trial> {
        Some(Trial { version: installed(home)?, script: include_str!("../../tests/lab/claude_code.py") })
    }
}

pub fn parse_usage(body: &str) -> Result<Usage, String> {
    #[derive(Deserialize)]
    struct Raw {
        utilization: Option<f64>,
        resets_at: Option<String>,
    }
    let body: Value = serde_json::from_str(body).map_err(|_| "usage: not JSON".to_string())?;
    // A missing key is a changed API, not an unused window: the API sends null for that.
    let span = |key: &str, minutes: i64| -> Result<Option<Span>, String> {
        let raw = body.get(key).ok_or_else(|| format!("usage: no {key}"))?;
        let raw: Option<Raw> = serde_json::from_value(raw.clone()).map_err(|_| format!("usage: {key} has another shape"))?;
        let Some(raw) = raw else { return Ok(None) };
        let used = raw.utilization.ok_or_else(|| format!("usage: {key} has no utilization"))?;
        // The API moves this time by parts of a second between replies.
        let minute = TimestampRound::new().smallest(Unit::Minute);
        let resets_at = raw.resets_at.map(|t| t.parse::<Timestamp>().and_then(|t| t.round(minute))).transpose();
        Ok(Some(Span { minutes, used, resets_at: resets_at.map_err(|_| format!("usage: {key} has no valid reset time"))? }))
    };
    let five_hour = span("five_hour", 300)?.unwrap_or(Span { minutes: 300, used: 0.0, resets_at: None });
    // Without the week nobody knows what is left for the owner, so it is not taken for an unused one.
    Ok(Usage { plan: None, spans: [Some(five_hour), span("seven_day", 7 * 1440)?].into_iter().flatten().collect() })
}

struct Locks(Vec<PathBuf>);

impl Drop for Locks {
    fn drop(&mut self) {
        for dir in self.0.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
}

impl Locks {
    /// All of them or none: whoever waits while it holds one of them can stop Claude Code, or be stopped by it.
    fn take(home: &Path) -> Result<Locks, String> {
        let wanted = [".claude/.oauth_refresh.lock", ".claude.lock", ".claude.json.lock", ".claude/.storage-write.lock"].map(|l| home.join(l));
        let start = Instant::now();
        loop {
            let mut held = Locks(Vec::new());
            let busy = wanted.iter().find_map(|dir| match lock_dir(dir) {
                Ok(()) => {
                    held.0.push(dir.clone());
                    None
                }
                Err(e) => Some((dir, e)),
            });
            let Some((dir, e)) = busy else { return Ok(held) };
            drop(held);
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(format!("{}: {e}", dir.display()));
            }
            if start.elapsed() > PATIENCE {
                return Err(format!("Claude Code is busy with its login: {}", dir.display()));
            }
            thread::sleep(Duration::from_millis(40));
        }
    }
}

fn lock_dir(dir: &Path) -> io::Result<()> {
    let first = fs::create_dir(dir);
    let abandoned = || fs::symlink_metadata(dir).and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age > ABANDONED));
    if first.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::AlreadyExists) && abandoned() {
        // Fails if somebody put a file into it; then it stays, and the error names it.
        let _ = fs::remove_dir(dir);
        return fs::create_dir(dir);
    }
    first
}
