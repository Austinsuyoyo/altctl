//! The saved limit resets of Claude.
//!
//! The server answers only a client that names itself as Claude Code, and the API is not a public one.
//! When it changes, only this part stops.

use super::{API, text};
use crate::grants::{Answer, Grant, Kind};
use crate::platform::{Credential, Resets};
use crate::server::{Api, FetchError, agent, checked};
use jiff::Timestamp;
use serde_json::Value;
use std::time::Duration;

const PROGRAM: &str = "cedar_ember";
/// The limit of the model Fable, in the words of the server.
const FABLE: &str = "seven_day_overage_included";

pub struct Saved {
    /// Of the installed Claude Code.
    pub version: String,
}

impl Saved {
    fn user_agent(&self) -> String {
        format!("claude-cli/{} (external, cli)", self.version)
    }
}

impl Resets for Saved {
    fn look(&self, api: &Api, credential: &Credential, now: Timestamp) -> Result<Vec<Grant>, FetchError> {
        let reply = agent(Duration::from_secs(10))
            .get(format!("{}/api/oauth/usage?{PROGRAM}=1&skip_spend=1", api.at(API)))
            .header("authorization", format!("Bearer {}", text(credential, "accessToken")))
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("user-agent", self.user_agent())
            .call();
        parse(&checked(reply, "grants")?, now).map_err(FetchError::Failed)
    }

    fn claim(&self, api: &Api, credential: &Credential, grant: &str, request: &str) -> Answer {
        let organization = text(credential, "organizationUuid");
        if organization.is_empty() {
            return Answer::Lost("the login names no organization".into());
        }
        let body = serde_json::json!({ "program": PROGRAM, "grant_id": grant, "request_id": request });
        let reply = agent(Duration::from_secs(25))
            .post(format!("{}/api/organizations/{organization}/reset_rate_limits", api.at(API)))
            .header("authorization", format!("Bearer {}", text(credential, "accessToken")))
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("user-agent", self.user_agent())
            .header("content-type", "application/json")
            .send(body.to_string());
        let text = match checked(reply, "claim") {
            Ok(text) => text,
            Err(e) => return Answer::Lost(format!("{e:?}")),
        };
        let result = serde_json::from_str::<Value>(&text).ok().and_then(|v| Some(v["result"].as_str()?.to_string()));
        match result.as_deref() {
            Some("reset" | "already_used") => Answer::Reset,
            Some(r @ ("not_limited" | "cooldown" | "ineligible" | "unavailable")) => Answer::No(r.into()),
            _ => Answer::Lost("claim: the reply has another shape".into()),
        }
    }
}

fn plain(id: &str) -> bool {
    (1..=40).contains(&id.len()) && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "_-".contains(c))
}

fn kind(grant: &Value) -> Option<Kind> {
    let clears = |what: &str| grant["clears"].as_array().is_some_and(|c| c.iter().any(|w| w == what));
    match (clears("seven_day"), clears(FABLE)) {
        (true, _) => (grant["gives_back_weekly"] != true).then_some(Kind::Full),
        (false, fable) => fable.then_some(Kind::Fable),
    }
}

pub fn parse(body: &str, now: Timestamp) -> Result<Vec<Grant>, String> {
    let body: Value = serde_json::from_str(body).map_err(|_| "grants: not JSON".to_string())?;
    let block = body.get(PROGRAM).filter(|b| b.is_object()).ok_or("grants: the reply does not name them")?;
    if block["eligible"] != true {
        // These two say that the question was wrong, not that there is nothing.
        return match block["ineligible_reason"].as_str() {
            Some(reason @ ("surface" | "cli_version")) => Err(format!("grants: refused, {reason}")),
            _ => Ok(Vec::new()),
        };
    }
    let time = |g: &Value, key: &str| g[key].as_str().and_then(|t| t.parse::<Timestamp>().ok());
    let mut grants: Vec<Grant> = block["grants"]
        .as_array()
        .ok_or("grants: no list")?
        .iter()
        .filter(|g| g["paused"] != true && time(g, "starts_at").is_none_or(|at| at <= now))
        .filter_map(|g| {
            Some(Grant {
                id: g["id"].as_str().filter(|id| plain(id))?.into(),
                kind: kind(g)?,
                left: g["resets_left"].as_i64().filter(|n| *n > 0)?,
                usable_now: g["usable_now"] == true,
                ends_at: time(g, "ends_at"),
                used: g["percent_used"][FABLE].as_f64(),
                gives_back: g["gives_back_weekly"] == true,
            })
        })
        .filter(|g| g.lasts(now))
        .collect();
    // The server takes them only in its own order.
    let next = block["next_grant_id"].as_str().unwrap_or_default();
    grants.sort_by_key(|g| (g.id != next, g.ends_at.unwrap_or(Timestamp::MAX)));
    Ok(grants)
}
