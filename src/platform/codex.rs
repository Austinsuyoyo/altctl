//! Codex: its login file and its server. docs/codex-login.md says how Codex itself uses them.

use super::{About, Credential, Platform, Span, Switching, Trial, Usage, plain};
use crate::files::{self, step};
use crate::json;
use crate::program;
use crate::server::{Api, FetchError, RenewError, agent, checked};
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use jiff::{SignedDuration, Timestamp, TimestampRound, Unit};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::any::Any;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

const TOKENS: &str = "https://auth.openai.com";
const API: &str = "https://chatgpt.com/backend-api";
/// The client that Codex signs in as, for logins that do not say it.
const CLIENT: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
/// The part of a token that says whose it is.
const ABOUT: &str = "https://api.openai.com/auth";
/// Codex renews its token in the last 5 minutes. When its login is replaced meanwhile, the new token has no place to go.
const MAY_RENEW: SignedDuration = SignedDuration::from_mins(10);

pub struct Codex;

fn folder(home: &Path) -> PathBuf {
    home.join(".codex")
}

/// What a token says. Not verified: it only tells the accounts on this computer apart.
fn claims(token: &str) -> Value {
    let part = token.split('.').nth(1).unwrap_or_default().trim_end_matches('=');
    BASE64_URL_SAFE_NO_PAD.decode(part).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn token<'a>(credential: &'a Credential, key: &str) -> &'a str {
    credential.login.get("tokens").and_then(|t| t.get(key)).and_then(Value::as_str).unwrap_or_default()
}

/// The account or the team that pays. A person can be in more than one.
fn workspace(credential: &Credential) -> String {
    let known = token(credential, "account_id");
    if known.is_empty() {
        claims(token(credential, "id_token"))[ABOUT]["chatgpt_account_id"].as_str().unwrap_or_default().into()
    } else {
        known.into()
    }
}

/// The whole file is the login: Codex keeps nothing in it that belongs to another account.
pub fn parse_login(bytes: &[u8]) -> Result<Option<Credential>, String> {
    let login: Map<String, Value> = serde_json::from_slice(bytes).map_err(|e| json::error(&e))?;
    let has = |key: &str| login.get(key).is_some_and(|v| !v.is_null());
    if login.get("auth_mode").is_some_and(|m| !m.is_null() && m != "chatgpt") || (!has("tokens") && has("OPENAI_API_KEY")) {
        return Err("it is not a ChatGPT login, so altctl leaves it alone".into());
    }
    Ok(has("tokens").then_some(Credential { login, account: Value::Null }))
}

fn read(dir: &Path) -> Result<Option<Credential>, String> {
    files::read(&dir.join("auth.json")).map_err(|e| e.to_string())?.map_or(Ok(None), |b| parse_login(&b))
}

/// Codex can keep its login in the keyring of the desktop. There altctl cannot replace it.
fn keeps_it_in_the_file(home: &Path) -> Result<(), String> {
    let file = folder(home).join("config.toml");
    let text = files::read(&file).map_err(|e| format!("{}: {e}", file.display()))?.unwrap_or_default();
    let config: toml::Table = String::from_utf8_lossy(&text).parse().map_err(|_| format!("{} is not valid", file.display()))?;
    match config.get("cli_auth_credentials_store").and_then(toml::Value::as_str) {
        None | Some("file") => Ok(()),
        Some(_) => Err("Codex does not keep its login in a file: remove cli_auth_credentials_store from its config.toml".into()),
    }
}

/// The version of the installed Codex: its installer puts a link to releases/<version>/bin/codex.
fn installed(home: &Path) -> Option<String> {
    let program = fs::canonicalize(home.join(".local/bin/codex")).ok()?;
    let version = program.parent()?.parent()?.file_name()?.to_str()?;
    version.starts_with(|c: char| c.is_ascii_digit()).then(|| version.into())
}

