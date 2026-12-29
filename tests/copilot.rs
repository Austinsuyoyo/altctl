//! GitHub Copilot CLI, from the outside: a made-up home, a server that knows its accounts, and a stand-in for the CLI.

use altctl::platform::copilot::parse_usage;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

const CONFIG: &str = r#"
timezone = "Asia/Taipei"
[work]
days = []
start = "09:00"
end = "18:00"
[default]
five_hour = 97
five_hour_work = 40
weekly = 100
[[accounts]]
email = "ann"
platform = "copilot"
weekly = 80
[[accounts]]
email = "bob"
platform = "copilot"
weekly = 50
"#;
const HEADER: &str = "// User settings belong in settings.json.\n// This file is managed automatically.\n";

fn usage_body(used: f64, reset: Timestamp) -> Value {
    let remaining = 100.0 - used;
    json!({
        "copilot_plan": "individual",
        "quota_reset_date_utc": reset.to_string(),
        "quota_snapshots": {
            "premium_interactions": {
                "has_quota": true, "unlimited": false, "entitlement": 100.0,
                "remaining": remaining, "percent_remaining": remaining, "quota_reset_at": 0
            }
        }
    })
}

fn free_usage(used_chat: f64, reset: Timestamp) -> Value {
    json!({
        "copilot_plan": "individual",
        "quota_reset_date_utc": reset.to_string(),
        "quota_snapshots": {
            "premium_interactions": {
                "has_quota": false, "unlimited": false, "entitlement": 0.0,
                "remaining": 0.0, "percent_remaining": 0.0, "quota_reset_at": 0
            },
            "chat": {
                "has_quota": true, "unlimited": false, "entitlement": 200.0,
                "remaining": 200.0 * (100.0 - used_chat) / 100.0,
                "percent_remaining": 100.0 - used_chat, "quota_reset_at": 0
            }
        }
    })
}

#[derive(Default)]
struct World {
    tokens: BTreeMap<String, String>,
    usage: BTreeMap<String, Value>,
    asked: Vec<String>,
    busy: bool,
    /// Signed out on the server.
    refused: Vec<String>,
}

