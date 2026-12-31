//! Codex, from the outside: the program altctl, a made-up home, a server that accepts every refresh token once,
//! and a stand-in for Codex. tests/lab/codex.py does the same with the real one.

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const HOUR: i64 = 3600;
const DAY: i64 = 24 * HOUR;

fn now() -> i64 {
    Timestamp::now().as_second()
}

fn jwt(claims: Value) -> String {
    format!("e30.{}.c2ln", BASE64_URL_SAFE_NO_PAD.encode(claims.to_string()))
}

#[derive(Default)]
struct World {
    /// The generation of the only refresh token of an account that still works.
    generation: BTreeMap<String, u32>,
    usage: BTreeMap<String, Value>,
    /// The server is down.
    busy: bool,
    renewals: Vec<String>,
    asked: Vec<String>,
}

/// As Codex 0.164.0 writes it, with a key that altctl does not know.
fn login(name: &str, generation: u32, lasts: i64) -> Value {
    let about = json!({ "chatgpt_user_id": format!("user-{name}"), "chatgpt_account_id": format!("ws-{name}"), "chatgpt_plan_type": "free" });
    json!({
        "auth_mode": "chatgpt", "OPENAI_API_KEY": null,
        "tokens": {
            "id_token": jwt(json!({ "email": format!("{name}@example.com"), "https://api.openai.com/auth": about })),
            "access_token": jwt(json!({ "exp": now() + lasts, "who": name, "generation": generation })),
            "refresh_token": format!("rt-{name}-{generation}"), "account_id": format!("ws-{name}"), "login_owner_id": format!("owner-{name}"),
        },
        "last_refresh": "2026-12-22T07:36:49.123456789Z", "somethingNew": { "keep": [1, 2.5] },
    })
}

fn free(used: i64) -> Value {
    json!({ "plan_type": "free", "rate_limit": { "primary_window": { "used_percent": used, "limit_window_seconds": 30 * DAY, "reset_at": now() + 23 * DAY + 60 }, "secondary_window": null } })
}

fn paid(five: i64, week: i64) -> Value {
    let window = |used: i64, seconds: i64, left: i64| json!({ "used_percent": used, "limit_window_seconds": seconds, "reset_at": now() + left + 60 });
    json!({ "plan_type": "plus", "rate_limit": { "primary_window": window(five, 5 * HOUR, 2 * HOUR), "secondary_window": window(week, 7 * DAY, 3 * DAY) } })
}

