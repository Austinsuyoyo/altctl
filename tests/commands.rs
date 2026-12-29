//! What altctl says when a word is missing or wrong: always which one, and what to write instead.

mod common;

use common::{Home, login};
use serde_json::json;
use std::fs;

/// Three accounts of Claude Code and two of Codex; ann has both.
fn home() -> Home {
    let home = Home::new(&["own", "ann", "bob"]);
    let codex = |name: &str| {
        let about = json!({ "chatgpt_user_id": name, "chatgpt_account_id": "ws" });
        let claims = json!({ "email": format!("{name}@example.com"), "https://api.openai.com/auth": about, "exp": 4_000_000_000_i64 });
        let token = format!("e30.{}.x", base64::Engine::encode(&base64::prelude::BASE64_URL_SAFE_NO_PAD, claims.to_string()));
        json!({ "auth_mode": "chatgpt", "tokens": { "id_token": token, "access_token": token, "refresh_token": "r", "account_id": "ws" } })
    };
    for folder in [".codex", ".local/share/altctl/codex"] {
        fs::create_dir_all(home.dir.join(folder)).unwrap();
    }
    fs::write(home.dir.join(".codex/auth.json"), codex("cat").to_string()).unwrap();
    fs::write(home.dir.join(".local/share/altctl/codex/ann.ws.json"), json!({ "login": codex("ann") }).to_string()).unwrap();
    home
}

const ALL: &str = "
  altctl switch claude own   active
  altctl switch claude ann
  altctl switch claude bob
  altctl switch codex cat    active
  altctl switch codex ann
";

#[test]
fn a_missing_or_wrong_account_is_answered_with_the_ones_that_there_are() {
    let home = home();
    let said = |args: &[&str]| home.fails(args).strip_prefix("altctl: ").unwrap().to_string();
    assert_eq!(said(&["switch"]), format!("switch to which account?{ALL}"));
    assert_eq!(said(&["switch", "eve"]), format!("there is no account \"eve\". Switch to which account?{ALL}"));
    assert_eq!(said(&["switch", "other", "ann"]), format!("there is no agent \"other\". Switch to which account?{ALL}"));
    let codex = "\n  altctl switch codex cat   active\n  altctl switch codex ann\n";
    assert_eq!(said(&["switch", "codex"]), format!("switch to which account?{codex}"));
    assert_eq!(said(&["switch", "codex", "own"]), format!("there is no account \"own\". Switch to which account?{codex}"));
    assert_eq!(said(&["switch", "copilot"]), "Copilot CLI has no account yet: altctl login copilot\n");
    assert_eq!(said(&["switch", "codex", "ann", "bob"]), "switch takes an agent and a name, not also \"bob\"\n");
    // The one in use cannot be removed, so it is no answer.
    let left = "\n  altctl remove claude ann\n  altctl remove claude bob\n  altctl remove codex ann\n";
    assert_eq!(said(&["remove"]), format!("remove which account?{left}"));
    assert_eq!(said(&["remove", "own"]), "own@example.com is active. First use another one: altctl switch claude <name>\n");
    assert_eq!(home.active(), "own");
}

#[test]
fn a_name_needs_an_agent_only_when_two_have_it() {
    let home = home();
    let ann = "altctl: \"ann\" is more than one account. Which one?\n  altctl switch claude ann\n  altctl switch codex ann\n";
    assert_eq!(home.fails(&["switch", "ann"]), ann);
    assert_eq!(home.fails(&["switch", "ANN@example.com"]), ann.replace("\"ann\"", "\"ANN@example.com\""));
    assert_eq!(home.ok(&["switch", "bob"]), "active and held: bob@example.com (Claude Code)\nuntil it is used up, or: altctl release claude\n");
    assert_eq!(home.ok(&["switch", "codex", "ann"]), "active and held: ann@example.com (Codex)\nuntil it is used up, or: altctl release codex\n");
    assert_eq!(home.active(), "bob");
    assert_eq!(home.ok(&["remove", "claude", "ann"]), "removed: ann@example.com (Claude Code)\n");
}

