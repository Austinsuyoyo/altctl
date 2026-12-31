mod common;

use common::{Fault, Home, account, login};
use serde_json::json;
use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread;
use std::time::Duration;

const ALL: [&str; 3] = ["own", "ann", "bob"];

#[test]
fn a_switch_moves_the_login_and_nothing_else() {
    let home = Home::new(&ALL);
    for name in ["ann", "bob", "own", "ann"] {
        assert_eq!(
            home.ok(&["switch", name]),
            format!("active and held: {name}@example.com (Claude Code)\nuntil it is used up, or: altctl release claude\n")
        );
        assert_eq!(home.active(), name);
        home.check();
    }
    let live = Home::json(&home.live())["claudeAiOauth"].clone();
    assert_eq!(live["somethingNew"].to_string(), r#"{"keep":[1,2.5,1000.0]}"#);
    home.ok(&["switch", "ANN@example.com"]);
    assert!(home.fails(&["switch", "eve"]).contains("no account"));
    home.check();
}

#[test]
fn a_crash_at_any_step_loses_no_login() {
    for step in ["locked", "kept", "login-written", "config-written"] {
        for next in [["switch", "bob"], ["switch", "own"], ["run", "--once"]] {
            let home = Home::new(&ALL);
            // The copy of the active login in the store is old: Claude Code renewed it since.
            home.write_stored("own", &login("own", 0, 300));
            let out = home.command(&["switch", "ann"]).env("ALTCTL_ABORT_AT", step).output().unwrap();
            assert_eq!(out.status.signal(), Some(6), "{step} was not reached");
            assert_eq!(home.locks().len(), 4);
            home.age_locks();
            home.ok(&next);
            // A round without a switch needs no lock. Claude Code takes such old ones over.
            if next[0] == "run" {
                home.locks().iter().for_each(|l| fs::remove_dir(l).unwrap());
            }
            home.check();
        }
    }
}

#[test]
fn a_fresh_lock_is_respected() {
    for lock in 0..4 {
        let home = Home::new(&ALL);
        let dir = home.lock_dirs()[lock].clone();
        fs::create_dir(&dir).unwrap();
        let before = fs::read(home.live()).unwrap();
        // Released in time: the switch waits for it.
        thread::scope(|s| {
            s.spawn(|| {
                thread::sleep(Duration::from_millis(400));
                assert_eq!(fs::read(home.live()).unwrap(), before, "changed under the lock of Claude Code");
                fs::remove_dir(&dir).unwrap();
            });
            home.ok(&["switch", "ann"]);
        });
        home.check();
    }
    let home = Home::new(&ALL);
    let dir = home.lock_dirs()[0].clone();
    fs::create_dir(&dir).unwrap();
    assert!(home.fails(&["switch", "ann"]).contains("Claude Code is busy"));
    assert_eq!(home.locks(), std::slice::from_ref(&dir), "it holds no lock while it waits, and leaves the other's");
    fs::remove_dir(&dir).unwrap();
    assert_eq!(home.active(), "own");
    home.check();
}

#[test]
fn claude_code_renews_while_altctl_switches() {
    let home = Home::new(&ALL);
    // Here Claude Code itself holds the locks at any time.
    home.server.with(|w| w.locks.clear());
    let (done, renewed) = (AtomicBool::new(false), AtomicU32::new(0));
    thread::scope(|s| {
        for _ in 0..2 {
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    renewed.fetch_add(home.claude_renews().into(), Ordering::Relaxed);
                    thread::sleep(Duration::from_millis(3));
                }
            });
        }
        let switched = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for i in 0..50 {
                // Three at once: the user, the service, and somebody who looks.
                let others = [["run", "--once"].as_slice(), &["status"]].map(|args| home.command(args).output());
                home.ok(&["switch", ALL[i % 3]]);
                assert!(others.into_iter().all(|o| o.unwrap().status.success()));
            }
        }));
        done.store(true, Ordering::Relaxed);
        switched.unwrap();
    });
    let renewed = renewed.into_inner();
    assert!(renewed > 60, "only {renewed} renewals: this proves nothing");
    home.server.with(|w| assert_eq!(w.reused, Vec::<String>::new()));
    home.check();
}

