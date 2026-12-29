//! agy, from the outside: a made-up home, and a stand-in for agy where its installer puts the real one.
//! It does what tests/lab/agy.py found out about the real one.

use altctl::platform::agy::parse_usage;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// It knows `usage --json` and `login`. `$WORLD/<name>` holds what is left of the week in percent, or "revoked".
const AGY: &str = r#"#!/usr/bin/env python3
import datetime, json, os, pathlib, sys
world, home = pathlib.Path("WORLD"), pathlib.Path(os.environ["HOME"])
folder = home / ".gemini/antigravity-cli"
file, session, log = folder / "antigravity-oauth-token-unified", folder / "antigravity-oauth-token-unified-session", folder / "cli.log"
with open(world / "asked", "a") as f: print("user" if home == world.parent else "apart", *sys.argv[1:], os.environ.get("AGY_ACCOUNT", ""), file=f)
def stop():
    print("Error: Please sign in to view account usage.", file=sys.stderr); sys.exit(1)
if sys.argv[1] == "login":
    name = (world / "login").read_text() if (world / "login").exists() else sys.exit(1)
    folder.mkdir(parents=True)
    token = {"access_token": f"at-{name}-0", "refresh_token": f"rt-{name}", "expiry": "2099-01-01T00:00:00Z"}
    file.write_text(json.dumps({"token": token, "id_token_email": f"{name}@example.com"})); session.write_text(""); sys.exit(0)
if not (file.exists() and session.exists()): stop()
login = json.loads(file.read_text()); token = login["token"]
name = token["refresh_token"][3:]
left = (world / name).read_text() if (world / name).exists() else "90"
if (world / "offline").exists(): log.write_text("token refresh failed due to network error"); stop()
if datetime.datetime.fromisoformat(token["expiry"].replace("Z", "+00:00")) < datetime.datetime.now(datetime.timezone.utc):
    if left == "revoked": log.write_text('token refresh failed: oauth2: "invalid_grant" "revoked."'); stop()
    token["access_token"] = f"at-{name}-" + str(int(token["access_token"].rsplit("-", 1)[1]) + 1); token["expiry"] = "2099-01-01T00:00:00+08:00"
    file.write_text(json.dumps(login))
if left == "revoked": stop()
bucket = {"window": "weekly", "remaining_fraction": float(left) / 100, "reset_time": (datetime.datetime.now(datetime.timezone.utc) + datetime.timedelta(days=3, minutes=1)).isoformat()}
print(json.dumps({"command": {"data": {"groups": [{"buckets": [bucket]}]}}}))
"#;

fn login(name: &str, minutes: i64) -> Value {
    let expiry = (Timestamp::now() + SignedDuration::from_mins(minutes)).to_string();
    let token = json!({ "access_token": format!("at-{name}-0"), "token_type": "Bearer", "refresh_token": format!("rt-{name}"), "expiry": expiry });
    json!({ "token": token, "auth_method": "consumer", "unified": true, "id_token_email": format!("{name}@example.com"), "somethingNew": [1] })
}

struct Home {
    dir: PathBuf,
}

static COUNT: AtomicU32 = AtomicU32::new(0);

