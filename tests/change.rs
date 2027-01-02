//! `altctl set`, `revert` and `undo`: what they write, what they leave alone, and that nobody overwrites an edit that
//! they did not see.

mod common;

use altctl::config::Config;
use altctl::edit::{Change, with_change};
use common::{CONFIG, Home};
use jiff::{SignedDuration, Timestamp};
use proptest::prelude::*;
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

const EXAMPLE: &str = include_str!("../config.example.toml");
const ALL: [&str; 3] = ["own", "ann", "bob"];

fn change(text: &str) -> Change {
    Change::parse(text.as_bytes()).unwrap()
}

fn edited(old: &str, email: &str, wanted: &str) -> String {
    with_change(old, "claude", email, &change(wanted)).unwrap()
}

/// Every way to write steps, and a comment at every place where one can stand.
const COMMENTS: &str = r#"# top
timezone = "Asia/Taipei"
[work]
days = []
start = "09:00"
end = "18:00"
[default]
five_hour = 97 # five
five_hour_work = 40
weekly = 20

# who waits
[[accounts]]
email = "own@example.com"
fallback = true # mine

[[accounts]] # lent
email = "ann@example.com"
steps = [ # the week
  { from = "reset", weekly = 30 }, # slowly
  # the middle
  { from = "wed", weekly = 45 }, # half
  # the end
  { from = "fri 18:00", five_hour_work = 97, weekly = 90 } # most of it
  # no more
]
# below ann
five_hour = 90

[[accounts]]
email = "bob@example.com"
# tables
[[accounts.steps]] # one
from = "tue" # day
weekly = 50
# above two
[[accounts.steps]]
from = "-1d"
weekly = 100

# last
[[accounts]]
email = "cat@example.com"
auto = false
"#;