#[test]
fn a_refused_login_does_not_replace_the_stored_one() {
    let home = Home::new(&ALL);
    home.ok(&["run", "--once"]);
    let mut blank = login("own", 1, 300);
    blank["accessToken"] = "".into();
    blank["refreshToken"] = "".into();
    home.write_live(&blank);
    home.ok(&["switch", "ann"]);
    assert_eq!(home.token("own"), "rt-own-1");
    home.check();
}

#[test]
fn a_login_that_nobody_told_altctl_about_is_kept() {
    let home = Home::new(&ALL);
    home.server.with(|w| w.usage.extend(["ann", "bob"].map(|n| (n.to_string(), (0.0, 20.0)))));
    assert!(home.ok(&["run", "--once"]).contains("active own: would stay"));
    // /login in Claude Code replaces the active login, whose newest token was only in this file.
    home.server.with(|w| w.generation.insert("eve".into(), 1));
    home.write_live(&login("eve", 1, 300));
    let config = fs::read_to_string(home.dir.join(".claude.json")).unwrap();
    let active = Home::json(&home.dir.join(".claude.json"))["oauthAccount"].to_string();
    fs::write(home.dir.join(".claude.json"), config.replace(&active, &account("eve").to_string())).unwrap();
    home.ok(&["switch", "ann"]);
    assert_eq!(home.active(), "ann");
    home.check();
    home.ok(&["switch", "eve"]);
    home.check();
}

#[test]
fn a_file_that_it_does_not_understand_stays_as_it_is() {
    for text in ["", "{", "[]", r#"{"claudeAiOauth":"sealed:abc"}"#, r#"{"claudeAiOauth":{"accessToken":"a","refreshToken":"b"}}"#] {
        let home = Home::new(&ALL);
        fs::write(home.live(), text).unwrap();
        home.fails(&["switch", "ann"]);
        home.fails(&["run", "--once"]);
        assert_eq!(fs::read_to_string(home.live()).unwrap(), text);
    }
    let home = Home::new(&ALL);
    fs::write(home.dir.join(".claude.json"), "{ broken").unwrap();
    let live = fs::read(home.live()).unwrap();
    home.fails(&["switch", "ann"]);
    assert_eq!((fs::read(home.live()).unwrap(), fs::read_to_string(home.dir.join(".claude.json")).unwrap()), (live, "{ broken".into()));
}

#[test]
fn nobody_signed_in_yet() {
    let home = Home::new(&ALL);
    fs::remove_file(home.live()).unwrap();
    home.ok(&["switch", "ann"]);
    assert_eq!(home.active(), "ann");
}

#[test]
fn an_idle_login_is_renewed_once_before_it_is_used() {
    let home = Home::new(&ALL);
    home.write_stored("ann", &login("ann", 1, 9));
    home.ok(&["switch", "ann"]);
    assert_eq!((home.server.with(|w| w.renewals), home.token("ann").as_str()), (1, "rt-ann-2"));
    let left = Home::json(&home.live())["claudeAiOauth"]["expiresAt"].as_i64().unwrap() - jiff::Timestamp::now().as_millisecond();
    assert!((28_700_000..=28_800_000).contains(&left), "{left}");
    home.check();
}

#[test]
fn the_active_login_is_never_renewed() {
    let home = Home::new(&ALL);
    home.write_live(&login("own", 1, -60));
    home.ok(&["run", "--once"]);
    home.server.with(|w| assert_eq!((w.renewals, w.generation["own"]), (0, 1)));
}

