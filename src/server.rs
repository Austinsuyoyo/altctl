//! Requests to the servers of the platforms.

use jiff::SignedDuration;
use serde_json::Value;
use std::fmt;
use std::time::Duration;

/// Where the servers are.
#[derive(Clone, Default)]
pub struct Api {
    /// One server that stands for all of them.
    test: Option<String>,
}

impl Api {
    pub fn new() -> Api {
        // Tests answer from this computer. No other address: the requests carry tokens.
        let test = std::env::var("ALTCTL_TEST_API").ok().filter(|url| cfg!(debug_assertions) && url.starts_with("http://127.0.0.1:"));
        Api { test }
    }

    pub fn test(url: &str) -> Api {
        Api { test: Some(url.into()) }
    }

    pub fn at<'a>(&'a self, real: &'a str) -> &'a str {
        self.test.as_deref().unwrap_or(real)
    }
}

#[derive(Debug, PartialEq)]
pub enum FetchError {
    Refused(u16),
    RateLimited(Option<SignedDuration>),
    Failed(String),
}

#[derive(Debug, PartialEq)]
pub enum RenewError {
    /// The server knows this login no more: the account needs a new sign-in.
    Dead,
    /// The login may still work, or a reply with its successor got lost. Asking again tells which.
    Failed(String),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            FetchError::Refused(code) => write!(f, "the server refused the login (HTTP {code})"),
            FetchError::RateLimited(_) => f.write_str("asked too often, altctl waits"),
            FetchError::Failed(why) => f.write_str(why),
        }
    }
}

impl fmt::Display for RenewError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            RenewError::Dead => f.write_str("the login has ended, sign in again"),
            RenewError::Failed(why) => f.write_str(why),
        }
    }
}

/// No redirects: a token must reach no other host.
pub fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(timeout)).max_redirects(0).http_status_as_error(false).build().into()
}

/// The body of a good reply.
pub fn checked(reply: Result<ureq::http::Response<ureq::Body>, ureq::Error>, what: &str) -> Result<String, FetchError> {
    let mut reply = reply.map_err(|e| FetchError::Failed(format!("{what}: {e}")))?;
    match reply.status().as_u16() {
        200 => reply.body_mut().read_to_string().map_err(|e| FetchError::Failed(format!("{what}: {e}"))),
        429 => {
            let seconds = reply.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
            Err(FetchError::RateLimited(seconds.filter(|s| *s > 0).map(|s: i64| SignedDuration::from_secs(s.min(24 * 3600)))))
        }
        code @ (401 | 403) => Err(FetchError::Refused(code)),
        code => Err(FetchError::Failed(format!("{what}: HTTP {code}"))),
    }
}

/// Asks a token server for new tokens. `is_dead`: does this refusal mean that the login never works again?
pub fn renew(url: &str, body: &Value, is_dead: impl Fn(u16, &str) -> bool) -> Result<String, RenewError> {
    let failed = |e: String| RenewError::Failed(format!("renew: {e}"));
    // As long as the programs wait: after a shorter time the reply with the only new token could still come.
    let reply = agent(Duration::from_secs(30)).post(url).header("content-type", "application/json").send(body.to_string());
    let mut reply = reply.map_err(|e| failed(e.to_string()))?;
    let status = reply.status().as_u16();
    let text = reply.body_mut().read_to_string().map_err(|e| failed(e.to_string()))?;
    match status {
        200 => Ok(text),
        _ if is_dead(status, &text) => Err(RenewError::Dead),
        _ => Err(failed(format!("HTTP {status}"))),
    }
}