/// When every open Codex started that read its login from this home.
fn open(home: &Path) -> Vec<Timestamp> {
    program::open("codex", |variable| variable("CODEX_HOME").or_else(|| Some(folder(&variable("HOME")?))) == Some(folder(home)))
}

impl Platform for Codex {
    fn key(&self) -> &'static str {
        "codex"
    }

    fn program(&self) -> &'static str {
        "Codex"
    }

    fn switching(&self) -> Option<&dyn Switching> {
        Some(self)
    }

    fn live(&self, home: &Path) -> Result<Option<Credential>, String> {
        // Codex writes the file in place, so a half of it can be there for a moment.
        for _ in 0..3 {
            if let Ok(login) = read(&folder(home)) {
                return Ok(login);
            }
            thread::sleep(Duration::from_millis(50));
        }
        read(&folder(home))
    }

    /// Person and workspace.
    fn about(&self, credential: &Credential) -> About {
        let who = claims(token(credential, "id_token"));
        let (person, workspace) = (who[ABOUT]["chatgpt_user_id"].as_str().unwrap_or_default(), workspace(credential));
        About {
            id: (plain(person) && plain(&workspace)).then(|| format!("{person}.{workspace}")),
            email: who["email"].as_str().unwrap_or_default().into(),
            plan: who[ABOUT]["chatgpt_plan_type"].as_str().map(String::from),
            expires_at: claims(token(credential, "access_token"))["exp"]
                .as_i64()
                .and_then(|s| Timestamp::from_second(s).ok())
                .unwrap_or(Timestamp::MIN),
            login_ends_at: None,
            blank: token(credential, "access_token").is_empty() || token(credential, "refresh_token").is_empty(),
        }
    }

    fn usage(&self, _home: &Path, api: &Api, credential: &Credential) -> Result<Usage, FetchError> {
        let reply = agent(Duration::from_secs(10))
            .get(format!("{}/wham/usage", api.at(API)))
            .header("authorization", format!("Bearer {}", token(credential, "access_token")))
            .header("chatgpt-account-id", workspace(credential))
            .header("user-agent", concat!("altctl/", env!("CARGO_PKG_VERSION")))
            .call();
        parse_usage(&checked(reply, "usage")?).map_err(FetchError::Failed)
    }
}

impl Switching for Codex {
    /// It reads the login when it starts. When it finds another account later, it asks the user to sign in.
    fn follows(&self) -> bool {
        false
    }

    fn write(&self, home: &Path, credential: &Credential) -> Result<(), String> {
        let file = folder(home).join("auth.json");
        let bytes = serde_json::to_vec_pretty(&credential.login).map_err(|e| json::error(&e))?;
        files::private_dir(&folder(home)).and_then(|()| files::write_atomic(&file, &bytes)).map_err(|e| format!("{}: {e}", file.display()))?;
        step("login-written");
        Ok(())
    }

    /// Codex has no lock for other programs. So this only finds out whether it may be about to write.
    fn hold_still(&self, home: &Path) -> Result<Box<dyn Any>, String> {
        keeps_it_in_the_file(home)?;
        let soon = Timestamp::now() + MAY_RENEW;
        if self.live(home)?.is_some_and(|l| self.about(&l).expires_at < soon) && !open(home).is_empty() {
            return Err("an open Codex may renew its login right now: close it, or use it once and try again".into());
        }
        Ok(Box::new(()))
    }