fn answer(mut stream: TcpStream, world: &Mutex<World>) {
    let (mut bytes, mut chunk) = (Vec::new(), [0; 4096]);
    let (head, body) = loop {
        let n = stream.read(&mut chunk).unwrap_or(0);
        bytes.extend(&chunk[..n]);
        let text = String::from_utf8_lossy(&bytes).to_string();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
            if body.len() >= length {
                break (head.to_string(), body.to_string());
            }
        }
        if n == 0 {
            return;
        }
    };
    let mut w = world.lock().unwrap();
    let header =
        |name: &str| head.lines().find_map(|l| l.split_once(": ").filter(|h| h.0.eq_ignore_ascii_case(name))).map_or("", |h| h.1).to_string();
    let (code, reply) = if w.busy {
        (503, json!({}))
    } else if head.starts_with("POST /oauth/token ") {
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!((&body["grant_type"], &body["client_id"]), (&json!("refresh_token"), &json!("app_EMoamEEZ73f0CkXaXp7hrann")));
        let token = body["refresh_token"].as_str().unwrap().to_string();
        let (name, generation) = token.strip_prefix("rt-").unwrap().rsplit_once('-').unwrap();
        w.renewals.push(name.into());
        let known = w.generation.entry(name.into()).or_default();
        if generation.parse() == Ok(*known) {
            *known += 1;
            let new = login(name, *known, 10 * DAY)["tokens"].clone();
            (200, json!({ "id_token": new["id_token"], "access_token": new["access_token"], "refresh_token": new["refresh_token"] }))
        } else {
            (401, json!({ "error": { "code": "refresh_token_reused", "message": "x" } }))
        }
    } else if head.starts_with("GET /wham/usage ") {
        let token = header("authorization").strip_prefix("Bearer ").unwrap().to_string();
        let claims: Value = serde_json::from_slice(&BASE64_URL_SAFE_NO_PAD.decode(token.split('.').nth(1).unwrap()).unwrap()).unwrap();
        let name = claims["who"].as_str().unwrap().to_string();
        assert_eq!(header("chatgpt-account-id"), format!("ws-{name}"));
        assert!(header("user-agent").starts_with("altctl/"));
        w.asked.push(name.clone());
        // A token of a login that was signed out.
        if w.generation.get(&name) == Some(&0) { (401, json!({})) } else { (200, w.usage.get(&name).cloned().unwrap_or_else(|| free(0))) }
    } else {
        (404, json!({}))
    };
    let reply = reply.to_string();
    let _ = stream.write_all(format!("HTTP/1.1 {code} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len()).as_bytes());
}

struct Home {
    dir: PathBuf,
    url: String,
    world: Arc<Mutex<World>>,
}

static COUNT: AtomicU32 = AtomicU32::new(0);

impl Home {
    /// The first one is active, the others are in the store. There is no Claude Code.
    fn new(names: &[&str]) -> Home {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("codex-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        for sub in [".codex", ".config/altctl", ".local/share/altctl/codex", "bin"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        fs::write(dir.join(".config/altctl/config.toml"), include_str!("../config.example.toml")).unwrap();
        let world = Arc::new(Mutex::new(World { generation: names.iter().map(|n| (n.to_string(), 1)).collect(), ..World::default() }));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn({
            let world = world.clone();
            move || {
                listener.incoming().flatten().for_each(|s| {
                    let world = world.clone();
                    drop(thread::spawn(move || answer(s, &world)))
                })
            }
        });
        let home = Home { dir, url, world };
        home.write_live(&login(names[0], 1, 5 * DAY));
        names[1..].iter().for_each(|n| home.write_stored(n, &login(n, 1, 5 * DAY)));
        home
    }

    fn with<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.world.lock().unwrap())
    }

    fn live(&self) -> PathBuf {
        self.dir.join(".codex/auth.json")
    }

    fn stored(&self, name: &str) -> PathBuf {
        self.dir.join(format!(".local/share/altctl/codex/user-{name}.ws-{name}.json"))
    }

    fn state(&self, file: &str) -> PathBuf {
        self.dir.join(".local/state/altctl/codex").join(file)
    }

    fn write_live(&self, login: &Value) {
        fs::write(self.live(), serde_json::to_string_pretty(login).unwrap()).unwrap();
        fs::set_permissions(self.live(), fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn write_stored(&self, name: &str, login: &Value) {
        fs::write(self.stored(name), json!({ "login": login }).to_string()).unwrap();
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_altctl"));
        c.args(args).env_clear().env("HOME", &self.dir).env("ALTCTL_TEST_API", &self.url);
        c.env("PATH", format!("{}:/usr/bin:/bin", self.dir.join("bin").display()));
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    fn fails(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(!out.status.success(), "{args:?} worked: {}", String::from_utf8_lossy(&out.stdout));
        String::from_utf8(out.stderr).unwrap()
    }

    fn json(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn active(&self) -> String {
        Home::json(&self.live())["tokens"]["account_id"].as_str().unwrap()[3..].into()
    }

    /// Every account can still renew its login.
    fn check(&self) {
        for (name, generation) in self.with(|w| w.generation.clone()) {
            let login = if self.active() == name { Home::json(&self.live()) } else { Home::json(&self.stored(&name))["login"].clone() };
            assert_eq!(login["tokens"]["refresh_token"], format!("rt-{name}-{generation}"), "the login of {name} is lost");
            assert_eq!(login["somethingNew"].to_string(), r#"{"keep":[1,2.5]}"#);
        }
        assert_eq!(fs::metadata(self.live()).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!self.dir.join(".claude").exists() && !self.dir.join(".claude.json").exists(), "a file of another platform");
    }

    /// A program named codex that signs in with this login when it is told to.
    fn fake_codex(&self, login: Option<&Value>) {
        let write = login.map_or(String::new(), |l| format!("printf '%s' '{l}' > \"$CODEX_HOME/auth.json\"\n"));
        let script = format!(
            "#!/bin/sh\necho \"$*\" > \"$HOME/args\"\nstat -c %a \"$CODEX_HOME\" > \"$HOME/mode\"\necho \"$BROWSER\" > \"$HOME/browser\"\n{write}exit {}\n",
            i32::from(login.is_none())
        );
        fs::write(self.dir.join("script"), script).unwrap();
        assert!(Command::new("install").arg("-m755").arg(self.dir.join("script")).arg(self.dir.join("bin/codex")).status().unwrap().success());
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

const ALL: [&str; 3] = ["own", "ann", "bob"];

#[test]
fn a_switch_moves_the_whole_file() {
    let home = Home::new(&ALL);
    for name in ["ann", "bob", "own", "ann"] {
        assert_eq!(
            home.ok(&["switch", "codex", name]),
            format!("active and held: {name}@example.com (Codex)\nuntil it is used up, or: altctl release codex\n")
        );
        assert_eq!(home.active(), name);
        home.check();
    }
    assert_eq!(Home::json(&home.live())["last_refresh"], "2026-12-22T07:36:49.123456789Z");
    assert!(home.fails(&["switch", "codex", "eve"]).contains("no account"));
    // Nobody else has this name, so it needs no platform.
    assert!(home.ok(&["switch", "ann"]).contains("ann@example.com (Codex)"));
    assert_eq!(home.with(|w| w.renewals.clone()), Vec::<String>::new());
    assert_eq!(home.active(), "ann");
}

#[test]
fn a_crash_at_any_step_loses_no_login() {
    for step in ["locked", "kept", "login-written"] {
        for next in [&["switch", "codex", "bob"][..], &["switch", "codex", "own"], &["run", "--once"]] {
            let home = Home::new(&ALL);
            // The copy of the active login is old: Codex renewed it since.
            home.write_stored("own", &login("own", 0, 300));
            let out = home.command(&["switch", "codex", "ann"]).env("ALTCTL_ABORT_AT", step).output().unwrap();
            assert_eq!(out.status.signal(), Some(6), "{step} was not reached");
            home.ok(next);
            home.check();
        }
    }
}

#[test]
fn signing_in_leaves_the_active_account_alone() {
    let home = Home::new(&["own"]);
    let before = fs::read(home.live()).unwrap();
    home.with(|w| w.generation.insert("ann".into(), 4));
    home.fake_codex(Some(&login("ann", 4, 10 * DAY)));
    let said = home.command(&["login", "codex"]).env("BROWSER", "firefox").output().unwrap();
    assert!(String::from_utf8_lossy(&said.stdout).contains("signed in: ann@example.com (Codex)\n"), "{said:?}");
    let file = |name: &str| fs::read_to_string(home.dir.join(name)).unwrap();
    assert_eq!((file("args").trim(), file("mode").trim(), file("browser").trim()), ("login -c cli_auth_credentials_store=\"file\"", "700", "true"));
    assert_eq!(fs::read(home.live()).unwrap(), before);
    home.check();
    home.ok(&["login", "codex", "--device-auth"]);
    assert!(file("args").trim().ends_with("--device-auth"));
    assert!(home.fails(&["login", "codex", "--other"]).contains("altctl login codex takes --device-auth"));
    home.ok(&["switch", "codex", "ann"]);
    home.check();

    // The active account signs in again: its new login goes live.
    home.with(|w| w.generation.insert("ann".into(), 7));
    home.fake_codex(Some(&login("ann", 7, 10 * DAY)));
    home.ok(&["login", "codex"]);
    home.check();

    home.fake_codex(None);
    assert!(home.fails(&["login", "codex"]).contains("nobody signed in"));
    assert!(fs::read_dir(home.state("")).unwrap().flatten().all(|e| !e.path().is_dir()));
    home.check();
}

#[test]
fn an_interrupted_sign_in_is_finished_later() {
    for step in ["signed-in", "adopted"] {
        let home = Home::new(&["own"]);
        home.with(|w| w.generation.insert("ann".into(), 1));
        home.fake_codex(Some(&login("ann", 1, 10 * DAY)));
        let out = home.command(&["login", "codex"]).env("ALTCTL_ABORT_AT", step).output().unwrap();
        assert_eq!(out.status.signal(), Some(6));
        home.ok(&["run", "--once"]);
        home.check();
    }
}

#[test]
fn the_first_account_can_sign_in_with_altctl() {
    let home = Home::new(&["own"]);
    fs::remove_dir_all(home.dir.join(".codex")).unwrap();
    fs::remove_dir_all(home.dir.join(".local/share/altctl/codex")).unwrap();
    assert!(home.ok(&["status"]).contains("no account yet: altctl login"));
    home.fake_codex(Some(&login("own", 1, 10 * DAY)));
    home.ok(&["login", "codex"]);
    home.ok(&["switch", "codex", "own"]);
    home.check();
    assert_eq!(fs::metadata(home.dir.join(".codex")).unwrap().permissions().mode() & 0o777, 0o700);
}

#[test]
fn an_idle_login_is_renewed_on_its_last_day_and_the_active_one_never() {
    let home = Home::new(&ALL);
    home.write_live(&login("own", 1, HOUR));
    home.write_stored("ann", &login("ann", 1, 23 * HOUR));
    home.write_stored("bob", &login("bob", 1, 25 * HOUR));
    home.ok(&["run", "--once"]);
    home.ok(&["run", "--once"]);
    assert_eq!(home.with(|w| w.renewals.clone()), ["ann"]);
    home.check();
    let new = Home::json(&home.stored("ann"))["login"].clone();
    assert!(new["last_refresh"].as_str().unwrap().parse::<Timestamp>().unwrap().as_second() > now() - 60);
    // Before the switch too, and a server that is down does not matter as long as the token lasts.
    home.write_stored("bob", &login("bob", 1, 20 * HOUR));
    home.with(|w| w.busy = true);
    home.ok(&["switch", "codex", "bob"]);
    home.check();
    home.write_stored("ann", &login("ann", 2, 60));
    assert!(home.fails(&["switch", "codex", "ann"]).contains("HTTP 503"));
    assert_eq!(home.active(), "bob");
    home.check();
}

#[test]
fn a_login_that_the_server_refuses_needs_a_new_sign_in() {
    let home = Home::new(&ALL);
    // The refresh token was used elsewhere.
    home.write_stored("ann", &login("ann", 0, HOUR));
    // Codex signed this one out: its token is refused long before its end.
    home.with(|w| w.generation.insert("bob".into(), 0));
    home.run(&["run", "--once"]);
    for name in ["ann", "bob"] {
        assert_eq!(Home::json(&home.stored(name))["dead"], true, "{name}");
        assert!(home.fails(&["switch", "codex", name]).contains("sign in again: altctl login codex"));
    }
    assert_eq!(home.ok(&["status"]).matches("login ended").count(), 2);
    let asked = home.with(|w| w.renewals.len());
    home.ok(&["run", "--once"]);
    assert_eq!(home.with(|w| w.renewals.len()), asked, "it asks for a dead login again");
}

#[test]
fn a_login_that_altctl_does_not_understand_is_not_replaced() {
    let key = json!({ "auth_mode": "apikey", "OPENAI_API_KEY": "sk-secret" }).to_string();
    let old_key = json!({ "OPENAI_API_KEY": "sk-secret" }).to_string();
    let nameless = json!({ "tokens": { "id_token": "x", "access_token": "sk-secret", "refresh_token": "y" } }).to_string();
    for text in ["{", "[]", &key, &old_key, &nameless] {
        let home = Home::new(&ALL);
        fs::write(home.live(), text).unwrap();
        let said = home.fails(&["switch", "codex", "ann"]) + &home.fails(&["run", "--once"]);
        assert!(said.contains("active login") && !said.contains("sk-secret"), "{said}");
        assert_eq!(fs::read_to_string(home.live()).unwrap(), text);
    }
    // Another account can sign in all the same.
    let home = Home::new(&["own"]);
    fs::write(home.live(), &key).unwrap();
    home.fake_codex(Some(&login("eve", 1, 5 * DAY)));
    assert!(home.ok(&["login", "codex"]).contains("signed in: eve@example.com (Codex)\n"));
    assert!(home.stored("eve").exists() && fs::read_to_string(home.live()).unwrap() == key);
    let home = Home::new(&ALL);
    fs::write(home.dir.join(".codex/config.toml"), "cli_auth_credentials_store = \"keyring\"\n").unwrap();
    assert!(home.fails(&["switch", "codex", "ann"]).contains("keep its login in a file"));
    assert_eq!(home.active(), "own");
    home.check();
}

#[test]
fn a_token_goes_only_to_its_own_server() {
    let home = Home::new(&ALL);
    let mut other = login("ann", 1, 60);
    other["tokens"]["oauth_provenance"] = json!({ "issuer": "https://login.example.com", "client_id": "x" });
    home.write_stored("ann", &other);
    assert!(home.fails(&["switch", "codex", "ann"]).contains("another server"));
    assert_eq!(home.with(|w| w.renewals.len()), 0);
    other["tokens"]["oauth_provenance"] = json!({ "issuer": format!("{}/", home.url), "client_id": "app_EMoamEEZ73f0CkXaXp7hrann" });
    home.write_stored("ann", &other);
    fs::remove_dir_all(home.state("")).unwrap();
    home.ok(&["switch", "codex", "ann"]);
    home.check();
}

#[test]
fn a_sign_in_in_codex_itself_does_not_lose_the_old_account() {
    let home = Home::new(&["own"]);
    home.ok(&["run", "--once"]);
    home.with(|w| w.generation.insert("eve".into(), 1));
    home.write_live(&login("eve", 1, 10 * DAY));
    home.ok(&["run", "--once"]);
    home.check();
    home.ok(&["switch", "codex", "own"]);
    home.check();
}

#[test]
fn an_account_is_removed_and_the_active_one_is_not() {
    let home = Home::new(&ALL);
    assert!(home.fails(&["remove", "codex", "own"]).contains("is active"));
    assert_eq!(home.ok(&["remove", "codex", "ann"]), "removed: ann@example.com (Codex)\n");
    assert!(!home.stored("ann").exists() && home.stored("bob").exists());
}

/// An open Codex does not follow, so this is for the next one that starts.
#[test]
fn the_rules_choose_the_account_for_the_next_start() {
    let home = Home::new(&ALL);
    home.with(|w| w.usage = BTreeMap::from([("own".into(), free(100)), ("ann".into(), paid(12, 34)), ("bob".into(), free(7))]));
    let first = home.ok(&["run", "--once"]);
    assert!(first.contains("codex: moved from own to bob (active account is blocked)"), "{first}");
    assert_eq!(home.active(), "bob");
    let shown = home.ok(&["status"]);
    let words = shown.split_whitespace().filter(|w| !w.starts_with(['━', '─'])).collect::<Vec<_>>().join(" ");
    // The 5h cap of ann is another one during work.
    for part in ["▌ bob · active ▌ 30d 7/20% 23d 0h", "ann · 7d cap 5h 12", "7d 34/20% 3d", "own · 30d cap 30d 100/20% 23d 0h"] {
        assert!(words.contains(part), "{part} is not in\n{shown}");
    }
    assert!(!shown.contains("restart") && shown.lines().all(|l| l.chars().count() <= 40), "{shown}");
    // Nobody is asked every time.
    assert_eq!(home.with(|w| w.asked.len()), 3);
    let row = fs::read_to_string(home.state("run.jsonl")).unwrap();
    assert!(row.contains(r#""why":"active-blocked""#) && !row.contains("rt-"), "{row}");

    // The user knows better, until the cap.
    assert!(
        home.ok(&["switch", "codex", "own"])
            .ends_with("altctl release codex\nIt is used up already, so the rules\nchoose another one in a minute.\n")
    );
    home.with(|w| w.usage.insert("own".into(), free(3)));
    fs::remove_file(home.state("readings.json")).unwrap();
    assert!(home.ok(&["run", "--once"]).contains("codex: active own: would stay (held by you)"));
    home.ok(&["release", "codex"]);
    home.check();
}

/// With nowhere to go, the caps of the defaults would only look as if they did something.
#[test]
fn a_single_account_has_no_caps_unless_the_config_names_it() {
    let home = Home::new(&["own"]);
    home.with(|w| w.usage = BTreeMap::from([("own".into(), free(64))]));
    let out = home.ok(&["run", "--once"]);
    assert!(out.contains("codex: active own: would stay (best account now)"), "{out}");
    let words = |home: &Home| home.ok(&["status"]).split_whitespace().filter(|w| !w.starts_with(['━', '─'])).collect::<Vec<_>>().join(" ");
    assert!(words(&home).contains("own · active · free ▌ 30d 64% 23d 0h"), "{}", words(&home));
    let config = home.dir.join(".config/altctl/config.toml");
    let text = fs::read_to_string(&config).unwrap() + "\n[[accounts]]\nplatform = \"codex\"\nemail = \"own@example.com\"\nweekly = 80\nsteps = []\n";
    fs::write(&config, text).unwrap();
    assert!(words(&home).contains("own · active ▌ 30d 64/80% 23d 0h"), "{}", words(&home));
}

/// The home of a user with both: trouble with one platform does not stop the other.
#[test]
fn two_platforms_do_not_disturb_each_other() {
    let home = Home::new(&ALL);
    let claude = json!({ "claudeAiOauth": { "accessToken": "a", "refreshToken": "b", "expiresAt": (now() + HOUR) * 1000, "accountUuid": "kim", "organizationUuid": "team" } });
    fs::create_dir(home.dir.join(".claude")).unwrap();
    fs::write(home.dir.join(".claude/.credentials.json"), claude.to_string()).unwrap();
    fs::write(home.dir.join(".claude.json"), r#"{"oauthAccount":{"accountUuid":"kim","emailAddress":"kim@example.com"}}"#).unwrap();
    let out = home.run(&["run", "--once"]);
    let said = String::from_utf8_lossy(&out.stdout).to_string();
    assert!(said.contains("claude: active kim: ") && said.contains("codex: active own: "), "{out:?}");
    let shown = home.ok(&["status"]);
    assert!(shown.contains("\n  Claude Code\n") && shown.contains("\n▌ kim · active") && shown.contains("\n  Codex\n\n▌ own · active"), "{shown}");

    fs::write(home.live(), "{ broken").unwrap();
    let out = home.run(&["run", "--once"]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stdout).contains("claude: active kim: "), "{out:?}");
    fs::write(home.dir.join(".claude/.credentials.json"), "{ broken").unwrap();
    home.write_live(&login("own", 1, 5 * DAY));
    let out = home.run(&["run", "--once"]);
    assert!(!out.status.success() && String::from_utf8_lossy(&out.stdout).contains("codex: active own: "), "{out:?}");
}

#[test]
fn an_open_codex_is_told_about_and_not_disturbed() {
    let home = Home::new(&ALL);
    let program = home.dir.join("codex");
    fs::copy("/bin/sleep", &program).unwrap();
    let open = |folder: Option<&Path>| {
        let mut command = Command::new(&program);
        command.arg("60").env_clear().env("HOME", &home.dir).envs(folder.map(|f| ("CODEX_HOME", f)));
        // Written by this process: a test that forks meanwhile keeps the file open, and then exec refuses it.
        let child = (0..200).find_map(|_| command.spawn().map_err(|_| thread::sleep(std::time::Duration::from_millis(20))).ok());
        child.unwrap()
    };
    let hint = "Restart it.";
    let mut elsewhere = open(Some(Path::new("/nowhere")));
    assert!(!home.ok(&["switch", "codex", "ann"]).contains(hint), "that one has another login file");
    let mut here = open(None);
    assert!(home.ok(&["switch", "codex", "own"]).contains(hint));
    assert!(home.ok(&["switch", "codex", "own"]).contains(hint), "own is active already, but the open one is still ann's");
    let shown = home.ok(&["status"]).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(shown.contains("restart Codex: an open one still uses the account of before"), "{shown}");
    // One that starts now has the login of now. The start of a program is known to two hundredths of a second.
    thread::sleep(std::time::Duration::from_millis(50));
    let mut new = open(None);
    here.kill().and_then(|()| here.wait()).unwrap();
    assert!(!home.ok(&["status"]).contains("restart"));
    // It may be about to renew its token, and the new one would have no place to go.
    home.write_live(&login("own", 1, 9 * 60));
    assert!(home.fails(&["switch", "codex", "ann"]).contains("may renew its login right now"));
    assert_eq!(home.active(), "own");
    new.kill().and_then(|()| new.wait()).unwrap();
    home.ok(&["switch", "codex", "ann"]);
    elsewhere.kill().and_then(|()| elsewhere.wait()).unwrap();
    home.check();
}

/// As after an update: the installer changed the link. No switch before the check is over.
#[test]
fn a_new_version_is_checked_before_the_next_switch() {
    let home = Home::new(&ALL);
    let release = |version: &str| {
        let folder = home.dir.join(format!(".codex/packages/standalone/releases/{version}-x86_64-unknown-linux-musl/bin"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("codex"), "").unwrap();
        fs::create_dir_all(home.dir.join(".local/bin")).unwrap();
        let _ = fs::remove_file(home.dir.join(".local/bin/codex"));
        std::os::unix::fs::symlink(folder.join("codex"), home.dir.join(".local/bin/codex")).unwrap();
    };
    let with = |code: i32, args: &[&str]| {
        fs::write(home.dir.join("lab.sh"), format!("echo run >> \"$HOME/runs\"\nexit {code}\n")).unwrap();
        home.command(args).env("ALTCTL_TEST_LAB", home.dir.join("lab.sh")).output().unwrap()
    };
    release("1.0.0");
    assert!(with(0, &["switch", "codex", "ann"]).status.success());
    assert!(with(0, &["switch", "codex", "bob"]).status.success());
    assert_eq!(fs::read_to_string(home.dir.join("runs")).unwrap(), "run\n");
    release("1.1.0");
    let out = with(1, &["switch", "codex", "ann"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("Codex 1.1.0-x86_64-unknown-linux-musl works differently: no switches"), "{out:?}");
    assert_eq!(home.active(), "bob");
    let words = home.ok(&["status"]).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(words.contains("works differently: no switches"), "{words}");
    assert!(with(1, &["check", "codex", "--accept"]).status.success());
    assert!(with(1, &["switch", "codex", "ann"]).status.success());
    home.check();
}
