//! `altctl status --json`, for a panel that asks every few seconds: it says what is stored, asks nobody, and never
//! shows a part of a login.

mod common;

use altctl::files::Paths;
use altctl::status;
use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use common::Home;
use jiff::{SignedDuration, Timestamp};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::thread;
use std::time::{Duration, Instant};

fn read(home: &Home) -> Value {
    serde_json::from_str(&home.ok(&["status", "--json"])).unwrap()
}

fn platform<'a>(status: &'a Value, key: &str) -> &'a Value {
    status["platforms"].as_array().unwrap().iter().find(|p| p["key"] == key).unwrap()
}

fn account<'a>(platform: &'a Value, name: &str) -> &'a Value {
    platform["accounts"].as_array().unwrap().iter().find(|a| a["name"] == name).unwrap()
}

fn after(hours: i64) -> String {
    (Timestamp::now() + SignedDuration::from_hours(hours)).to_string()
}

fn jwt(claims: Value) -> String {
    format!("e30.{}.sk-hidden-signature", BASE64_URL_SAFE_NO_PAD.encode(claims.to_string()))
}

/// The files with the logins of every agent: two accounts each, the first one active. Every token starts with "sk-hidden".
fn logins(dir: &Path) -> Vec<(PathBuf, String)> {
    let claude = |n: &str| json!({ "accessToken": "sk-hidden-a", "refreshToken": "sk-hidden-r", "expiresAt": 4e12, "accountUuid": n, "organizationUuid": "o" });
    let who = |n: &str| json!({ "accountUuid": n, "emailAddress": format!("{n}@example.com"), "organizationUuid": "o" });
    let codex = |n: &str| {
        let claims = json!({ "email": format!("{n}@example.com"), "exp": 4e9, "https://api.openai.com/auth": { "chatgpt_user_id": n, "chatgpt_account_id": "w" } });
        json!({ "auth_mode": "chatgpt", "OPENAI_API_KEY": "sk-hidden-k", "tokens": { "id_token": jwt(claims.clone()), "access_token": jwt(claims), "refresh_token": "sk-hidden-r", "account_id": "w" } })
    };
    let copilot = |n: &str| json!({ format!("https://github.com:{n}"): { "token": "sk-hidden-g" } });
    let user = |n: &str| json!({ "host": "https://github.com", "login": n });
    let agy = |n: &str| json!({ "token": { "access_token": "sk-hidden-a", "refresh_token": "sk-hidden-r", "expiry": "2099-01-01T00:00:00Z" }, "id_token_email": format!("{n}@example.com") });
    let files = [
        (".claude/.credentials.json", json!({ "claudeAiOauth": claude("ann"), "mcpOAuth": { "x": "sk-hidden-m" } })),
        (".claude.json", json!({ "oauthAccount": who("ann"), "primaryApiKey": "sk-hidden-p" })),
        (".local/share/altctl/claude/bob.o.json", json!({ "login": claude("bob"), "account": who("bob") })),
        (".codex/auth.json", codex("ann")),
        (".local/share/altctl/codex/bob.w.json", json!({ "login": codex("bob") })),
        (".copilot/config.json", json!({ "authTokens": copilot("ann"), "loggedInUsers": [user("ann")], "lastLoggedInUser": user("ann") })),
        (".local/share/altctl/copilot/bob.json", json!({ "login": copilot("bob"), "account": user("bob") })),
        (".gemini/antigravity-cli/antigravity-oauth-token-unified", agy("ann")),
        (".local/share/altctl/agy/bob_40example_2ecom.json", json!({ "login": agy("bob") })),
    ];
    files.into_iter().map(|(file, text)| (dir.join(file), text.to_string())).collect()
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

/// A home with every agent, without a server.
fn everything(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("status-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    logins(&dir).iter().for_each(|(path, text)| write(path, text.as_bytes()));
    write(&dir.join(".config/altctl/config.toml"), include_bytes!("../config.example.toml"));
    dir
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 250, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn no_part_of_a_login_is_in_it(which in 0usize..9, cut in prop::option::of(0usize..600), at in 0usize..600, byte: u8, insert: bool) {
        let dir = std::env::temp_dir().join(format!("altctl-leak-{}", std::process::id()));
        let all = logins(&dir);
        write(&dir.join(".config/altctl/config.toml"), include_bytes!("../config.example.toml"));
        for (i, (path, text)) in all.iter().enumerate() {
            let mut bytes = text.clone().into_bytes();
            if i == which {
                if insert { bytes.insert(at.min(text.len()), byte) } else if let Some(b) = bytes.get_mut(at) { *b = byte }
                bytes.truncate(cut.unwrap_or(usize::MAX));
            }
            write(path, &bytes);
        }
        let said = status::all(&Paths::under(&dir)).map_or_else(|e| e, |json| json.to_string());
        fs::remove_dir_all(&dir).unwrap();
        prop_assert!(!said.contains("sk-hidden") && !said.contains("e30."), "{}", said);
        // The other agents are still there.
        prop_assert!(said.matches("\"key\":").count() >= 3, "{}", said);
    }
}

#[test]
fn it_has_every_agent_with_what_a_panel_needs() {
    let dir = everything("all");
    let span = |minutes: i64, used: f64, hours: i64| json!({ "minutes": minutes, "used": used, "resets_at": after(hours) });
    let reading = |spans: Value| json!({ "read_at": after(0), "spans": spans, "retry_at": null });
    let week = reading(json!([span(300, 31.0, 2), span(10080, 12.0, 30)]));
    write(&dir.join(".local/state/altctl/claude/readings.json"), json!({ "ann.o": week, "bob.o": week }).to_string().as_bytes());
    write(&dir.join(".local/state/altctl/copilot/readings.json"), json!({ "ann": reading(json!([span(43200, 50.0, 500)])) }).to_string().as_bytes());
    let all = status::all(&Paths::under(&dir)).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!((&all["schema"], &all["altctl"], &all["timezone"]), (&json!(1), &json!(env!("CARGO_PKG_VERSION")), &json!("Asia/Taipei")));
    assert_eq!(all["work"], json!({ "days": ["mon", "tue", "wed", "thu", "fri"], "start": "09:00", "end": "18:00" }));
    assert_eq!(all["run"], json!({ "alive": false, "last_round": null }));
    let keys: Vec<&str> = all["platforms"].as_array().unwrap().iter().map(|p| p["key"].as_str().unwrap()).collect();
    assert_eq!(keys, ["claude", "codex", "copilot", "agy"]);
    assert_eq!(["claude", "codex", "copilot", "agy"].map(|k| platform(&all, k)["follows"] == true), [true, false, true, false]);
    let claude = platform(&all, "claude");
    assert_eq!((&claude["active"], &claude["held"], &claude["left_behind"]), (&json!("ann.o"), &Value::Null, &json!(false)));
    let ann = account(claude, "ann");
    assert_eq!(
        (&ann["email"], &ann["active"], &ann["role"], &ann["usable"]),
        (&json!("ann@example.com"), &json!(true), &json!("usual"), &json!(true))
    );
    // Nobody wrote an entry for ann: the defaults, with the words of the file and the moment that they mean in this week.
    let step = &ann["configured"]["steps"][0];
    assert_eq!((&ann["configured"]["own"], &step["from"], &step["weekly"]), (&json!(false), &json!("-1d"), &json!(100.0)));
    let (at, end): (Timestamp, Timestamp) =
        (step["at"].as_str().unwrap().parse().unwrap(), ann["limits"][1]["resets_at"].as_str().unwrap().parse().unwrap());
    assert!((24 * 60..48 * 60).contains(&end.duration_since(at).as_mins()), "{at} {end}");
    assert_eq!(ann["temporary_until"], ann["limits"][1]["resets_at"]);
    // A limit of a month, and an account that nobody read yet.
    let copilot = platform(&all, "copilot");
    assert_eq!((&account(copilot, "ann")["limits"][0]["minutes"], &account(copilot, "ann")["limits"][0]["cap"]), (&json!(43200), &json!(20.0)));
    assert_eq!(account(copilot, "ann")["block"], json!({ "why": "cap", "minutes": 43200 }));
    let bob = account(copilot, "bob");
    assert_eq!(
        (&bob["block"], &bob["limits"], &bob["read_at"], &bob["configured"]["steps"][0]["at"]),
        (&json!({ "why": "no-reading" }), &json!([]), &Value::Null, &Value::Null)
    );
}

/// The decision and what comes next are the ones of the rules, in every situation that a panel has words for.
#[test]
fn it_says_what_the_rules_say() {
    let home = Home::new(&["own", "ann", "bob"]);
    let id = |v: &Value| v["account"].as_str().map(|id| id.split('.').next().unwrap().to_string());
    let says = |home: &Home| {
        let status = read(home);
        let claude = platform(&status, "claude").clone();
        (
            id(&claude["decision"]),
            claude["decision"]["why"].as_str().unwrap().to_string(),
            id(&claude["next"]),
            claude["next"]["why"].as_str().unwrap().to_string(),
        )
    };
    let some = |s: &str| Some(s.to_string());
    let usage = |rows: &[(&str, f64)]| {
        home.server.with(|w| w.usage = rows.iter().map(|(n, week)| (n.to_string(), (0.0, *week))).collect());
        let _ = fs::remove_file(home.dir.join(".local/state/altctl/claude/readings.json"));
        home.ok(&["run", "--once"]);
    };
    usage(&[]);
    assert_eq!(says(&home), (None, "best".into(), some("bob"), "active-blocked".into()));
    // The fallback is one of them as long as it is under its own caps.
    usage(&[("bob", 20.0)]);
    assert_eq!(says(&home), (None, "best".into(), some("own"), "active-blocked".into()));
    usage(&[("ann", 20.0), ("bob", 20.0)]);
    assert_eq!(says(&home), (None, "best".into(), None, "wait-on-fallback".into()));
    usage(&[("ann", 20.0), ("bob", 20.0), ("own", 100.0)]);
    assert_eq!(says(&home), (None, "wait-on-fallback".into(), None, "wait-on-fallback".into()));
    usage(&[]);
    home.ok(&["switch", "bob"]);
    let status = read(&home);
    assert_eq!(platform(&status, "claude")["held"], "bob.team");
    assert_eq!(says(&home), (None, "held".into(), some("ann"), "active-blocked".into()));
}

#[test]
fn an_ended_login_of_the_active_account_shows() {
    let home = Home::new(&["own", "ann"]);
    home.ok(&["run", "--once"]);
    let mut ended = common::login("own", 1, 300);
    ended["refreshTokenExpiresAt"] = (Timestamp::now() - SignedDuration::from_mins(1)).as_millisecond().into();
    home.ok(&["switch", "own"]);
    home.write_live(&ended);
    let status = read(&home);
    let own = account(platform(&status, "claude"), "own");
    assert_eq!((&own["active"], &own["usable"], &own["block"]), (&json!(true), &json!(false), &json!({ "why": "login-needed" })));
    assert_eq!(platform(&status, "claude")["decision"]["account"], "ann.team");
}

#[test]
fn it_asks_nobody_waits_for_nobody_and_changes_nothing() {
    let dir = everything("quiet");
    let program = dir.join(".local/bin/agy");
    write(&program, b"#!/bin/sh\necho started >> \"$HOME/started\"\n");
    fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    // A round of `altctl run` that waits for a slow server holds these.
    let locks: Vec<fs::File> = ["claude", "codex", "copilot", "agy"]
        .map(|key| dir.join(format!(".local/state/altctl/{key}/lock")))
        .iter()
        .map(|path| {
            write(path, b"");
            let file = fs::File::open(path).unwrap();
            file.lock().unwrap();
            file
        })
        .collect();
    let list = || {
        let out = std::process::Command::new("find").arg(&dir).args(["-printf", "%p %s %T@\n"]).output().unwrap();
        let mut lines: Vec<String> = String::from_utf8(out.stdout).unwrap().lines().map(String::from).collect();
        lines.sort();
        lines
    };
    let before = list();
    let start = Instant::now();
    let mut c = std::process::Command::new(env!("CARGO_BIN_EXE_altctl"));
    // Nothing listens there: a question would fail, and with it the answer.
    c.args(["status", "--json"]).env_clear().env("HOME", &dir).env("PATH", "/usr/bin:/bin").env("ALTCTL_TEST_API", "http://127.0.0.1:1");
    let out = c.output().unwrap();
    assert!(out.status.success() && start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert_eq!(list(), before);
    drop(locks);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn it_knows_whether_the_daemon_lives() {
    let home = Home::new(&["own", "ann"]);
    assert_eq!(read(&home)["run"], json!({ "alive": false, "last_round": null }));
    let mut run = home.command(&["run"]).stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
    let start = Instant::now();
    let living = loop {
        let now = read(&home)["run"].clone();
        if now["last_round"].is_string() || start.elapsed() > Duration::from_secs(20) {
            break now;
        }
        thread::sleep(Duration::from_millis(50));
    };
    run.kill().unwrap();
    run.wait().unwrap();
    assert!(living["alive"] == true && living["last_round"].is_string(), "{living}");
    assert_eq!(read(&home)["run"], json!({ "alive": false, "last_round": living["last_round"] }));
}