#[test]
fn trouble_during_a_renewal() {
    // The server is busy: the old token still works later.
    let home = Home::new(&["own", "ann"]);
    home.write_stored("ann", &login("ann", 1, -5));
    home.server.with(|w| w.fault = Fault::Busy);
    assert!(home.fails(&["switch", "ann"]).contains("HTTP 503"));
    home.server.with(|w| w.fault = Fault::Rejected);
    assert!(home.fails(&["switch", "ann"]).contains("HTTP 400"));
    home.check();
    home.server.with(|w| w.fault = Fault::None);
    home.ok(&["switch", "ann"]);
    home.check();

    // The reply got lost: the next try learns that the login is dead, and there is no third one.
    for lose in [true, false] {
        let home = Home::new(&["own", "ann"]);
        home.write_stored("ann", &login("ann", 1, -5));
        if lose {
            home.server.with(|w| w.fault = Fault::LostReply);
            home.fails(&["switch", "ann"]);
            home.server.with(|w| w.fault = Fault::None);
        } else {
            let out = home.command(&["switch", "ann"]).env("ALTCTL_ABORT_AT", "renewed").output().unwrap();
            assert_eq!(out.status.signal(), Some(6));
        }
        assert!(home.fails(&["switch", "ann"]).contains("the login has ended, sign in again"));
        assert!(home.fails(&["switch", "ann"]).contains("altctl login claude"));
        assert_eq!(home.server.with(|w| w.reused.len()), 1);
        assert_eq!(home.active(), "own");
        assert!(home.ok(&["status"]).contains("login ended"));
    }
}

#[test]
fn a_round_follows_the_rules() {
    let home = Home::new(&ALL);
    let usage = |rows: [(&str, f64, f64); 3]| {
        home.server.with(|w| w.usage = rows.into_iter().map(|(n, five, week)| (n.to_string(), (five, week))).collect());
        // As if the readings were old.
        let _ = fs::remove_file(home.dir.join(".local/state/altctl/claude/readings.json"));
        let _ = fs::remove_file(home.dir.join(".local/state/altctl/claude/state.json"));
        home.ok(&["run", "--once"])
    };
    // The week of ann resets first, then the one of bob.
    assert!(usage([("own", 0.0, 0.0), ("ann", 0.0, 0.0), ("bob", 0.0, 0.0)]).contains("moved from own to ann (its week resets sooner)"));
    assert!(usage([("own", 0.0, 0.0), ("ann", 0.0, 20.0), ("bob", 0.0, 0.0)]).contains("moved from ann to bob (active account is blocked)"));
    assert!(usage([("own", 97.0, 0.0), ("ann", 0.0, 20.0), ("bob", 97.0, 0.0)]).contains("moved from bob to own (all blocked, wait on fallback)"));
    assert!(usage([("own", 97.0, 0.0), ("ann", 0.0, 20.0), ("bob", 97.0, 0.0)]).contains("active own: would stay (all blocked, wait on fallback)"));
    // ann is the better one again, but the move to own was a moment ago.
    home.server.with(|w| w.usage.clear());
    fs::remove_file(home.dir.join(".local/state/altctl/claude/readings.json")).unwrap();
    home.server.with(|w| w.usage.insert("ann".into(), (0.0, 20.0)));
    assert!(home.ok(&["run", "--once"]).contains("moved from own to bob"));
    home.server.with(|w| w.usage.clear());
    fs::remove_file(home.dir.join(".local/state/altctl/claude/readings.json")).unwrap();
    assert!(home.ok(&["run", "--once"]).contains("active bob: would stay (waits after the last move)"));
    home.check();
}