impl Home {
    /// The first one is active, the others are in the store.
    fn new(names: &[&str]) -> Home {
        let name = format!("agy-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&dir);
        for sub in [".gemini/antigravity-cli", ".config/altctl", ".local/bin", ".local/share/altctl/agy", "tmp", "world"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        fs::write(dir.join(".config/altctl/config.toml"), include_str!("../config.example.toml")).unwrap();
        let home = Home { dir };
        home.write_live(&login(names[0], 60));
        names[1..].iter().for_each(|n| home.write_stored(n, 60));
        home.program("agy", &AGY.replace("WORLD", home.dir.join("world").to_str().unwrap()));
        home.program("lab", "#!/bin/sh\nexit 0\n");
        home
    }

    fn live(&self) -> PathBuf {
        self.dir.join(".gemini/antigravity-cli/antigravity-oauth-token-unified")
    }

    fn stored(&self, name: &str) -> PathBuf {
        self.dir.join(format!(".local/share/altctl/agy/{name}_40example_2ecom.json"))
    }

    fn state(&self, file: &str) -> PathBuf {
        self.dir.join(".local/state/altctl/agy").join(file)
    }

    fn write_live(&self, login: &Value) {
        fs::write(self.live(), login.to_string()).unwrap();
        fs::write(self.live().with_extension("").with_file_name("antigravity-oauth-token-unified-session"), "").unwrap();
    }

    fn write_stored(&self, name: &str, minutes: i64) {
        fs::write(self.stored(name), json!({ "login": login(name, minutes) }).to_string()).unwrap();
    }

    fn program(&self, name: &str, text: &str) {
        let script = self.dir.join("script");
        fs::write(&script, text).unwrap();
        assert!(Command::new("install").arg("-m755").arg(&script).arg(self.dir.join(".local/bin").join(name)).status().unwrap().success());
    }

    fn world(&self, file: &str, text: &str) {
        fs::write(self.dir.join("world").join(file), text).unwrap();
    }

    fn asked(&self) -> Vec<String> {
        fs::read_to_string(self.dir.join("world/asked")).unwrap_or_default().lines().map(|l| l.trim().into()).collect()
    }

    fn json(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    fn active(&self) -> String {
        Home::json(&self.live())["token"]["refresh_token"].as_str().unwrap()[3..].into()
    }

    /// With the PATH of a service, which does not lead to agy.
    fn run(&self, args: &[&str]) -> Output {
        let mut c = Command::new(env!("CARGO_BIN_EXE_altctl"));
        // The user signs in from a terminal, where the way to agy is known.
        let terminal = if args[0] == "login" { format!("{}:", self.dir.join(".local/bin").display()) } else { String::new() };
        c.args(args).env_clear().env("HOME", &self.dir).env("PATH", terminal + "/usr/bin:/bin").env("TMPDIR", self.dir.join("tmp"));
        c.env("ALTCTL_TEST_LAB", self.dir.join(".local/bin/lab")).env("AGY_ACCOUNT", "somebody-else").output().unwrap()
    }

    /// What it printed, also as an error, without the bars.
    fn said(&self, args: &[&str]) -> String {
        let out = self.run(args);
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        text.split_whitespace().filter(|w| !w.starts_with(['━', '─'])).collect::<Vec<_>>().join(" ")
    }

    fn forget_readings(&self) {
        let _ = fs::remove_file(self.state("readings.json"));
    }

    /// Nothing with a token is left where it should not be.
    fn check(&self) {
        let apart = fs::read_dir(self.state("")).unwrap().flatten().filter(|e| e.path().is_dir()).count();
        assert_eq!((apart, fs::read_dir(self.dir.join("tmp")).unwrap().count()), (0, 0), "a home for agy stayed behind");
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
fn a_switch_moves_the_login_with_every_key() {
    let home = Home::new(&ALL);
    for name in ["ann", "bob", "own"] {
        assert!(home.said(&["switch", "agy", name]).starts_with(&format!("active and held: {name}@example.com (agy)")));
        assert_eq!((home.active().as_str(), &Home::json(&home.live())["somethingNew"]), (name, &json!([1])));
        assert!(home.stored("own").exists());
    }
    assert!(home.asked().is_empty(), "a switch needs no network as long as the token lasts");
}

/// An open agy does not follow, so this is for the next one that starts.
#[test]
fn the_rules_choose_the_account_for_the_next_start() {
    let home = Home::new(&ALL);
    home.world("own", "75");
    home.world("ann", "60");
    home.world("bob", "95");
    let said = home.said(&["run", "--once"]);
    assert!(said.contains("agy: moved from own to bob (active account is blocked)"), "{said}");
    assert_eq!(home.active(), "bob");
    let shown = home.said(&["status"]);
    for part in ["bob · active ▌ 7d 5/20%", "ann · 7d cap 7d 40/20%", "own · 7d cap 7d 25/20%"] {
        assert!(shown.contains(part), "{part} is not in {shown}");
    }
    let mut asked = home.asked();
    asked.sort();
    // The active one in the home of the user, where agy keeps it fresh. The variables of another login do not reach it.
    assert_eq!(asked, ["apart usage --json", "apart usage --json", "user usage --json"]);
    home.check();
}

#[test]
fn agy_renews_the_logins() {
    // The token of the active one ended long ago: agy renews it when it is asked.
    let home = Home::new(&["own", "ann"]);
    home.write_live(&login("own", -600));
    home.write_stored("ann", 5);
    home.said(&["run", "--once"]);
    assert_eq!(Home::json(&home.live())["token"]["access_token"], "at-own-1");
    let ann = Home::json(&home.stored("ann"));
    assert_eq!((&ann["login"]["token"]["access_token"], &ann["login"]["somethingNew"]), (&json!("at-ann-1"), &json!([1])));
    assert_eq!(home.active(), "own");
    home.check();
}

/// Without network the real agy says that nobody is signed in, as it does for a login that was revoked.
#[test]
fn only_a_revoked_login_needs_a_new_sign_in() {
    let home = Home::new(&["own", "ann"]);
    home.write_stored("ann", 5);
    home.world("offline", "");
    let said = home.said(&["run", "--once"]);
    assert!(said.contains("agy ended with exit status: 1") && !said.contains("has ended"), "{said}");
    assert_ne!(Home::json(&home.stored("ann"))["dead"], true);
    fs::remove_file(home.dir.join("world/offline")).unwrap();
    home.world("ann", "revoked");
    home.forget_readings();
    assert!(home.said(&["run", "--once"]).contains("ann@example.com: the login has ended, sign in again"));
    assert_eq!(Home::json(&home.stored("ann"))["dead"], true);
    assert!(home.said(&["switch", "agy", "ann"]).contains("sign in again: altctl login agy"));

    home.world("login", "ann");
    home.world("ann", "90");
    assert!(home.said(&["login", "agy"]).contains("signed in: ann@example.com (agy)"));
    assert!(home.said(&["switch", "agy", "ann"]).contains("active and held: ann"));
    home.check();
}

#[test]
fn signing_in_leaves_the_active_account_alone() {
    let home = Home::new(&["own"]);
    let before = fs::read(home.live()).unwrap();
    assert!(home.said(&["login", "agy"]).contains("nobody signed in"));
    assert!(home.said(&["login", "agy", "--other"]).contains("altctl login agy takes nothing more"));
    // Two emails that differ only in a sign are two accounts.
    for name in ["a.b", "a_b"] {
        home.world("login", name);
        assert!(home.said(&["login", "agy"]).contains(&format!("signed in: {name}@example.com (agy)")));
    }
    assert!(home.stored("a_2eb").exists() && home.stored("a_5fb").exists());
    assert_eq!(fs::read(home.live()).unwrap(), before);
    assert_eq!(home.said(&["remove", "agy", "a.b"]), "removed: a.b@example.com (agy)");
    home.check();
}

/// The rounds of all platforms come one after the other, so nothing may wait for ever.
#[test]
fn an_agy_that_hangs_is_ended() {
    let home = Home::new(&["own"]);
    home.program("agy", "#!/bin/sh\nexec sleep 60\n");
    // The real one, with less patience.
    home.program("timeout", "#!/bin/sh\n[ \"$4\" = agy ] || exec /usr/bin/timeout \"$@\"\necho \"$1 $2 $3\" > \"$HOME/patience\"\nshift 3\nexec /usr/bin/timeout -k 1 1 \"$@\"\n");
    let start = Instant::now();
    let said = home.said(&["run", "--once"]);
    assert!(said.contains("agy did not answer") && start.elapsed() < Duration::from_secs(20), "{said}");
    assert_eq!(fs::read_to_string(home.dir.join("patience")).unwrap(), "-k 10 30\n");
    home.forget_readings();
    fs::remove_file(home.dir.join(".local/bin/agy")).unwrap();
    assert!(home.said(&["run", "--once"]).contains("agy is not installed"));
}

/// A service that is stopped has no time to clean up.
#[test]
fn what_a_stopped_altctl_left_goes_away() {
    let home = Home::new(&["own", "ann"]);
    let left = home.state("agy-999999999-0/.gemini/antigravity-cli");
    fs::create_dir_all(&left).unwrap();
    fs::write(left.join("antigravity-oauth-token-unified"), login("ann", 60).to_string()).unwrap();
    home.said(&["run", "--once"]);
    home.check();
}

#[test]
fn a_login_in_the_keyring_is_not_replaced() {
    let home = Home::new(&ALL);
    home.program("busctl", "#!/bin/sh\necho 'org.freedesktop.secrets - - - (activatable) - - -'\n");
    let before = fs::read(home.live()).unwrap();
    assert!(home.said(&["switch", "agy", "ann"]).contains("keyring of the desktop"));
    assert_eq!(fs::read(home.live()).unwrap(), before);
}

#[test]
fn an_open_agy_is_told_about() {
    let home = Home::new(&ALL);
    let program = home.dir.join("agy");
    fs::copy("/bin/sleep", &program).unwrap();
    let mut command = Command::new(&program);
    command.arg("60").env_clear().env("HOME", &home.dir);
    let mut open = (0..200).find_map(|_| command.spawn().map_err(|_| thread::sleep(Duration::from_millis(20))).ok()).unwrap();
    assert!(!home.said(&["status"]).contains("restart"));
    assert!(home.said(&["switch", "agy", "ann"]).contains("Restart it."));
    assert!(home.said(&["status"]).contains("restart agy: an open one still uses the account of before"));
    open.kill().and_then(|()| open.wait()).unwrap();
    assert!(!home.said(&["status"]).contains("restart"));
}

#[test]
fn a_new_version_is_checked_before_the_next_switch() {
    let home = Home::new(&ALL);
    home.program("lab", "#!/bin/sh\necho run >> \"$HOME/runs\"\nexit 1\n");
    let said = home.said(&["switch", "agy", "ann"]);
    assert!(said.contains("agy of 20") && said.contains("works differently: no switches"), "{said}");
    assert_eq!((home.active().as_str(), fs::read_to_string(home.dir.join("runs")).unwrap().as_str()), ("own", "run\n"));
}

fn reply(groups: Value) -> String {
    json!({ "status": "SUCCESS", "command": { "name": "usage", "data": { "groups": groups } } }).to_string()
}

#[test]
fn a_limit_without_a_number_does_not_hide_the_others() {
    let weekly = |rest: f64| json!({ "id": "w", "window": "weekly", "remaining_fraction": rest, "reset_time": "2099-01-04T15:05:12Z" });
    let spans = |groups: Value| parse_usage(&reply(groups)).map(|u| u.spans.into_iter().map(|s| (s.minutes, s.used.round())).collect::<Vec<_>>());
    let nameless = json!({ "window": "weekly" });
    let unknown = json!({ "window": "lunar", "remaining_fraction": 0.5 });
    let short = json!({ "window": "five_hour", "remaining_fraction": 1.0 });
    assert_eq!(
        spans(json!([{ "description": "text" }, { "buckets": [nameless, weekly(0.6), unknown, short] }])),
        Ok(vec![(300, 0.0), (10_080, 40.0)])
    );
    assert!(spans(json!([{ "buckets": [nameless] }])).unwrap_err().contains("no limit"));
    assert!(parse_usage("{}").unwrap_err().contains("no groups"));
    let bad = json!({ "window": "weekly", "remaining_fraction": 0.5, "reset_time": "soon" });
    assert!(spans(json!([{ "buckets": [bad] }])).unwrap_err().contains("reset time"));
    assert_eq!(parse_usage(&reply(json!([{ "buckets": [weekly(0.6)] }]))).unwrap().spans[0].resets_at, Some("2099-01-04T15:05:00Z".parse().unwrap()));
}

#[test]
fn a_file_that_altctl_does_not_understand_stays_as_it_is() {
    for (text, trouble) in [("{", "active login"), ("[]", "active login"), (r#"{"token":{"refresh_token":"x"}}"#, "no account id")] {
        let home = Home::new(&ALL);
        fs::write(home.live(), text).unwrap();
        let said = home.said(&["switch", "agy", "ann"]) + &home.said(&["run", "--once"]);
        assert!(said.contains(trouble), "{text}: {said}");
        assert_eq!(fs::read_to_string(home.live()).unwrap(), text);
    }
}