#[test]
fn a_release_never_guesses() {
    let home = home();
    assert_eq!(home.ok(&["release"]), "no account is held: the rules choose already\n");
    home.ok(&["switch", "bob"]);
    home.ok(&["switch", "cat"]);
    let which = "altctl: end the hold of which agent?\n  altctl release claude   holds bob\n  altctl release codex    holds cat\n";
    assert_eq!(home.fails(&["release"]), which);
    assert_eq!(home.ok(&["release", "codex"]), "cat is not held any more:\nthe rules choose again (Codex)\n");
    assert_eq!(home.ok(&["release"]), "bob is not held any more:\nthe rules choose again (Claude Code)\n");
    assert!(
        home.fails(&["release", "bob"]).starts_with("altctl: there is no agent \"bob\". End the hold of which agent?\n  altctl release claude\n")
    );
}

#[test]
fn a_login_that_ended_is_marked() {
    let home = Home::new(&["own", "ann"]);
    fs::write(home.stored("ann"), json!({ "login": login("ann", 1, 300), "account": common::account("ann"), "dead": true }).to_string()).unwrap();
    assert!(home.fails(&["switch"]).contains("  altctl switch claude ann   sign in again\n"));
    assert!(home.fails(&["switch", "ann"]).contains("ann@example.com: sign in again: altctl login claude"));
}

#[test]
fn every_command_says_what_it_takes() {
    let home = home();
    for (args, words) in [
        (&["login"][..], "sign in to which agent?\n  altctl login claude\n  altctl login codex\n  altctl login copilot\n  altctl login agy\n"),
        (&["login", "ann"], "there is no agent \"ann\". Sign in to which agent?\n  altctl login claude\n"),
        (&["login", "claude", "--x"], "altctl login claude takes nothing more, not \"--x\""),
        (&["login", "codex", "--x"], "altctl login codex takes --device-auth, not \"--x\""),
        (&["status", "x"], "status takes nothing more, not \"x\""),
        (&["run", "--x"], "run takes --dry-run or nothing, not \"--x\""),
        (&["check", "x"], "there is no agent \"x\". Try out which agent?"),
        (&["check", "claude", "x"], "check takes an agent and --accept, not \"x\""),
        (&["check", "copilot"], "nothing to try out for Copilot CLI"),
        (&["check", "--accept"], "accept the installed version of which agent?\n  altctl check claude --accept\n"),
        (&["nonsense"], "there is no command \"nonsense\". All of them: altctl --help"),
    ] {
        let said = home.fails(args);
        assert!(said.starts_with(&format!("altctl: {words}")), "{args:?}: {said}");
        assert!(!said.contains("unknown") && !said.contains("Err("), "{args:?}: {said}");
    }
    let help = home.ok(&["--help"]);
    for args in [&[][..], &["-h"], &["help", "switch"], &["switch", "--help"], &["login", "codex", "-h"]] {
        assert_eq!(home.ok(args), help, "{args:?}");
    }
    assert!(help.lines().all(|l| l.chars().count() <= 48), "{help}");
}

/// With a second account the caps of the defaults begin to count, also for an account of the user.
#[test]
fn a_sign_in_says_which_accounts_have_no_entry() {
    let home = Home::new(&["own"]);
    home.fake_claude("eve", Some(&login("eve", 1, 480)));
    let said = home.ok(&["login", "claude"]);
    let hint =
        format!("have an entry with platform = \"claude\" in\n{}:\n  eve@example.com\n", home.dir.join(".config/altctl/config.toml").display());
    assert!(said.contains("signed in: eve@example.com (Claude Code)\n") && said.ends_with(&hint), "{said}");
    // What is wrong comes before what to do.
    assert!(!String::from_utf8(home.run(&["login", "claude", "--x"]).stdout).unwrap().contains("Open the link"));
}