#[test]
fn a_hold_lasts_until_the_account_is_used_up_or_the_release() {
    let home = Home::new(&ALL);
    let uses = |five: f64| {
        home.server.with(|w| w.usage.insert("bob".into(), (five, 20.0)));
        let _ = fs::remove_file(home.dir.join(".local/state/altctl/claude/readings.json"));
    };
    home.ok(&["switch", "bob"]);
    assert!(home.ok(&["run", "--once"]).contains("active bob: would stay (held by you)"));
    home.ok(&["release"]);
    assert!(home.ok(&["run", "--once"]).contains("active bob: would stay (waits after the last move)"));
    // At its cap the rules leave it, but the user may choose it.
    uses(98.0);
    assert!(home.ok(&["run", "--once"]).contains("moved from bob to ann"));
    assert!(home.ok(&["switch", "bob"]).contains("It is at its 7d cap already."));
    for _ in 0..2 {
        assert!(home.ok(&["run", "--once"]).contains("active bob: would stay (held by you)"));
    }
    uses(100.0);
    assert!(home.ok(&["run", "--once"]).contains("moved from bob to ann"));
    assert!(!fs::read_to_string(home.dir.join(".local/state/altctl/claude/state.json")).unwrap().contains("bob"));
}

#[test]
fn looking_changes_no_login() {
    let home = Home::new(&ALL);
    home.write_stored("ann", &login("ann", 1, -5));
    let files = || [home.live(), home.dir.join(".claude.json"), home.stored("ann"), home.stored("bob")].map(|f| fs::read(f).unwrap());
    let before = files();
    home.ok(&["status"]);
    home.ok(&["why"]);
    assert_eq!(files(), before);
    assert!(!home.stored("own").exists());
    assert_eq!(home.server.with(|w| w.renewals), 0);
}

#[test]
fn signing_in_leaves_the_active_account_alone() {
    let home = Home::new(&["own"]);
    let before = [home.live(), home.dir.join(".claude.json")].map(|f| fs::read(f).unwrap());
    home.server.with(|w| w.generation.insert("ann".into(), 5));
    home.fake_claude("ann", Some(&login("ann", 5, 480)));
    let out = home.command(&["login", "claude"]).env("ANTHROPIC_API_KEY", "x").output().unwrap();
    assert!(String::from_utf8_lossy(&out.stdout).contains("signed in: ann@example.com (Claude Code)\n"), "{out:?}");
    assert_eq!([home.live(), home.dir.join(".claude.json")].map(|f| fs::read(f).unwrap()), before);
    assert_eq!(fs::read_to_string(home.dir.join("mode")).unwrap(), "700\n");
    home.check();
    home.ok(&["switch", "ann"]);
    home.check();
    let left = || {
        fs::read_dir(home.dir.join(".local/state/altctl/claude")).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("login-"))
    };
    assert!(!left());

    // Cancelled.
    home.fake_claude("bob", None);
    assert!(home.fails(&["login", "claude"]).contains("nobody signed in"));
    assert!(!left());
    home.check();
}

#[test]
fn a_sign_in_needs_the_name_of_the_agent() {
    let home = Home::new(&["own"]);
    home.fake_claude("ann", Some(&login("ann", 1, 480)));
    for args in [&["login"][..], &["login", "ann"], &["login", "--claudeai"]] {
        let said = home.fails(args);
        assert!(["claude", "codex", "copilot", "agy"].iter().all(|a| said.contains(&format!("  altctl login {a}"))), "{said}");
    }
    assert!(!home.stored("ann").exists() && !home.dir.join("mode").exists(), "it started a sign-in");
}

#[test]
fn signing_in_again_revives_a_dead_account() {
    let home = Home::new(&["own", "ann"]);
    let mut dead = json!({ "login": login("ann", 0, -5), "account": account("ann"), "dead": true });
    fs::write(home.stored("ann"), dead.to_string()).unwrap();
    assert!(home.fails(&["switch", "ann"]).contains("sign in again"));
    home.fake_claude("ann", Some(&login("ann", 1, 480)));
    home.ok(&["login", "claude"]);
    home.ok(&["switch", "ann"]);
    home.check();
    dead["dead"] = false.into();

    // The active account: its new login goes live.
    home.server.with(|w| w.generation.insert("ann".into(), 7));
    home.fake_claude("ann", Some(&login("ann", 7, 480)));
    home.ok(&["login", "claude"]);
    assert_eq!(home.active(), "ann");
    home.check();
}

