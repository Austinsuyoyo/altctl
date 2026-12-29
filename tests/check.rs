//! After an update of Claude Code: first the check, then the next switch.

mod common;

use common::{Home, account, login};
use std::fs;
use std::process::Output;

/// A stand-in for the lab that ends with this exit code. It counts its runs.
fn lab(home: &Home, code: i32) {
    fs::write(
        home.dir.join("lab.sh"),
        format!("echo run >> \"$HOME/runs\"\necho \"it said $PATH\"\n[ -x \"$ALTCTL_BIN\" ] || exit 9\nexit {code}\n"),
    )
    .unwrap();
}

fn run(home: &Home, args: &[&str]) -> Output {
    home.command(args).env("ALTCTL_TEST_LAB", home.dir.join("lab.sh")).output().unwrap()
}

fn said(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr)
}

fn runs(home: &Home) -> usize {
    fs::read_to_string(home.dir.join("runs")).map_or(0, |t| t.lines().count())
}

/// Claude Code updated itself to 10.0.0. ann would be the next account.
fn updated(code: i32) -> Home {
    let home = Home::new(&["own", "ann"]);
    home.install_claude("10.0.0");
    lab(&home, code);
    home
}

#[test]
fn a_version_that_passes_is_checked_once() {
    let home = updated(0);
    let first = said(&run(&home, &["run", "--once"]));
    assert!(first.contains("checked Claude Code 10.0.0: Passed") && first.contains("moved from own to ann"), "{first}");
    assert!(!said(&run(&home, &["run", "--once"])).contains("checked"));
    assert_eq!(runs(&home), 1);
    home.install_claude("10.0.1");
    run(&home, &["run", "--once"]);
    assert_eq!(runs(&home), 2);
    home.check();
}

#[test]
fn a_version_that_fails_stops_the_switches_and_nothing_else() {
    let home = updated(1);
    home.write_stored("ann", &login("ann", 1, 5));
    let files = || [home.live(), home.dir.join(".claude.json")].map(|f| fs::read(f).unwrap());
    let before = files();
    let first = said(&run(&home, &["run", "--once"]));
    assert!(first.contains("Failed") && first.contains("it said") && first.contains("would move to ann") && first.contains("no switches"), "{first}");
    assert_eq!(files(), before);
    assert_eq!(home.server.with(|w| w.renewals), 1, "the login of ann stays alive");
    let shown = said(&run(&home, &["status"]));
    let words = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(words.contains("Claude Code 10.0.0 works differently"), "{shown}");
    assert!(said(&run(&home, &["switch", "ann"])).contains("no switches"));
    assert_eq!((files(), runs(&home)), (before, 1));

    // The next version is as it was.
    home.install_claude("10.0.1");
    lab(&home, 0);
    assert!(said(&run(&home, &["run", "--once"])).contains("moved from own to ann"));
    home.check();
}

#[test]
fn it_repairs_nothing_in_the_files_of_a_failed_version() {
    let home = updated(1);
    run(&home, &["run", "--once"]);
    let file = home.dir.join(".claude.json");
    let wrong = fs::read_to_string(&file).unwrap().replace(&account("own").to_string(), &account("ann").to_string());
    fs::write(&file, &wrong).unwrap();
    run(&home, &["run", "--once"]);
    assert_eq!(fs::read_to_string(&file).unwrap(), wrong);
    assert!(run(&home, &["check", "claude", "--accept"]).status.success());
    home.server.with(|w| w.usage.insert("ann".into(), (0.0, 20.0)));
    let _ = fs::remove_file(home.dir.join(".local/state/altctl/claude/readings.json"));
    run(&home, &["run", "--once"]);
    home.check();
}

#[test]
fn the_user_can_check_again_and_can_overrule_it() {
    let home = updated(1);
    assert!(!run(&home, &["check"]).status.success());
    assert!(!run(&home, &["switch", "ann"]).status.success());
    assert!(run(&home, &["check", "claude", "--accept"]).status.success());
    assert!(run(&home, &["switch", "ann"]).status.success());
    // Only for this version.
    home.install_claude("10.0.1");
    assert!(!run(&home, &["switch", "own"]).status.success());
    lab(&home, 0);
    assert!(run(&home, &["check"]).status.success());
    assert!(run(&home, &["switch", "own"]).status.success());
    home.check();
}

#[test]
fn a_computer_without_the_tools_goes_on_and_says_so() {
    // 127: there is not even Python.
    for code in [3, 127] {
        without_the_tools(code);
    }
}

fn without_the_tools(code: i32) {
    let home = updated(code);
    let first = said(&run(&home, &["run", "--once"]));
    assert!(first.contains("NotPossible") && first.contains("moved from own to ann"), "{first}");
    assert_eq!(runs(&home), 1);
}

#[test]
fn a_switch_by_hand_waits_for_the_check() {
    let home = updated(0);
    assert!(run(&home, &["switch", "ann"]).status.success());
    assert_eq!(runs(&home), 1);
    // The programs of the user come first, as in a terminal.
    assert!(
        Home::json(&home.dir.join(".local/state/altctl/claude/checked.json"))["said"]
            .as_str()
            .unwrap()
            .contains(&format!("it said {}/.local/bin:", home.dir.display()))
    );
}