#[test]
fn a_change_touches_only_its_own_words() {
    let replaced = |pairs: &[(&str, &str)]| {
        pairs.iter().fold(COMMENTS.to_string(), |text, (from, to)| {
            assert_eq!(text.matches(from).count(), 1, "{from}");
            text.replace(from, to)
        })
    };
    let steps = |from: &str, weekly: u8| {
        format!(r#"{{"steps":[{{"from":"{from}","weekly":{weekly}}},{{"from":"fri 18:00","five_hour_work":97,"weekly":90}}]}}"#)
    };
    for (email, wanted, expected) in [
        // The cap from the reset on stays where the user wrote it.
        ("ann@example.com", r#"{"weekly":35}"#.to_string(), replaced(&[("weekly = 30", "weekly = 35")])),
        (
            "ANN@example.com",
            r#"{"five_hour":80.5,"five_hour_work":50}"#.into(),
            replaced(&[("five_hour = 90\n", "five_hour = 80.5\nfive_hour_work = 50\n")]),
        ),
        ("ann@example.com", steps("wed", 50), replaced(&[("weekly = 45", "weekly = 50")])),
        // A step that moves takes its comments along.
        ("ann@example.com", steps("thu 09:00", 45), replaced(&[("\"wed\"", "\"thu 09:00\"")])),
        // One that goes takes its own ones away, and not those of the others.
        (
            "ann@example.com",
            r#"{"steps":[{"from":"fri 18:00","five_hour_work":97,"weekly":90}]}"#.into(),
            replaced(&[("  # the middle\n  { from = \"wed\", weekly = 45 }, # half\n", "")]),
        ),
        (
            "ann@example.com",
            r#"{"steps":[{"from":"wed","weekly":45},{"from":"thu","five_hour":50},{"from":"fri 18:00","five_hour_work":97,"weekly":90}]}"#.into(),
            replaced(&[("# half\n", "# half\n  { from = \"thu\", five_hour = 50 },\n")]),
        ),
        (
            "ann@example.com",
            r#"{"steps":[{"from":"wed","weekly":45},{"from":"fri 18:00","weekly":90}]}"#.into(),
            replaced(&[("five_hour_work = 97, weekly = 90", "weekly = 90")]),
        ),
        // Tables.
        (
            "bob@example.com",
            r#"{"steps":[{"from":"tue 12:00","weekly":55},{"from":"-1d","weekly":100}]}"#.into(),
            replaced(&[("from = \"tue\" # day\nweekly = 50", "from = \"tue 12:00\" # day\nweekly = 55")]),
        ),
        (
            "bob@example.com",
            r#"{"steps":[{"from":"-1d","weekly":100}]}"#.into(),
            replaced(&[("# tables\n[[accounts.steps]] # one\nfrom = \"tue\" # day\nweekly = 50\n", "")]),
        ),
        (
            "bob@example.com",
            r#"{"steps":[{"from":"tue","weekly":50},{"from":"-1d","weekly":100},{"from":"-0d","weekly":90}]}"#.into(),
            replaced(&[("from = \"-1d\"\nweekly = 100\n", "from = \"-1d\"\nweekly = 100\n\n[[accounts.steps]]\nfrom = \"-0d\"\nweekly = 90\n")]),
        ),
        // The role moves, and nobody else loses anything.
        (
            "ann@example.com",
            r#"{"fallback":true}"#.into(),
            replaced(&[("fallback = true # mine", "fallback = false # mine"), ("five_hour = 90\n", "five_hour = 90\nfallback = true\n")]),
        ),
        (
            "cat@example.com",
            r#"{"fallback":true,"auto":true}"#.into(),
            replaced(&[("fallback = true # mine", "fallback = false # mine"), ("auto = false\n", "auto = true\nfallback = true\n")]),
        ),
        // What is so already is not written.
        ("ann@example.com", steps("wed", 45), COMMENTS.into()),
        ("own@example.com", r#"{"fallback":true,"auto":true}"#.into(), COMMENTS.into()),
        // An account with only the defaults.
        ("new@example.com", r#"{"weekly":60}"#.into(), format!("{COMMENTS}\n[[accounts]]\nemail = \"new@example.com\"\nweekly = 60\n")),
    ] {
        assert_eq!(edited(COMMENTS, email, &wanted), expected, "{email} {wanted}");
    }
    // A line of its own for each step, unless the user wrote them in one.
    let one = edited(EXAMPLE, "work@example.com", r#"{"steps":[{"from":"tue","weekly":95}]}"#);
    assert_eq!(one, EXAMPLE.replace("steps = []  #", "steps = [{ from = \"tue\", weekly = 95 }]  #"));
    let two = edited(&one, "work@example.com", r#"{"steps":[{"from":"tue","weekly":95},{"from":"thu","weekly":99}]}"#);
    assert_eq!(two, one.replace("weekly = 95 }]", "weekly = 95 }, { from = \"thu\", weekly = 99 }]"));
    assert_eq!(edited(&two, "work@example.com", r#"{"steps":[]}"#), EXAMPLE);
    let new = edited(EXAMPLE, "work@example.com", r#"{"steps":[{"from":"tue","weekly":95},{"from":"thu","weekly":99}]}"#);
    assert!(
        new.contains("steps = [\n  { from = \"tue\", weekly = 95 },\n  { from = \"thu\", weekly = 99 },\n]  # the same caps all week\n"),
        "{new}"
    );
}

/// The entry of an account does not stand above such a step, and with steps of its own it would lose the other caps in it.
#[test]
fn a_step_from_the_reset_in_the_defaults_does_not_hide_a_change() {
    let old = CONFIG
        .replace("weekly = 20\nsteps = [", "steps = [{ from = \"reset\", five_hour = 80, weekly = 25 }, ")
        .replace("five_hour = 97\nfive", "weekly = 20\nfive_hour = 97\nfive");
    let old =
        old.replace("weekly = 20\nfive_hour = 97\n", "five_hour = 97\n").replace("[[accounts]]\nemail = \"own", "#\n[[accounts]]\nemail = \"own");
    // `weekly` beside the steps and in one from "reset" is a mistake, so [default] cannot have both.
    assert!(Config::parse(&old).is_err());
    let old = CONFIG.replace("steps = [{ from = \"-1d\", five_hour_work = 97, weekly = 100 }]", "steps = [{ from = \"-1d\", weekly = 100 }]");
    for (email, wanted) in [("new@example.com", r#"{"weekly":60}"#), ("new@example.com", r#"{"steps":[{"from":"tue","weekly":95}]}"#)] {
        let new = edited(&old, email, wanted);
        let (before, after) = (Config::parse(&old).unwrap().written("claude", email), Config::parse(&new).unwrap().written("claude", email));
        let (caps, steps) = change(wanted).after(before.caps, &before.steps);
        assert_eq!((after.caps, after.steps), (caps, steps));
    }
}

#[test]
fn a_change_with_a_mistake_is_refused() {
    for (wanted, words) in [
        ("", "EOF"),
        ("[]", "nothing to change"),
        ("{}", "nothing to change"),
        (r#"{"wekly":1}"#, "unknown field `wekly`"),
        (r#"{"redeem":true}"#, "unknown field `redeem`"),
        (r#"{"weekly":null}"#, "invalid type: null"),
        (r#"{"weekly":"80"}"#, "invalid type"),
        (r#"{"auto":1}"#, "invalid type"),
        (r#"{"weekly":1} {}"#, "trailing"),
        (r#"{"weekly":1,"weekly":2}"#, "duplicate field"),
        (r#"{"steps":[{"from":"wed","wekly":1}]}"#, "unknown field `wekly`"),
        (r#"{"steps":[{"from":"monday","weekly":1}]}"#, "from \"monday\" is not"),
        (r#"{"steps":[{"from":"reset","weekly":1}]}"#, "beside the steps"),
    ] {
        let said = Change::parse(wanted.as_bytes()).unwrap_err();
        assert!(said.contains(words), "{wanted}: {said}");
    }
    for (email, wanted, words) in [
        ("me", r#"{"weekly":101}"#, "0 to 100"),
        ("me", r#"{"steps":[{"from":"wed","weekly":-1}]}"#, "0 to 100"),
        ("me", r#"{"steps":[{"from":"wed"}]}"#, "sets no cap"),
        ("me", r#"{"steps":[{"from":"wed","weekly":1},{"from":"wed 00:00","weekly":2}]}"#, "starts when another one does"),
        // The fallback and `auto = false` exclude each other, in both orders.
        ("me", r#"{"auto":false}"#, "cannot be the fallback and have auto = false"),
        ("private", r#"{"fallback":true}"#, "cannot be the fallback and have auto = false"),
    ] {
        let said = with_change(EXAMPLE, "claude", &format!("{email}@example.com"), &change(wanted)).unwrap_err();
        assert!(said.contains(words), "{wanted}: {said}");
    }
    let broken = EXAMPLE.replace("weekly = 90", "weekly = 900");
    assert!(with_change(&broken, "claude", "me@example.com", &change(r#"{"weekly":1}"#)).is_err());
}

#[test]
fn the_fallback_of_another_agent_stays() {
    let new = with_change(EXAMPLE, "claude", "work@example.com", &change(r#"{"fallback":true}"#)).unwrap();
    assert_eq!(new.matches("fallback = true").count(), EXAMPLE.matches("fallback = true").count());
    assert!(new.ends_with("platform = \"codex\"\nemail = \"me@example.com\"\nfallback = true\nweekly = 100\n"));
    // An agent without an entry yet.
    let new = with_change(EXAMPLE, "agy", "me@example.com", &change(r#"{"fallback":true}"#)).unwrap();
    assert_eq!(new, format!("{EXAMPLE}\n[[accounts]]\nemail = \"me@example.com\"\nplatform = \"agy\"\nfallback = true\n"));
}

prop_compose! {
    fn steps()(all in prop::collection::btree_map(
        prop::sample::select(vec!["mon", "tue 06:30", "wed", "thu 18:00", "fri 18:00", "sat", "-1d", "-2d 18:00"]),
        prop::array::uniform3(prop::option::of(0u8..=100)).prop_filter("sets no cap", |c| c.iter().any(Option::is_some)), 0..5)) -> Value {
        let step = |(from, [a, b, c]): (&str, [Option<u8>; 3])| {
            let mut step = json!({ "from": from });
            for (key, cap) in [("five_hour", a), ("five_hour_work", b), ("weekly", c)] {
                if let Some(cap) = cap { step[key] = cap.into() }
            }
            step
        };
        Value::Array(all.into_iter().map(step).collect())
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

    /// One change after the other: every one holds, the others stay, and so does every comment that is not about a step.
    #[test]
    fn whatever_is_changed_holds(
        commented: bool, who in prop::collection::vec(0usize..4, 1..5),
        wanted in prop::collection::vec((prop::option::of(0u8..=100), prop::option::of(steps()), prop::option::of(any::<bool>())), 5),
    ) {
        let mut text = if commented { COMMENTS } else { CONFIG }.to_string();
        for (who, (weekly, steps, auto)) in who.into_iter().zip(wanted) {
            let email = ["own", "ann", "bob", "new"][who].to_string() + "@example.com";
            let mut wanted = json!({ "five_hour": 88 });
            if let Some(weekly) = weekly { wanted["weekly"] = weekly.into() }
            if let Some(steps) = steps { wanted["steps"] = steps }
            if let Some(auto) = auto.filter(|_| who != 0) { wanted["auto"] = auto.into() }
            let wanted = change(&wanted.to_string());
            let before = Config::parse(&text).unwrap();
            let new = with_change(&text, "claude", &email, &wanted).unwrap();
            let after = Config::parse(&new).unwrap();
            for other in ["own", "ann", "bob", "cat", "new", "nobody"].map(|n| format!("{n}@example.com")) {
                let (old, now) = (before.written("claude", &other), after.written("claude", &other));
                if other == email {
                    let (caps, mut steps) = wanted.after(old.caps, &old.steps);
                    let mut found = now.steps;
                    steps.sort_by_key(|l| l.from.text.clone());
                    found.sort_by_key(|l| l.from.text.clone());
                    prop_assert_eq!((now.caps, found), (caps, steps), "{}", new);
                } else {
                    prop_assert_eq!(now, old);
                }
            }
            for comment in ["# top", "# five", "# who waits", "# mine", "# lent", "# the week", "# below ann", "# last"] {
                prop_assert!(!commented || new.contains(comment), "{} is gone: {}", comment, new);
            }
            prop_assert_eq!(&with_change(&new, "claude", &email, &wanted).unwrap(), &new, "a second time changes something");
            text = new;
        }
    }
}

// From the outside.

struct Panel {
    home: Home,
}

fn give(mut command: Command, input: &str) -> Output {
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // It may end before it reads.
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}

impl Panel {
    /// A round was there, so the usage and the resets are known. ann has 2 days left, bob 3 and own 5.
    fn new() -> Panel {
        let home = Home::new(&ALL);
        home.ok(&["run", "--once"]);
        Panel { home }
    }

    fn config(&self) -> PathBuf {
        self.home.dir.join(".config/altctl/config.toml")
    }

    fn text(&self) -> String {
        fs::read_to_string(self.config()).unwrap()
    }

    fn state(&self, name: &str) -> PathBuf {
        self.home.dir.join(".local/state/altctl").join(name)
    }

    fn status(&self) -> Value {
        serde_json::from_str(&self.home.ok(&["status", "--json"])).unwrap()
    }

    fn revision(&self) -> String {
        self.status()["revision"].as_str().unwrap().into()
    }

    fn account(&self, name: &str) -> Value {
        account(&self.status()["platforms"][0], name)
    }

    fn answer(&self, args: &[&str], input: &str) -> (bool, Value) {
        let out = give(self.home.command(args), input);
        let text = String::from_utf8(out.stdout).unwrap();
        (
            out.status.success(),
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{args:?}: {e}: {text} {}", String::from_utf8_lossy(&out.stderr))),
        )
    }

    fn set(&self, name: &str, options: &[&str], input: &str) -> Value {
        let (ok, json) = self.answer(&[&["set", "claude", name], options].concat(), input);
        assert!(ok, "{json}");
        json
    }

    fn refused(&self, args: &[&str], input: &str) -> (String, String) {
        let (ok, json) = self.answer(args, input);
        assert!(!ok, "{args:?} worked: {json}");
        (json["error"]["code"].as_str().unwrap().into(), json["error"]["message"].as_str().unwrap().into())
    }

    /// As if the time since a file was written was longer.
    fn shift(&self, file: &str, key: &[&str], by: SignedDuration) {
        let path = self.state(file);
        let mut json = Home::json(&path);
        let value = key.iter().fold(&mut json, |v, k| match k.parse::<usize>() {
            Ok(i) => &mut v[i],
            Err(_) => &mut v[*k],
        });
        *value = (value.as_str().unwrap().parse::<Timestamp>().unwrap() + by).to_string().into();
        fs::write(path, json.to_string()).unwrap();
    }
}

fn account(platform: &Value, name: &str) -> Value {
    platform["accounts"].as_array().unwrap().iter().find(|a| a["name"] == name).unwrap().clone()
}

fn files(panel: &Panel) -> Vec<(PathBuf, Vec<u8>)> {
    let mut all = Vec::new();
    let mut left = vec![panel.home.dir.clone()];
    while let Some(dir) = left.pop() {
        for entry in fs::read_dir(dir).unwrap().flatten().map(|e| e.path()).filter(|p| !p.is_symlink()) {
            if entry.is_dir() { left.push(entry) } else { all.push((entry.clone(), fs::read(entry).unwrap())) }
        }
    }
    all.sort();
    all
}

#[test]
fn a_lasting_change_is_in_the_config_and_in_the_answer() {
    let panel = Panel::new();
    let before = panel.text();
    let said = panel.set("ann", &["--revision", &panel.revision()], r#"{"weekly":70,"steps":[{"from":"-0d","weekly":90}]}"#);
    assert_eq!((&said["saved"], &said["changed"], &said["revision"]), (&json!(true), &json!(true), &json!(panel.revision())));
    assert_eq!(said["platform"], panel.status()["platforms"][0]);
    let ann = account(&said["platform"], "ann");
    assert_eq!((&ann["limits"][1]["cap"], &ann["configured"]["steps"][0]["from"]), (&json!(70.0), &json!("-0d")));
    let ann = "email = \"ann@example.com\"\nsteps = []\n";
    assert_eq!(panel.text(), before.replace(ann, "email = \"ann@example.com\"\nsteps = [{ from = \"-0d\", weekly = 90 }]\nweekly = 70\n"));
    // The same once more is no change, and no reason to write.
    let said = panel.set("ann", &[], r#"{"weekly":70}"#);
    assert_eq!((&said["saved"], &said["changed"]), (&json!(false), &json!(false)));
    // Taken back to the letter, and only once.
    let (_, said) = panel.answer(&["undo", "--revision", &panel.revision()], "");
    assert_eq!((panel.text(), &said["saved"]), (before, &json!(true)));
    assert_eq!(panel.refused(&["undo"], ""), ("failed".into(), "there is no change to take back".into()));
}

#[test]
fn nobody_overwrites_an_edit_that_they_did_not_see() {
    let panel = Panel::new();
    let old = panel.revision();
    panel.set("bob", &[], r#"{"weekly":50}"#);
    let after = panel.text();
    for args in [&["set", "claude", "ann"][..], &["set", "claude", "ann", "--until-reset"], &["set", "claude", "ann", "--dry-run"]] {
        let (code, _) = panel.refused(&[args, &["--revision", &old]].concat(), r#"{"weekly":70}"#);
        assert_eq!(code, "conflict", "{args:?}");
    }
    // Also an edit with an editor, even one in a comment, and temporary caps.
    let seen = panel.revision();
    fs::write(panel.config(), format!("{after}# a note\n")).unwrap();
    assert_eq!(panel.refused(&["undo", "--revision", &seen], "").0, "conflict");
    assert_eq!(panel.refused(&["undo"], "").1, "there is no change to take back");
    let seen = panel.revision();
    panel.set("bob", &["--until-reset", "--revision", &seen], r#"{"weekly":60}"#);
    assert_eq!(panel.refused(&["revert", "claude", "bob", "--revision", &seen], "").0, "conflict");
    assert_eq!(panel.text(), format!("{after}# a note\n"));
}

#[test]
fn a_dry_run_says_what_follows_and_writes_nothing() {
    let panel = Panel::new();
    panel.home.server.with(|w| w.usage.insert("ann".into(), (10.0, 15.0)));
    fs::remove_file(panel.state("claude/readings.json")).unwrap();
    panel.home.ok(&["run", "--once"]);
    assert_eq!(panel.home.active(), "ann");
    let (before, revision) = (files(&panel), panel.revision());
    for options in [&["--dry-run"][..], &["--dry-run", "--until-reset"]] {
        let said = panel.set("ann", options, r#"{"weekly":10}"#);
        assert_eq!((&said["saved"], &said["changed"]), (&json!(false), &json!(true)));
        assert_eq!(said["platform"]["decision"], json!({ "account": "bob.team", "why": "active-blocked" }), "what the rules would do next");
        assert_eq!(account(&said["platform"], "ann")["block"], json!({ "why": "cap", "minutes": 10080 }));
    }
    assert!(files(&panel) == before && panel.revision() == revision);
    // And that is what happens.
    panel.set("ann", &[], r#"{"weekly":10}"#);
    panel.home.ok(&["run", "--once"]);
    assert_eq!(panel.home.active(), "bob");
}

#[test]
fn temporary_caps_hold_everywhere_and_not_in_the_config() {
    let panel = Panel::new();
    panel.home.server.with(|w| w.usage.insert("ann".into(), (10.0, 30.0)));
    fs::remove_file(panel.state("claude/readings.json")).unwrap();
    // ann is over the 20% of the config.
    panel.home.ok(&["run", "--once"]);
    assert_eq!(panel.home.active(), "bob");
    let before = panel.text();
    let until = panel.account("ann")["temporary_until"].clone();
    let said = panel.set("ann", &["--until-reset"], r#"{"weekly":60,"steps":[{"from":"-0d","five_hour":50}]}"#);
    let ann = account(&said["platform"], "ann");
    assert_eq!(
        (&ann["temporary"]["ends_at"], &ann["temporary"]["caps"]["weekly"], &ann["configured"]["caps"]["weekly"]),
        (&until, &json!(60.0), &json!(20.0))
    );
    assert_eq!(ann["temporary"]["steps"][0]["from"], "-0d");
    assert_eq!(panel.text(), before);
    let status = panel.home.ok(&["status"]);
    assert!(status.contains("30/60%") && status.contains("temporary caps"), "{status}");
    assert!(panel.home.ok(&["why"]).contains("ann\n   usable\n   temporary caps until"));
    // The rules move to ann, whose week ends first.
    fs::remove_file(panel.state("claude/state.json")).unwrap();
    panel.home.ok(&["run", "--once"]);
    assert_eq!(panel.home.active(), "ann");
    // A change of them starts from what holds now, and is another step to take back.
    panel.set("ann", &["--until-reset"], r#"{"five_hour":70}"#);
    assert_eq!(panel.account("ann")["temporary"]["caps"], json!({ "five_hour": 70.0, "five_hour_work": 40.0, "weekly": 60.0 }));
    panel.answer(&["undo"], "");
    assert_eq!(panel.account("ann")["temporary"]["caps"]["five_hour"], 97.0);
    // Taken back early.
    let (ok, said) = panel.answer(&["revert", "claude", "ann"], "");
    assert!(ok && account(&said["platform"], "ann")["temporary"].is_null());
    assert_eq!(panel.account("ann")["limits"][1]["cap"], 20.0);
    assert_eq!(panel.refused(&["revert", "claude", "ann"], ""), ("failed".into(), "this account has no temporary caps".into()));
    panel.answer(&["undo"], "");
    assert_eq!(panel.account("ann")["limits"][1]["cap"], 60.0);
    panel.home.check();
}

#[test]
fn when_the_rules_choose_an_account_is_never_for_a_while() {
    let panel = Panel::new();
    let before = panel.text();
    assert!(panel.refused(&["set", "claude", "ann", "--until-reset"], r#"{"auto":false}"#).1.contains("only caps and steps"));
    panel.set("ann", &["--until-reset"], r#"{"weekly":60,"auto":false}"#);
    assert_eq!(panel.text(), before.replace("ann@example.com\"\nsteps = []\n", "ann@example.com\"\nsteps = []\nauto = false\n"));
    assert_eq!((&panel.account("ann")["role"], &panel.account("ann")["temporary"]["caps"]["weekly"]), (&json!("manual"), &json!(60.0)));
    // Both in one step back.
    panel.answer(&["undo"], "");
    assert!(panel.text() == before && panel.account("ann")["temporary"].is_null());
    // Lasting caps take the place of temporary ones, and a lasting role does not.
    panel.set("ann", &["--until-reset"], r#"{"weekly":60}"#);
    panel.set("ann", &[], r#"{"fallback":true}"#);
    assert_eq!(panel.account("ann")["temporary"]["caps"]["weekly"], 60.0);
    panel.set("ann", &[], r#"{"five_hour":80}"#);
    assert!(panel.account("ann")["temporary"].is_null());
    assert_eq!(panel.account("ann")["limits"][1]["cap"], 20.0);
}

#[test]
fn temporary_caps_end_with_the_week() {
    let hour = SignedDuration::from_hours(1);
    for (early, was_off) in [(false, false), (false, true), (true, false)] {
        let panel = Panel::new();
        panel.set("ann", &["--until-reset"], r#"{"weekly":60}"#);
        panel.set("bob", &["--until-reset"], r#"{"weekly":60}"#);
        let cap = || panel.account("ann")["limits"][1]["cap"].clone();
        // A reset that the server moves by a few minutes is the same one.
        panel.shift("claude/readings.json", &["ann.team", "spans", "1", "resets_at"], hour / 4);
        assert_eq!(cap(), 60.0);
        if early {
            // The provider emptied the week before its time.
            panel.shift("claude/readings.json", &["ann.team", "spans", "1", "resets_at"], hour * 24 * 5);
        } else {
            panel.shift("claude/temporary.json", &["ann.team", "ends_at"], -hour * 24 * 3);
            if was_off {
                // Nobody read the usage since the week ended.
                panel.shift("claude/readings.json", &["ann.team", "spans", "1", "resets_at"], -hour * 24 * 3);
            }
        }
        let revision = panel.revision();
        assert_eq!(cap(), 20.0, "early: {early}, was off: {was_off}");
        panel.home.ok(&["run", "--once"]);
        let left = Home::json(&panel.state("claude/temporary.json"));
        assert_eq!(left.as_object().unwrap().keys().collect::<Vec<_>>(), ["bob.team"], "only the one that ended goes");
        // Nobody who looks at the rules shall think that somebody changed them.
        assert!(early || panel.revision() == revision);
    }
}

#[test]
fn without_a_known_end_there_are_no_temporary_caps() {
    let panel = Panel::new();
    let file = panel.state("claude/readings.json");
    let readings = Home::json(&file);
    let mut none = readings.clone();
    none["ann.team"]["spans"][1]["resets_at"] = Value::Null;
    // The week of some plans starts with the first message: until then the end is always a whole week away.
    let mut waiting = readings.clone();
    waiting["ann.team"]["spans"][1]["resets_at"] = (Timestamp::now() + SignedDuration::from_hours(7 * 24)).to_string().into();
    for readings in [none, waiting, json!({})] {
        fs::write(&file, readings.to_string()).unwrap();
        assert!(panel.account("ann")["temporary_until"].is_null());
        assert_eq!(panel.refused(&["set", "claude", "ann", "--until-reset"], r#"{"weekly":60}"#).0, "unknown-reset");
        assert!(!panel.state("claude/temporary.json").exists());
    }
}

#[test]
fn a_broken_file_of_temporary_caps_stops_nothing() {
    for text in
        ["", "{", r#"{"ann.team":{}}"#, r#"{"ann.team":{"ends_at":"2099-01-01T00:00:00Z","five_hour":1,"five_hour_work":1,"weekly":900,"steps":[]}}"#]
    {
        let panel = Panel::new();
        fs::write(panel.state("claude/temporary.json"), text).unwrap();
        let out = panel.home.run(&["run", "--once"]);
        assert!(out.status.success() && String::from_utf8_lossy(&out.stderr).contains("The caps of the config hold"), "{out:?}");
        assert_eq!(panel.home.active(), "ann");
        assert!(panel.home.ok(&["status"]).contains("The caps of the config"));
        let status = panel.status();
        assert!(status["platforms"][0]["problems"][0].as_str().unwrap().contains("temporary.json"), "{status}");
        assert_eq!(panel.account("ann")["limits"][1]["cap"], 20.0);
        // New ones take its place.
        panel.set("ann", &["--until-reset"], r#"{"weekly":60}"#);
        assert_eq!(panel.status()["platforms"][0]["problems"], json!([]));
    }
}

/// A single account has no caps until somebody writes some for it.
#[test]
fn a_change_gives_a_single_account_its_rules() {
    let home = Home::new(&["eve"]);
    home.ok(&["run", "--once"]);
    let panel = Panel { home };
    assert!(panel.account("eve")["limits"][1]["cap"].is_null() && panel.account("eve")["configured"]["own"] == json!(false));
    panel.set("eve", &["--until-reset"], r#"{"weekly":60}"#);
    assert_eq!(panel.account("eve")["limits"][1]["cap"], 60.0);
    panel.answer(&["revert", "claude", "eve"], "");
    assert!(panel.account("eve")["limits"][1]["cap"].is_null());
    panel.set("eve", &[], r#"{"weekly":70}"#);
    assert_eq!(panel.account("eve")["limits"][1]["cap"], 70.0);
}

#[test]
fn a_crash_in_the_middle_leaves_whole_rules() {
    let wanted = r#"{"weekly":70,"auto":false}"#;
    for step in ["undo-noted", "config-changed", "write"] {
        for until_reset in [false, true] {
            let panel = Panel::new();
            let (before, revision) = (panel.text(), panel.revision());
            let mut args = vec!["set", "claude", "ann"];
            args.extend(until_reset.then_some("--until-reset"));
            let out = match step {
                // The disk takes nothing, and the signal for it kills the process in the middle of a write.
                "write" => {
                    let mut c = Command::new("sh");
                    c.args(["-c", "ulimit -c 0; ulimit -f 0; exec \"$0\" \"$@\"", env!("CARGO_BIN_EXE_altctl")]).args(&args);
                    c.env_clear().env("HOME", &panel.home.dir).env("PATH", "/usr/bin:/bin");
                    give(c, wanted)
                }
                _ => {
                    let mut c = panel.home.command(&args);
                    c.env("ALTCTL_ABORT_AT", step);
                    give(c, wanted)
                }
            };
            assert!(!out.status.success(), "{step} was not reached");
            let now = panel.text();
            Config::parse(&now).unwrap();
            assert_eq!(now == before, step != "config-changed", "{step}");
            if step != "config-changed" {
                assert_eq!(panel.revision(), revision, "{step}");
                assert_eq!(panel.refused(&["undo"], "").1, "there is no change to take back");
            }
            // The next one works, and nothing of the dead one is left.
            panel.set("ann", &args[3..], wanted);
            let caps = if until_reset { "temporary" } else { "configured" };
            assert_eq!((&panel.account("ann")[caps]["caps"]["weekly"], &panel.account("ann")["role"]), (&json!(70.0), &json!("manual")));
            let left = files(&panel).into_iter().filter(|(p, _)| p.to_string_lossy().contains(".tmp.")).count();
            assert_eq!(left, 0, "{step}");
        }
    }
}

/// The note for `undo` still fits on the disk, and the config does not: the process dies in the middle of that write.
#[test]
fn a_death_in_the_middle_of_the_config_leaves_the_old_one() {
    let step = |day: &str| json!({ "from": day, "five_hour": 11, "five_hour_work": 22, "weekly": 33 });
    let steps = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"].map(step);
    let wanted = json!({ "steps": steps }).to_string();
    let first = Panel::new();
    first.set("ann", &[], &wanted);
    let noted = fs::metadata(first.state("undo.json")).unwrap().len() as usize;
    let panel = Panel::new();
    let old = format!("{}#{}\n", panel.text(), "x".repeat(512 - (noted + 12) % 512));
    fs::write(panel.config(), &old).unwrap();
    let mut c = Command::new("sh");
    let limit = format!("ulimit -c 0; ulimit -f {}; exec \"$0\" \"$@\"", noted / 512 + 1);
    c.args(["-c", &limit, env!("CARGO_BIN_EXE_altctl"), "set", "claude", "ann"])
        .env_clear()
        .env("HOME", &panel.home.dir)
        .env("PATH", "/usr/bin:/bin");
    assert!(!give(c, &wanted).status.success());
    assert!(panel.state("undo.json").exists(), "it died before the config");
    assert_eq!(panel.text(), old);
    assert_eq!(panel.refused(&["undo"], "").1, "there is no change to take back");
    panel.set("ann", &[], &wanted);
}

#[test]
fn of_two_who_saw_the_same_rules_one_wins() {
    let panel = Panel::new();
    let revision = panel.revision();
    let won = AtomicUsize::new(0);
    thread::scope(|s| {
        for n in 0..8 {
            let (panel, revision, won) = (&panel, &revision, &won);
            s.spawn(move || {
                let mut args = vec!["set", "claude", ALL[n % 3], "--revision", revision];
                args.extend((n % 2 == 1).then_some("--until-reset"));
                let (ok, json) = panel.answer(&args, &json!({ "weekly": 41 + n }).to_string());
                won.fetch_add(ok.into(), Ordering::Relaxed);
                assert!(ok || json["error"]["code"] == "conflict", "{json}");
            });
        }
    });
    assert_eq!(won.into_inner(), 1);
}

#[test]
fn writers_at_the_same_time_lose_nothing() {
    let panel = Panel::new();
    thread::scope(|s| {
        for name in ALL {
            for (key, cap) in [("five_hour", 81), ("five_hour_work", 82), ("weekly", 83)] {
                let panel = &panel;
                s.spawn(move || panel.set(name, &[], &json!({ key: cap }).to_string()));
            }
        }
        // The rules are never half there for somebody who looks.
        (0..10).for_each(|_| drop(panel.status()));
        panel.home.ok(&["run", "--once"]);
    });
    for name in ALL {
        assert_eq!(panel.account(name)["configured"]["caps"], json!({ "five_hour": 81.0, "five_hour_work": 82.0, "weekly": 83.0 }), "{name}");
    }
}

#[test]
fn every_command_for_a_program_says_what_it_takes() {
    let panel = Panel::new();
    for (args, words) in [
        (&["set"][..], "set the caps of which account?\n  altctl set claude ann   active\n"),
        (&["set", "claude", "eve"], "there is no account \"eve\". Set the caps of which account?"),
        (&["revert"], "end the temporary caps of which account?"),
    ] {
        let said = panel.refused(args, "{}").1;
        assert!(said.starts_with(words), "{args:?}: {said}");
    }
    for (args, words) in [
        (&["set", "ann", "--x"][..], "set takes --until-reset, --dry-run, --revision, not \"--x\""),
        (&["set", "ann", "--revision"], "--revision needs the one"),
        (&["undo", "x"], "undo takes --revision or nothing, not \"x\""),
        (&["status", "x"], "status takes --json or nothing, not \"x\""),
    ] {
        assert!(panel.home.fails(args).starts_with(&format!("altctl: {words}")), "{args:?}");
    }
    fs::write(panel.config(), "x").unwrap();
    assert!(panel.refused(&["status", "--json"], "").1.contains("config.toml"));
}