fn answer(mut stream: TcpStream, world: &Mutex<World>) {
    let (mut bytes, mut chunk) = (Vec::new(), [0; 4096]);
    let (head, _body) = loop {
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
    } else if head.starts_with("GET /copilot_internal/user ") {
        let token = header("authorization").strip_prefix("token ").unwrap_or_default().to_string();
        assert!(header("user-agent").starts_with("altctl/"));
        let name = w.tokens.get(&token).cloned().unwrap_or_else(|| panic!("unknown token {token}"));
        w.asked.push(name.clone());
        if w.refused.contains(&name) {
            (401, json!({}))
        } else {
            (200, w.usage.get(&name).cloned().unwrap_or_else(|| usage_body(0.0, Timestamp::now() + SignedDuration::from_hours(24 * 20))))
        }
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
    fn new(names: &[&str]) -> Home {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("copilot-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        for sub in [".copilot", ".config/altctl", ".local/share/altctl/copilot", "bin"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        fs::write(dir.join(".config/altctl/config.toml"), CONFIG).unwrap();
        let tokens: BTreeMap<String, String> = names.iter().map(|n| (format!("gho_{n}"), n.to_string())).collect();
        let world = Arc::new(Mutex::new(World { tokens, ..World::default() }));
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
        home.write_live_config(names, names[0]);
        home.fake_copilot(None, None);
        names[1..].iter().for_each(|n| home.write_stored(n, &format!("gho_{n}")));
        home
    }

    fn with<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.world.lock().unwrap())
    }

    fn config_path(&self) -> PathBuf {
        self.dir.join(".copilot/config.json")
    }

    fn stored(&self, name: &str) -> PathBuf {
        self.dir.join(format!(".local/share/altctl/copilot/{name}.json"))
    }

    fn state(&self, file: &str) -> PathBuf {
        self.dir.join(".local/state/altctl/copilot").join(file)
    }

    fn token_entry(token: &str) -> Value {
        json!({ "token": token })
    }

    fn config_value(&self, names: &[&str], active: &str) -> Value {
        let mut tokens = serde_json::Map::new();
        let mut users = Vec::new();
        for name in names {
            let token = format!("gho_{name}");
            tokens.insert(format!("https://github.com:{name}"), Self::token_entry(&token));
            tokens.insert(format!("https://github.com:{name}:github"), Self::token_entry(&token));
            users.push(json!({ "host": "https://github.com", "login": name, "kind": "githubDotCom" }));
        }
        json!({
            "authTokens": tokens,
            "loggedInUsers": users,
            "lastLoggedInUser": { "host": "https://github.com", "login": active },
            "trustedFolders": ["/work"],
            "installedPlugins": { "a": true }
        })
    }

    fn write_live_config(&self, names: &[&str], active: &str) {
        let text = format!("{HEADER}{}\n", serde_json::to_string_pretty(&self.config_value(names, active)).unwrap());
        fs::write(self.config_path(), text).unwrap();
        fs::set_permissions(self.config_path(), fs::Permissions::from_mode(0o600)).unwrap();
    }

    fn write_stored(&self, name: &str, token: &str) {
        let record = json!({
            "login": {
                format!("https://github.com:{name}"): { "token": token },
                format!("https://github.com:{name}:github"): { "token": token },
            },
            "account": { "host": "https://github.com", "login": name, "kind": "githubDotCom" }
        });
        fs::write(self.stored(name), record.to_string()).unwrap();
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

    fn config(&self) -> Value {
        let text = fs::read_to_string(self.config_path()).unwrap();
        let at = text.find('{').unwrap();
        serde_json::from_str(&text[at..]).unwrap()
    }

    fn active(&self) -> String {
        self.config()["lastLoggedInUser"]["login"].as_str().unwrap().into()
    }

    /// A program named copilot that signs in with this login when it is told to.
    fn fake_copilot(&self, login: Option<&str>, token: Option<&str>) {
        let write = match login {
            Some(name) => {
                let default_token = format!("gho_{name}");
                let token = token.unwrap_or(&default_token);
                let mut tokens = serde_json::Map::new();
                tokens.insert(format!("https://github.com:{name}:github"), json!({ "token": token }));
                let config = json!({
                    "authTokens": tokens,
                    "loggedInUsers": [{ "host": "https://github.com", "login": name, "kind": "githubDotCom" }],
                    "lastLoggedInUser": { "host": "https://github.com", "login": name }
                });
                format!("cat > \"$COPILOT_HOME/config.json\" <<'EOF'\n{HEADER}{}\nEOF\n", serde_json::to_string_pretty(&config).unwrap())
            }
            None => String::new(),
        };
        let script = format!(
            "#!/bin/sh\necho \"$*\" > \"$HOME/args\"\necho \"$COPILOT_HOME\" > \"$HOME/copilot_home\"\nstat -c %a \"$COPILOT_HOME\" > \"$HOME/mode\"\ncat \"$COPILOT_HOME/settings.json\" > \"$HOME/settings\"\necho \"$BROWSER\" > \"$HOME/browser\"\n{write}exit {}\n",
            i32::from(login.is_none())
        );
        fs::write(self.dir.join("script"), script).unwrap();
        assert!(Command::new("install").arg("-m755").arg(self.dir.join("script")).arg(self.dir.join("bin/copilot")).status().unwrap().success());
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

const ALL: [&str; 2] = ["ann", "bob"];

#[test]
fn a_switch_moves_the_active_account_and_keeps_other_things() {
    let home = Home::new(&ALL);
    assert_eq!(home.ok(&["switch", "copilot", "bob"]), "active and held: bob (Copilot CLI)\nuntil it is used up, or: altctl release copilot\n");
    assert_eq!(home.active(), "bob");
    let config = home.config();
    assert_eq!(config["trustedFolders"], json!(["/work"]));
    assert_eq!(config["installedPlugins"], json!({ "a": true }));
    assert!(config["authTokens"].get("https://github.com:ann").is_some(), "the other account's token is kept");
    assert!(config["authTokens"].get("https://github.com:bob:github").is_some());
    assert_eq!(config["loggedInUsers"].as_array().unwrap().len(), 2);
    assert!(fs::read_to_string(home.config_path()).unwrap().starts_with(HEADER));
    assert_eq!(fs::metadata(home.config_path()).unwrap().permissions().mode() & 0o777, 0o600);
    // The moved-from login is kept in the store.
    assert!(home.stored("ann").exists());
    assert_eq!(home.ok(&["switch", "copilot", "ann"]), "active and held: ann (Copilot CLI)\nuntil it is used up, or: altctl release copilot\n");
    assert_eq!(home.active(), "ann");
    assert!(home.fails(&["switch", "copilot", "nobody"]).contains("no account"));
    assert!(home.ok(&["switch", "ann"]).contains("ann (Copilot CLI)"), "nobody else has this name, so it needs no platform");
}

#[test]
fn the_monthly_quota_is_read_and_a_free_plan_uses_its_chat_quota() {
    let home = Home::new(&ALL);
    let now = Timestamp::now();
    home.with(|w| {
        w.usage.insert("ann".into(), usage_body(70.0, now + SignedDuration::from_hours(72)));
        w.usage.insert("bob".into(), free_usage(10.0, now + SignedDuration::from_hours(120)));
    });
    let first = home.ok(&["run", "--once"]);
    assert!(first.contains("copilot: active ann: ") && first.contains("best account now"), "{first}");
    assert_eq!(home.active(), "ann");
    let shown = home.ok(&["status"]);
    let words = shown.split_whitespace().filter(|w| !w.starts_with(['━', '─'])).collect::<Vec<_>>().join(" ");
    for part in ["30d 70/80%", "30d 10/50%"] {
        assert!(words.contains(part), "{part} is not in\n{shown}");
    }
    assert!(!words.contains("30d 100%"), "the free plan's unused premium quota is not used\n{shown}");
    assert!(shown.lines().all(|l| l.chars().count() <= 40), "{shown}");
    assert_eq!(home.with(|w| w.asked.clone()), vec!["ann", "bob"]);
    let row = fs::read_to_string(home.state("run.jsonl")).unwrap();
    assert!(row.contains(r#""why":"best""#) && !row.contains("gho_"), "{row}");

    // A server that is down is kept as a failure, and nothing moves.
    fs::remove_file(home.state("readings.json")).unwrap();
    home.with(|w| w.busy = true);
    let out = home.run(&["run", "--once"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("HTTP 503"), "{out:?}");
}

#[test]
fn signing_in_leaves_the_active_account_alone() {
    let home = Home::new(&["ann"]);
    let before = fs::read(home.config_path()).unwrap();
    home.with(|w| {
        w.tokens.insert("gho_eve".into(), "eve".into());
    });
    home.fake_copilot(Some("eve"), Some("gho_eve"));
    let said = home.command(&["login", "copilot"]).env("BROWSER", "firefox").output().unwrap();
    assert!(said.status.success(), "{said:?}");
    assert!(String::from_utf8_lossy(&said.stdout).contains("signed in: eve (Copilot CLI)\n"), "{said:?}");
    let file = |name: &str| fs::read_to_string(home.dir.join(name)).unwrap();
    assert_eq!(file("args").trim(), "login --device-code");
    assert_eq!(file("mode").trim(), "700");
    assert_eq!(file("browser").trim(), "true");
    assert_eq!(serde_json::from_str::<Value>(&file("settings")).unwrap(), json!({ "storeTokenPlaintext": true }));
    assert!(file("copilot_home").contains(".local/state/altctl/copilot/login-"));
    assert_eq!(fs::read(home.config_path()).unwrap(), before);
    assert!(home.stored("eve").exists());
    assert!(home.fails(&["login", "copilot", "--other"]).contains("altctl login copilot takes --device-code or --web-flow"));
    home.ok(&["login", "copilot", "--device-code"]);
    assert!(file("args").trim() == "login --device-code");

    // Switching to it writes both spellings of the token, though the sign-in had one.
    home.ok(&["switch", "copilot", "eve"]);
    assert_eq!(home.active(), "eve");
    let config = home.config();
    assert_eq!(config["authTokens"]["https://github.com:eve:github"]["token"], "gho_eve");
    assert_eq!(config["authTokens"]["https://github.com:eve"]["token"], "gho_eve");

    // Nobody signed in: no account is added and the temporary directory is gone.
    home.fake_copilot(None, None);
    assert!(home.fails(&["login", "copilot"]).contains("nobody signed in"));
    assert!(fs::read_dir(home.dir.join(".local/state/altctl/copilot")).unwrap().flatten().all(|e| !e.path().is_dir()));
}

#[test]
fn a_login_in_the_keyring_is_refused_and_not_replaced() {
    let home = Home::new(&ALL);
    let mut config = home.config();
    config.as_object_mut().unwrap().remove("authTokens");
    let text = format!("{HEADER}{}\n", serde_json::to_string_pretty(&config).unwrap());
    fs::write(home.config_path(), &text).unwrap();
    let said = home.fails(&["switch", "copilot", "bob"]);
    assert!(said.contains("system keyring") && said.ends_with("in Copilot CLI itself: copilot login\n"), "{said}");
    let shown = home.run(&["status"]);
    assert!(String::from_utf8_lossy(&shown.stderr).contains("system keyring"), "{shown:?}");

    // Another account can sign in all the same, and nothing of the sign-in stays behind.
    home.fake_copilot(Some("eve"), None);
    assert!(home.ok(&["login", "copilot"]).contains("signed in: eve (Copilot CLI)\n"));
    assert!(home.stored("eve").exists());
    assert!(fs::read_dir(home.state("")).unwrap().flatten().all(|e| !e.path().is_dir()));
    assert_eq!(fs::read_to_string(home.config_path()).unwrap(), text);
}

#[test]
fn a_removed_account_is_also_gone_from_the_files_of_copilot() {
    let home = Home::new(&ALL);
    home.ok(&["switch", "copilot", "bob"]);
    assert!(fs::read_to_string(home.config_path()).unwrap().contains("gho_ann"));
    assert_eq!(home.ok(&["remove", "copilot", "ann"]), "removed: ann (Copilot CLI)\n");
    let text = fs::read_to_string(home.config_path()).unwrap();
    assert!(!text.contains("ann") && text.starts_with(HEADER) && !home.stored("ann").exists(), "{text}");
    assert_eq!((home.active().as_str(), &home.config()["trustedFolders"]), ("bob", &json!(["/work"])));
    assert_eq!(home.config()["authTokens"].as_object().unwrap().len(), 2);
    assert!(home.fails(&["remove", "copilot", "bob"]).contains("is active"));
}

#[test]
fn a_token_goes_only_to_its_own_server() {
    let home = Home::new(&["ann"]);
    let text = fs::read_to_string(home.config_path()).unwrap().replace("https://github.com", "https://ghe.example.com");
    fs::write(home.config_path(), text).unwrap();
    let out = home.run(&["run", "--once"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("this login is from ghe.example.com"), "{out:?}");
    assert!(home.with(|w| w.asked.is_empty()));
    let copy = home.dir.join(".local/share/altctl/copilot/ann_40ghe_2eexample_2ecom.json");
    assert!(copy.exists(), "it does not take the account for the one on github.com");
}

/// Its tokens have no end, so only the server says that one does not work any more.
#[test]
fn a_refused_login_needs_a_new_sign_in_whatever_failed_before() {
    let home = Home::new(&ALL);
    home.with(|w| w.busy = true);
    home.run(&["run", "--once"]);
    let file = home.state("readings.json");
    let mut readings: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(readings["bob"]["failures"], 1);
    readings["bob"]["retry_at"] = Value::Null;
    fs::write(&file, readings.to_string()).unwrap();
    home.with(|w| (w.busy, w.refused) = (false, vec!["bob".into()]));
    home.run(&["run", "--once"]);
    let record: Value = serde_json::from_slice(&fs::read(home.stored("bob")).unwrap()).unwrap();
    assert_eq!(record["dead"], true);
    assert!(home.fails(&["switch", "copilot", "bob"]).contains("sign in again: altctl login copilot"));
}

#[test]
fn a_hold_ends_with_the_command_that_the_screen_names() {
    let home = Home::new(&ALL);
    home.ok(&["switch", "copilot", "bob"]);
    let shown = home.ok(&["status"]);
    assert!(shown.contains("  held, until: altctl release copilot\n"), "{shown}");
    home.ok(&["release", "copilot"]);
    assert!(!home.ok(&["status"]).contains("held"));
}

#[test]
fn the_reset_time_is_read_in_every_form() {
    let quota = |more: Value| {
        let mut body = json!({ "quota_snapshots": { "chat": { "entitlement": 200, "percent_remaining": 75.0, "quota_reset_at": 1_798_761_600 } } });
        body.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        parse_usage(&body.to_string()).map(|u| u.spans[0].resets_at)
    };
    let (january, february) = (Some("2027-01-01T00:00:00Z".parse().unwrap()), Some("2027-02-01T00:00:00Z".parse().unwrap()));
    assert_eq!(quota(json!({ "quota_reset_date": "2027-02-01", "quota_reset_date_utc": "2027-02-01T00:00:00.000Z" })), Ok(february));
    assert_eq!(quota(json!({ "quota_reset_date": "2027-02-01" })), Ok(february));
    assert_eq!(quota(json!({ "quota_reset_date": "2027-02-01", "quota_reset_date_utc": "soon" })), Ok(february));
    assert_eq!(quota(json!({ "quota_reset_date": "soon" })), Ok(january));
    assert_eq!(quota(json!({})), Ok(january));
}

#[test]
fn a_bad_config_stops_every_switch() {
    let home = Home::new(&ALL);
    for text in ["{", "[]"] {
        fs::write(home.config_path(), text).unwrap();
        let said = home.fails(&["switch", "copilot", "bob"]) + &home.fails(&["run", "--once"]);
        assert!(said.contains("active login"), "{said}");
        assert_eq!(fs::read_to_string(home.config_path()).unwrap(), text);
    }
    fs::write(home.config_path(), r#"{"loggedInUsers":[],"authTokens":[]}"#).unwrap();
    let said = home.fails(&["switch", "copilot", "bob"]);
    assert!(said.contains("authTokens"), "{said}");
    assert_eq!(fs::read_to_string(home.config_path()).unwrap(), r#"{"loggedInUsers":[],"authTokens":[]}"#);
}