#[test]
fn an_interrupted_sign_in_is_finished_later() {
    for step in ["signed-in", "adopted"] {
        let home = Home::new(&["own"]);
        home.server.with(|w| w.generation.insert("ann".into(), 1));
        home.fake_claude("ann", Some(&login("ann", 1, 480)));
        let out = home.command(&["login", "claude"]).env("ALTCTL_ABORT_AT", step).output().unwrap();
        assert_eq!(out.status.signal(), Some(6));
        // The service finds it by itself.
        home.ok(&["run", "--once"]);
        assert_eq!(home.token("ann"), "rt-ann-1");
        assert_eq!(fs::read_dir(home.dir.join(".local/state/altctl/claude")).unwrap().flatten().filter(|e| e.path().is_dir()).count(), 0);
        home.ok(&["switch", "ann"]);
        home.check();
    }
}

#[test]
fn a_removed_account_is_gone_and_can_sign_in_again() {
    let home = Home::new(&ALL);
    home.ok(&["run", "--once"]);
    home.ok(&["switch", "own"]);
    let files = || [home.live(), home.dir.join(".claude.json"), home.stored("bob")].map(|f| fs::read(f).unwrap());
    let before = files();
    // A process died while it wrote this login.
    let half = home.dir.join(".local/share/altctl/claude/ann.team.json.tmp.altctl-4000000");
    fs::write(&half, "rt-ann").unwrap();
    // The user held it once, and then signed in to another account in Claude Code.
    let state = home.dir.join(".local/state/altctl/claude/state.json");
    fs::write(&state, r#"{"hold":"ann.team","last_switch":null}"#).unwrap();
    assert_eq!(home.ok(&["remove", "ANN"]), "removed: ann@example.com (Claude Code)\n");
    assert_eq!(files(), before);
    assert!(!home.stored("ann").exists() && !half.exists());
    assert!(!home.ok(&["status"]).contains("ann"));
    assert!(home.fails(&["remove", "ann"]).contains("no account"));
    home.server.with(|w| w.lost.insert("ann".into()));
    assert!(home.ok(&["run", "--once"]).contains("moved from own to bob"));
    assert!(!home.stored("ann").exists() && !fs::read_to_string(&state).unwrap().contains("ann"));
    home.check();

    home.server.with(|w| w.lost.clear());
    home.fake_claude("ann", Some(&login("ann", 1, 480)));
    home.ok(&["login", "claude"]);
    home.ok(&["switch", "ann"]);
    home.check();
}

#[test]
fn the_active_account_is_not_removed() {
    let home = Home::new(&ALL);
    home.ok(&["switch", "ann"]);
    let files = || [home.live(), home.dir.join(".claude.json"), home.stored("ann")].map(|f| fs::read(f).unwrap());
    let before = files();
    assert!(home.fails(&["remove", "ann"]).contains("ann@example.com is active"));
    assert_eq!(files(), before);
    home.check();
}

#[test]
fn an_interrupted_sign_in_does_not_bring_a_removed_account_back() {
    let home = Home::new(&["own"]);
    home.fake_claude("ann", Some(&login("ann", 1, 480)));
    let out = home.command(&["login", "claude"]).env("ALTCTL_ABORT_AT", "signed-in").output().unwrap();
    assert_eq!(out.status.signal(), Some(6));
    home.ok(&["remove", "ann"]);
    home.ok(&["run", "--once"]);
    assert!(!home.stored("ann").exists());
}

#[test]
fn one_email_in_two_organizations_is_told_apart_by_the_id() {
    let home = Home::new(&["own", "ann"]);
    let other = home.dir.join(".local/share/altctl/claude/ann.other.json");
    let mut second = login("ann", 1, 300);
    second["organizationUuid"] = "other".into();
    fs::write(&other, json!({ "login": second, "account": account("ann") }).to_string()).unwrap();
    for command in ["switch", "remove"] {
        let said = home.fails(&[command, "ann@example.com"]);
        assert!(said.contains("ann.team") && said.contains("ann.other"), "{said}");
    }
    home.ok(&["remove", "ann.other"]);
    assert!(!other.exists() && home.stored("ann").exists());
    home.ok(&["switch", "ann"]);
    home.check();
}

#[test]
fn the_record_does_not_grow_without_end() {
    let home = Home::new(&ALL);
    let file = home.dir.join(".local/state/altctl/claude/run.jsonl");
    fs::write(&file, vec![b'x'; 5 << 20]).unwrap();
    home.ok(&["run", "--once"]);
    assert!(fs::metadata(&file).unwrap().len() < 100_000);
    assert_eq!(fs::metadata(file.with_extension("jsonl.old")).unwrap().len(), 5 << 20);
}

#[test]
fn a_sign_in_opens_no_browser_by_itself() {
    let home = Home::new(&["own"]);
    home.fake_claude("ann", Some(&login("ann", 1, 480)));
    home.command(&["login", "claude"]).env("BROWSER", "firefox").output().unwrap();
    assert_eq!(fs::read_to_string(home.dir.join("browser")).unwrap(), "true\n");
}

#[test]
fn an_account_that_cannot_be_renewed_does_not_keep_the_blocked_one_in_use() {
    let home = Home::new(&ALL);
    home.ok(&["switch", "bob"]);
    home.ok(&["release"]);
    home.ok(&["run", "--once"]);
    // bob reaches its cap. ann would be next, but its token ends soon and the server does not renew it.
    let file = home.dir.join(".local/state/altctl/claude/readings.json");
    let mut readings = Home::json(&file);
    readings["bob.team"]["spans"][1]["used"] = 20.0.into();
    fs::write(&file, readings.to_string()).unwrap();
    home.write_stored("ann", &login("ann", 1, 5));
    home.server.with(|w| w.fault = Fault::Busy);
    let asked = || home.server.with(|w| w.refused);
    assert!(home.ok(&["run", "--once"]).contains("moved from bob to own"));
    assert_eq!((home.active().as_str(), asked()), ("own", 1));
    // It does not ask again every minute, also when no cooldown keeps it from trying.
    fs::remove_file(home.dir.join(".local/state/altctl/claude/state.json")).unwrap();
    home.ok(&["run", "--once"]);
    assert_eq!(asked(), 1);
    home.check();
}

#[test]
fn an_almost_empty_account_is_left_when_its_usage_cannot_be_read() {
    let home = Home::new(&ALL);
    let config = home.dir.join(".config/altctl/config.toml");
    let ann = "email = \"ann@example.com\"\n";
    fs::write(&config, fs::read_to_string(&config).unwrap().replace(ann, &format!("{ann}weekly = 100\n"))).unwrap();
    home.server.with(|w| w.usage.insert("ann".into(), (0.0, 98.0)));
    home.ok(&["switch", "ann"]);
    home.ok(&["release"]);
    assert!(home.ok(&["run", "--once"]).contains("active ann: would stay (best account now)"));
    let file = home.dir.join(".local/state/altctl/claude/readings.json");
    let mut readings = Home::json(&file);
    readings["ann.team"]["failures"] = 1.into();
    readings["ann.team"]["retry_at"] = (jiff::Timestamp::now() + jiff::SignedDuration::from_mins(5)).to_string().into();
    fs::write(&file, readings.to_string()).unwrap();
    assert!(home.ok(&["run", "--once"]).contains("moved from ann to bob (active account is almost used up)"));
    home.check();
}

#[test]
fn the_end_of_a_login_is_shown() {
    let home = Home::new(&ALL);
    let ends = |days: i64| {
        let mut l = login("ann", 1, 300);
        l["refreshTokenExpiresAt"] = (jiff::Timestamp::now().as_millisecond() + days * 86_400_000 + 60_000).into();
        home.write_stored("ann", &l);
        home.ok(&["status"])
    };
    assert!(ends(28).contains(" login 28d\n"));
    let soon = ends(2);
    assert_eq!(soon.matches(" login 2d\n").count(), 1, "{soon}");
    assert!(soon.lines().all(|l| l.chars().count() <= 40), "{soon}");
}

/// Runs a command line in a terminal of its own. `keys` arrive after this many milliseconds.
fn in_a_terminal(home: &Home, line: &str, keys: &[(u64, &str)]) -> String {
    use std::io::{Read, Write};
    use std::process::Stdio;
    let mut c = home.command(&[]);
    let mut terminal = std::process::Command::new("script");
    terminal
        .args(["-qfec", line, "/dev/null"])
        .env_clear()
        .envs(c.env("SHELL", "/bin/sh").env("TERM", "xterm-256color").get_envs().filter_map(|(k, v)| Some((k, v?))));
    let mut child = terminal.env("ALTCTL", env!("CARGO_BIN_EXE_altctl")).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut input = child.stdin.take().unwrap();
    for (after, key) in keys {
        thread::sleep(Duration::from_millis(*after));
        input.write_all(key.as_bytes()).unwrap();
        input.flush().unwrap();
    }
    let mut seen = String::new();
    child.stdout.take().unwrap().read_to_string(&mut seen).unwrap();
    child.wait().unwrap();
    seen
}

#[test]
fn watch_spends_a_reset_and_changes_the_settings() {
    let home = Home::new(&ALL);
    home.server.with(|w| w.grants = vec![("ann".into(), "fable-1".into(), 1), ("own".into(), "full-1".into(), 1)]);
    home.ok(&["run", "--once"]);
    home.ok(&["switch", "own"]);
    let config = home.dir.join(".config/altctl/config.toml");
    let before = fs::read_to_string(&config).unwrap();
    let line = "stty cols 75 rows 40; \"$ALTCTL\" watch";
    // own has the first button and ann the second one: choose it, press it, choose "Use the reset", press it.
    let keys = [(1200, "\x1b[B"), (100, "\t"), (100, "\r"), (900, "\x1b[C"), (100, "\r"), (1200, "q")];
    let seen = in_a_terminal(&home, line, &keys);
    assert!(seen.contains("Use the Fable reset of ann?") && seen.contains("Fable is at 43% now."), "{seen}");
    assert!(seen.contains("used: Fable reset of ann@example.com"), "{seen}");
    assert_eq!(home.server.with(|w| w.claims.iter().map(|c| c.1.clone()).collect::<Vec<_>>()), ["ann"]);
    assert_eq!(fs::read_to_string(&config).unwrap(), before);

    // A finger on the row of own in the settings. ann has no button there: its cap is always 20%. Every line starts with the place where it goes.
    let shown = in_a_terminal(&home, line, &[(1200, "s"), (300, "q"), (200, "q")]);
    let lines: Vec<&str> = shown.split_once("Auto full reset").unwrap().1.split(";1H").collect();
    let row = lines[lines.iter().position(|l| l.contains("own")).unwrap() - 1].rsplit_once('[').unwrap().1;
    let press = format!("\x1b[<0;5;{row}M\x1b[<0;5;{row}m");
    let seen = in_a_terminal(&home, line, &[(1200, "s"), (300, &press), (500, "q"), (200, "q")]);
    let after = fs::read_to_string(&config).unwrap();
    assert_eq!(after, before.replacen("97\nweekly = 100\n", "97\nweekly = 100\nredeem = false\n", 1), "{seen}");
    assert!(seen.contains("7d cap is 20%"));
    // The mouse belongs to the terminal again.
    let (_, end) = seen.rsplit_once("\x1b[?1049l").unwrap();
    assert!(seen.contains("\x1b[?1000h") && seen.contains("\x1b[?1000l") && !end.contains("\x1b[?1000h"));
    home.check();
}

#[test]
fn watch_follows_the_window_and_gives_the_terminal_back() {
    let home = Home::new(&ALL);
    let line = "stty cols 100 rows 20; (sleep 1; stty cols 50 < /dev/tty) & \"$ALTCTL\" watch; echo \"ended $?\"; stty -a";
    let seen = in_a_terminal(&home, line, &[(2200, "r"), (300, "q")]);
    let (before, screen) = seen.split_once("\x1b[?1049h").expect("no screen of its own");
    let (screen, after) = screen.rsplit_once("\x1b[?1049l").expect("the old screen did not come back");
    assert!(before.is_empty() && screen.contains("\x1b[?25l") && screen.contains("\x1b[?25h"));
    // The free part of a bar that nobody used yet.
    let bar = |n: usize| format!("m{}\x1b[0m", "━".repeat(n));
    let (wide, narrow) = (screen.find(&bar(76)).expect("not 100 wide"), screen.find(&bar(26)).expect("it did not follow the window"));
    assert!(wide < narrow && ALL.iter().all(|n| screen.contains(n)));
    assert!(after.contains("ended 0") && after.contains(" icanon") && after.contains(" echo "), "{after}");
}

#[test]
fn watch_ends_with_ctrl_c_and_needs_a_terminal() {
    let home = Home::new(&ALL);
    let seen = in_a_terminal(&home, "\"$ALTCTL\" watch; echo \"ended $?\"", &[(700, "\x03")]);
    assert!(seen.trim_end().ends_with("ended 0"), "{seen:?}");
    assert!(home.fails(&["watch"]).contains("needs a terminal"));
}

/// Version 0.13 kept the readings in another shape. They were taken for accounts without limits, and the round moved.
#[test]
fn readings_of_an_older_version_are_read_again() {
    let home = Home::new(&ALL);
    home.ok(&["switch", "ann"]);
    home.ok(&["release"]);
    let window =
        |used: f64, hours: i64| json!({ "used": used, "resets_at": (jiff::Timestamp::now() + jiff::SignedDuration::from_hours(hours)).to_string() });
    let old = json!({ "read_at": jiff::Timestamp::now().to_string(), "five_hour": window(1.0, 4), "weekly": window(2.0, 48), "retry_at": null, "failures": 0 });
    let file = home.dir.join(".local/state/altctl/claude/readings.json");
    fs::write(&file, json!({ "own.team": old, "ann.team": old, "bob.team": old }).to_string()).unwrap();
    assert!(home.ok(&["run", "--once"]).contains("active ann: would stay"));
    assert_eq!(Home::json(&file)["ann.team"]["spans"][0]["minutes"], 300);
    home.check();
}

/// Version 0.13 kept them one directory higher.
#[test]
fn the_notes_of_an_older_version_move_along() {
    let home = Home::new(&ALL);
    let (old, new) = (home.dir.join(".local/state/altctl"), home.dir.join(".local/state/altctl/claude"));
    let _ = fs::remove_dir_all(&new);
    fs::create_dir_all(old.join("login-999999999")).unwrap();
    let claim = json!({ "request_id": "r1", "tries": 1, "result": null });
    fs::write(old.join("state.json"), json!({ "hold": "bob.team", "last_switch": null }).to_string()).unwrap();
    fs::write(old.join("grants.json"), json!({ "seen": {}, "claims": { "own.team/g1": claim } }).to_string()).unwrap();
    fs::write(old.join("readings.json"), "{}").unwrap();
    let said = home.ok(&["run", "--once"]);
    assert!(said.contains("moved from own to bob (held by you)"), "{said}");
    assert_eq!(Home::json(&new.join("grants.json"))["claims"]["own.team/g1"]["request_id"], "r1");
    assert!(["state.json", "grants.json", "login-999999999"].iter().all(|n| !old.join(n).exists()));
    // What is there already is newer.
    fs::write(old.join("state.json"), json!({ "hold": "ann.team", "last_switch": null }).to_string()).unwrap();
    assert!(home.ok(&["run", "--once"]).contains("active bob: would stay (held by you)"));
    home.check();
}
