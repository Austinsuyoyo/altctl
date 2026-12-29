use altctl::files::Paths;
use altctl::logins::{From, Login, Logins};
use altctl::platform::claude::{self, Claude};
use altctl::platform::{Credential, Platform, Span, Usage};
use altctl::readings::{Reading, Readings};
use altctl::server::{Api, FetchError};
use jiff::{SignedDuration, Timestamp};
use std::cell::Cell;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::thread;

const NOW: i64 = 1_800_000_000_000;

fn now() -> Timestamp {
    Timestamp::from_millisecond(NOW).unwrap()
}

fn home(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for sub in [".claude", ".local/share/altctl/claude"] {
        fs::create_dir_all(dir.join(sub)).unwrap();
    }
    dir
}

fn oauth(account: &str, token: &str, expires_in_min: i64) -> String {
    let refresh = if token.is_empty() { "" } else { "refresh-secret" };
    format!(
        r#"{{"claudeAiOauth":{{"accessToken":"{token}","refreshToken":"{refresh}","expiresAt":{},"refreshTokenExpiresAt":{},"accountUuid":"{account}","organizationUuid":"org"}},"mcpOAuth":{{}}}}"#,
        NOW + expires_in_min * 60_000,
        NOW + 86_400_000
    )
}

fn fill(home: &Path, live: &str, stored: &[(&str, String)]) {
    fs::write(home.join(".claude/.credentials.json"), live).unwrap();
    fs::write(home.join(".claude.json"), r#"{"oauthAccount":{"accountUuid":"a","emailAddress":"a@example.com"}}"#).unwrap();
    for (name, file) in stored {
        let login = file.strip_prefix(r#"{"claudeAiOauth":"#).unwrap().strip_suffix(r#","mcpOAuth":{}}"#).unwrap();
        let record = format!(r#"{{"login":{login},"account":{{"accountUuid":"{name}","emailAddress":"{name}@example.com"}}}}"#);
        fs::write(home.join(format!(".local/share/altctl/claude/{name}.org.json")), record).unwrap();
    }
}

#[test]
fn the_live_file_wins_over_the_stored_copy() {
    let home = home("live");
    let slots = [("a", oauth("a", "old-copy", -10)), ("b", oauth("b", "token-b", 60))];
    fill(&home, &oauth("a", "live-token", 60), &slots);
    let logins = logins(&home);
    assert_eq!(logins.active.as_deref(), Some("a.org"));
    let seen: Vec<_> =
        logins.all.iter().map(|l| (l.id.as_str(), l.email.as_str(), l.credential.login["accessToken"].as_str().unwrap(), l.usable)).collect();
    assert_eq!(seen, [("a.org", "a@example.com", "live-token", true), ("b.org", "b@example.com", "token-b", true)]);
    assert!(logins.problems.is_empty(), "{:?}", logins.problems);
}

#[test]
fn dead_logins_are_not_usable() {
    let home = home("dead");
    let ended = oauth("e", "x", 60).replace(&(NOW + 86_400_000).to_string(), &NOW.to_string());
    fill(&home, &oauth("a", "live-token", 60), &[("e", ended), ("r", oauth("r", "", 60)), ("s", oauth("s", "x", -60 * 24))]);
    let logins = logins(&home);
    let usable: Vec<_> = logins.all.iter().map(|l| (l.id.as_str(), l.usable)).collect();
    assert_eq!(usable, [("a.org", true), ("e.org", false), ("r.org", false), ("s.org", true)], "only the access token of s ended");
}

#[test]
fn broken_files_are_named_without_their_contents() {
    let home = home("broken");
    fill(&home, r#"{"claudeAiOauth":{"accessToken":"sk-secret-2","expiresAt":"sk-secret-3"}}"#, &[("b", oauth("b", "token-b", 60))]);
    fs::write(home.join(".local/share/altctl/claude/c.org.json"), r#"{"login":"sk-secret-1"}"#).unwrap();
    let logins = logins(&home);
    assert_eq!((logins.active.as_deref(), logins.all.len(), logins.problems.len()), (None, 1, 2));
    let shown = format!("{logins:?}");
    assert!(shown.contains("c.org") && !shown.contains("sk-secret") && !shown.contains("token-b") && !shown.contains("refresh-secret"), "{shown}");
}

fn logins(home: &Path) -> Logins {
    Paths::under(home).at(&Claude).logins(now())
}

/// Only the week, as it was read.
fn week(used: f64) -> Usage {
    Usage { plan: None, spans: vec![Span { minutes: 7 * 1440, used, resets_at: None }] }
}

fn every10(_: &Login, _: &Reading) -> SignedDuration {
    SignedDuration::from_mins(10)
}

fn login(id: &str, expires_in_min: i64) -> Login {
    let expires_at = now() + SignedDuration::from_mins(expires_in_min);
    Login {
        id: id.into(),
        email: id.into(),
        plan: None,
        credential: Credential::default(),
        expires_at,
        usable: true,
        login_ends_at: None,
        from: From::Store,
    }
}

#[test]
fn it_asks_no_more_often_than_it_should() {
    let logins = [login("a", 600)];
    let mut readings = Readings::default();
    let calls = Cell::new(0);
    let mut at = |minute: i64, reply: fn() -> Result<Usage, FetchError>| {
        calls.set(0);
        readings.refresh(&logins, now() + SignedDuration::from_mins(minute), every10, |_| {
            calls.set(calls.get() + 1);
            reply()
        });
        calls.get()
    };
    let ok = || Ok(week(7.0));
    let failed = || Err(FetchError::Failed("x".into()));
    assert_eq!((at(0, ok), at(9, ok), at(10, ok)), (1, 0, 1));
    // 5, 10, 20, then 30 minutes.
    assert_eq!((at(20, failed), at(24, failed), at(25, failed)), (1, 0, 1));
    assert_eq!((at(34, failed), at(35, failed), at(54, failed), at(55, failed)), (0, 1, 0, 1));
    assert_eq!((at(84, failed), at(85, failed), at(114, failed), at(115, ok)), (0, 1, 0, 1));
    // The server's own waiting time wins.
    assert_eq!(at(125, || Err(FetchError::RateLimited(Some(SignedDuration::from_mins(50))))), 1);
    assert_eq!((at(174, ok), at(175, ok)), (0, 1));
}

#[test]
fn a_failure_keeps_the_last_reading() {
    let logins = [login("a", 600)];
    let mut readings = Readings::default();
    readings.refresh(&logins, now(), every10, |_| Ok(week(7.0)));
    readings.refresh(&logins, now() + SignedDuration::from_mins(10), every10, |_| Err(FetchError::Refused(401)));
    let reading = &readings.0["a"];
    assert_eq!((reading.read_at, &reading.usage), (Some(now()), &week(7.0)));
}

#[test]
fn an_expired_or_dead_token_is_never_sent() {
    let mut dead = login("dead", 600);
    dead.usable = false;
    let asked = Readings::default().refresh(&[login("expired", 0), dead], now(), every10, |l| panic!("asked for {}", l.id));
    assert!(asked.is_empty());
}

const BODY: &str = r#"{"five_hour":{"utilization":12.0,"resets_at":"2026-12-26T04:09:59.901234+00:00"},"seven_day":{"utilization":2,"resets_at":"2027-01-01T07:00:00.35+00:00"},"seven_day_opus":null}"#;

#[test]
fn usage_is_read_strictly() {
    let usage = claude::parse_usage(BODY).unwrap();
    let span = |minutes, used, at: Option<&str>| Span { minutes, used, resets_at: at.map(|at| at.parse().unwrap()) };
    assert_eq!(usage.spans, [span(300, 12.0, Some("2026-12-26T04:10:00Z")), span(10_080, 2.0, Some("2027-01-01T07:00:00Z"))]);
    assert_eq!(claude::parse_usage(r#"{"five_hour":null,"seven_day":null}"#).unwrap().spans, [span(300, 0.0, None)], "a week that nobody knows");
    for bad in [
        "",
        "<html>",
        r#"{"five_hour":null}"#,
        r#"{"five_hour":null,"seven_day":{"used":3}}"#,
        r#"{"five_hour":null,"seven_day":{"utilization":3,"resets_at":"soon"}}"#,
        r#"{"five_hour":[],"seven_day":null}"#,
    ] {
        assert!(claude::parse_usage(bad).is_err(), "{bad}");
    }
}

/// Answers one request and returns what the client sent.
fn serve(reply: String) -> (String, thread::JoinHandle<String>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", server.local_addr().unwrap());
    let handle = thread::spawn(move || {
        let (mut stream, _) = server.accept().unwrap();
        let mut request = String::new();
        for line in BufReader::new(stream.try_clone().unwrap()).lines().map_while(Result::ok).take_while(|l| !l.is_empty()) {
            request += &(line + "\n");
        }
        stream.write_all(reply.as_bytes()).unwrap();
        request.to_lowercase()
    });
    (url, handle)
}

#[test]
fn the_request_and_its_answers() {
    let token = claude::parse_login(br#"{"claudeAiOauth":{"accessToken":"tok"}}"#).unwrap().unwrap();
    let ask = |head: &str, body: &str| {
        let (url, server) = serve(format!("HTTP/1.1 {head}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()));
        (Claude.usage(Path::new("/nowhere"), &Api::test(&url), &token), server.join().unwrap())
    };
    let (usage, request) = ask("200 OK", BODY);
    assert_eq!(usage.unwrap().spans[0].used, 12.0);
    assert!(request.starts_with("get /api/oauth/usage http/1.1\n"), "{request}");
    for header in ["authorization: bearer tok\n", "anthropic-beta: oauth-2025-04-20\n", "user-agent: altctl/"] {
        assert!(request.contains(header), "{header} not in {request}");
    }
    assert_eq!(ask("429 X\r\nretry-after: 120", "").0, Err(FetchError::RateLimited(Some(SignedDuration::from_secs(120)))));
    assert_eq!(ask("429 X\r\nretry-after: 0", "").0, Err(FetchError::RateLimited(None)));
    assert_eq!(ask("401 X", "").0, Err(FetchError::Refused(401)));
    assert!(matches!(ask("500 X", "").0, Err(FetchError::Failed(_))));
}

#[test]
fn a_redirect_does_not_get_the_token() {
    let token = claude::parse_login(br#"{"claudeAiOauth":{"accessToken":"tok"}}"#).unwrap().unwrap();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    other.set_nonblocking(true).unwrap();
    let target = other.local_addr().unwrap();
    let (url, server) = serve(format!("HTTP/1.1 302 X\r\nlocation: http://{target}/\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"));
    assert!(matches!(Claude.usage(Path::new("/nowhere"), &Api::test(&url), &token), Err(FetchError::Failed(_))));
    server.join().unwrap();
    assert!(other.accept().is_err(), "the client followed the redirect");
}