    fn sign_in_options(&self) -> &'static [&'static str] {
        &["--device-auth"]
    }

    /// In a folder of its own, because `codex login` first signs out whoever is signed in there.
    fn sign_in(&self, dir: &Path, how: &[&str]) -> Result<Command, String> {
        let mut command = Command::new("codex");
        command.args(["login", "-c", "cli_auth_credentials_store=\"file\""]).args(how).env("CODEX_HOME", dir);
        Ok(command)
    }

    fn signed_in(&self, dir: &Path) -> Result<Option<Credential>, String> {
        read(dir)
    }

    fn renew(&self, _home: &Path, api: &Api, credential: &Credential, now: Timestamp) -> Result<Credential, RenewError> {
        #[derive(Deserialize)]
        struct Reply {
            id_token: Option<String>,
            access_token: String,
            refresh_token: Option<String>,
        }
        let failed = |e: &str| RenewError::Failed(format!("renew: {e}"));
        let from = credential.login.get("tokens").map_or(&Value::Null, |t| &t["oauth_provenance"]);
        // The token goes only to the server that it came from, and only if that is the one of OpenAI.
        if from["issuer"].as_str().is_some_and(|i| i.trim_end_matches('/') != api.at(TOKENS)) {
            return Err(failed("the login is from another server"));
        }
        let client = from["client_id"].as_str().unwrap_or(CLIENT);
        let body = serde_json::json!({ "client_id": client, "grant_type": "refresh_token", "refresh_token": token(credential, "refresh_token") });
        let reply = crate::server::renew(&format!("{}/oauth/token", api.at(TOKENS)), &body, is_dead)?;
        let reply: Reply = serde_json::from_str(&reply).map_err(|_| failed("the reply has another shape"))?;
        if reply.access_token.is_empty() || reply.refresh_token.as_deref() == Some("") {
            return Err(failed("the reply has an empty token"));
        }
        let mut new = credential.clone();
        if let Some(Value::Object(tokens)) = new.login.get_mut("tokens") {
            tokens.insert("access_token".into(), reply.access_token.into());
            tokens.extend(reply.id_token.map(|t| ("id_token".into(), t.into())));
            tokens.extend(reply.refresh_token.map(|t| ("refresh_token".into(), t.into())));
        }
        new.login.insert("last_refresh".into(), now.to_string().into());
        Ok(new)
    }

    /// Its tokens last ten days, so on the last of them.
    fn fresh(&self) -> SignedDuration {
        SignedDuration::from_hours(24)
    }

    fn left_behind(&self, home: &Path, switched: Timestamp) -> bool {
        open(home).iter().any(|started| *started < switched)
    }

    fn trial(&self, home: &Path) -> Option<Trial> {
        Some(Trial { version: installed(home)?, script: include_str!("../../tests/lab/codex.py") })
    }
}

fn is_dead(status: u16, body: &str) -> bool {
    let body: Value = serde_json::from_str(body).unwrap_or_default();
    let why = [&body["error"], &body["error"]["code"], &body["code"]].into_iter().find_map(Value::as_str).unwrap_or_default().to_ascii_lowercase();
    ["refresh_token_expired", "refresh_token_reused", "refresh_token_invalidated"].contains(&&*why) || (status == 400 && why == "invalid_grant")
}

/// Every plan has its own limits: one of 5 hours and one of a week, or a single one of 30 days.
pub fn parse_usage(body: &str) -> Result<Usage, String> {
    let body: Value = serde_json::from_str(body).map_err(|_| "usage: not JSON".to_string())?;
    // A missing key is a changed API, not a plan without limits.
    let limits = body.get("rate_limit").ok_or("usage: no rate_limit")?;
    let span = |key: &str| -> Result<Option<Span>, String> {
        let Some(raw) = limits.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
        let bad = || format!("usage: {key} has another shape");
        let used = raw["used_percent"].as_f64().ok_or_else(bad)?;
        let minutes = raw["limit_window_seconds"].as_i64().map(|s| s / 60).filter(|m| *m > 0).ok_or_else(bad)?;
        let resets_at =
            raw["reset_at"].as_i64().and_then(|s| Timestamp::from_second(s).ok()?.round(TimestampRound::new().smallest(Unit::Minute)).ok());
        Ok(Some(Span { minutes, used, resets_at }))
    };
    let mut spans: Vec<Span> = [span("primary_window")?, span("secondary_window")?].into_iter().flatten().collect();
    spans.sort_by_key(|s| s.minutes);
    Ok(Usage { plan: body["plan_type"].as_str().map(String::from), spans })
}
