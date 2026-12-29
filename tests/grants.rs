//! Saved limit resets: spent only for a used-up week, once each, and never without a note on the disk.

mod common;

use altctl::engine;
use altctl::files::Paths;
use altctl::grants::{Grant, Grants, Kind};
use altctl::platform::Place;
use altctl::platform::claude::{Claude, parse_resets as parse};
use altctl::server::Api;
use common::{CONFIG, Fault, Home, login};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use std::fs;
use std::os::unix::process::ExitStatusExt;

fn now() -> Timestamp {
    "2027-01-10T12:00:00Z".parse().unwrap()
}

fn full(id: &str) -> Value {
    json!({ "id": id, "resets_left": 1, "clears": ["five_hour", "seven_day"], "usable_now": true, "paused": false, "ends_at": "2027-02-01T00:00:00Z" })
}

fn reply(grants: &[Value], next: Option<&str>) -> String {
    json!({ "five_hour": null, "cedar_ember": { "eligible": true, "grants": grants, "next_grant_id": next } }).to_string()
}

fn ids(grants: &[Value], next: Option<&str>) -> Vec<String> {
    parse(&reply(grants, next), now()).unwrap().into_iter().map(|g| g.id).collect()
}

#[test]
fn resets_of_the_week_and_of_fable_count() {
    let with = |key: &str, value: Value| {
        let mut g = full("g");
        g[key] = value;
        ids(&[g], None).len()
    };
    let ends_at = Some("2027-02-01T00:00:00Z".parse().unwrap());
    let one = Grant { id: "g".into(), kind: Kind::Full, left: 1, usable_now: true, ends_at, used: None, gives_back: false };
    assert_eq!(parse(&reply(&[full("g")], None), now()).unwrap(), [one]);
    assert_eq!(with("ends_at", Value::Null), 1);
    for (key, value) in [
        ("clears", json!(["five_hour"])),
        ("clears", Value::Null),
        ("gives_back_weekly", json!(true)),
        ("resets_left", json!(0)),
        ("resets_left", Value::Null),
        ("paused", json!(true)),
        ("ends_at", json!("2027-01-10T12:00:00Z")),
        ("starts_at", json!("2027-01-10T12:00:01Z")),
        ("id", json!("../x")),
        ("id", json!("")),
    ] {
        assert_eq!(with(key, value.clone()), 0, "{key} {value}");
    }
    // As the real server sent it in December 2026.
    let fable = json!({ "id": "launch-2610-fable-6mo", "label": "x", "resets_total": 1, "resets_left": 1, "starts_at": "2026-11-09T18:00:00+00:00",
        "ends_at": "2027-02-01T00:00:00+00:00", "clears": ["seven_day_overage_included"], "paused": false, "usable_now": true, "use_requires_limit": false,
        "percent_used": { "seven_day_overage_included": 12.5 }, "type": "full", "gives_back_weekly": true });
    let want =
        Grant { id: "launch-2610-fable-6mo".into(), kind: Kind::Fable, left: 1, usable_now: true, ends_at, used: Some(12.5), gives_back: true };
    assert_eq!(parse(&reply(&[fable], None), now()).unwrap(), [want]);
    let mut later = full("later");
    later["ends_at"] = "2027-03-01T00:00:00Z".into();
    assert_eq!(ids(&[later.clone(), full("soon")], None), ["soon", "later"]);
    assert_eq!(ids(&[full("soon"), later], Some("later")), ["later", "soon"], "the server's own order wins");
}

#[test]
fn no_resets_and_no_answer_are_different() {
    let not = |reason: &str| json!({ "cedar_ember": { "eligible": false, "ineligible_reason": reason, "grants": [] } }).to_string();
    assert_eq!(parse(&not("no_grant"), now()), Ok(Vec::new()));
    let shapes = ["{}", "x", r#"{"cedar_ember":null}"#, r#"{"cedar_ember":{"eligible":true}}"#].map(String::from);
    for bad in shapes.into_iter().chain([not("surface"), not("cli_version")]) {
        assert!(parse(&bad, now()).is_err(), "{bad}");
    }
}

/// own is active with a used-up week and one saved reset.
fn used_up(config: &str) -> Home {
    let home = Home::new(&["own", "ann"]);
    fs::write(home.dir.join(".config/altctl/config.toml"), config).unwrap();
    home.server.with(|w| {
        w.usage.insert("own".into(), (80.0, 100.0));
        w.usage.insert("ann".into(), (0.0, 20.0));
        w.grants.push(("own".into(), "full-1".into(), 1));
    });
    home
}

fn claims(home: &Home) -> Vec<(String, f64)> {
    home.server.with(|w| w.claims.iter().map(|c| (c.1.clone(), c.2)).collect())
}

/// The next round asks again for everything.
fn later(home: &Home) {
    let _ = fs::remove_file(home.dir.join(".local/state/altctl/claude/readings.json"));
    let file = home.dir.join(".local/state/altctl/claude/grants.json");
    if let Ok(text) = fs::read(&file) {
        let mut grants: Value = serde_json::from_slice(&text).unwrap();
        grants["seen"] = json!({});
        fs::write(&file, grants.to_string()).unwrap();
    }
}

#[test]
fn a_used_up_week_is_emptied_once() {
    let home = used_up(CONFIG);
    let said = home.ok(&["run", "--once"]);
    assert!(said.contains("spent a saved limit reset of own") && said.contains("active own: would stay (best account now)"), "{said}");
    assert_eq!(claims(&home), [("own".into(), 100.0)]);
    // Used up again, and there is no other one.
    home.server.with(|w| w.usage.insert("own".into(), (80.0, 100.0)));
    later(&home);
    assert!(home.ok(&["run", "--once"]).contains("wait on fallback"));
    assert_eq!(claims(&home).len(), 1);
    home.check();
}

#[test]
fn it_is_kept_as_long_as_it_can_be() {
    let spent = |config: &str, change: fn(&Home)| {
        let home = used_up(config);
        change(&home);
        home.run(&["run", "--once"]);
        claims(&home).len()
    };
    let own = |from: &str, to: &str| {
        assert!(CONFIG.contains(from), "{from}");
        CONFIG.replacen(from, to, 1)
    };
    assert_eq!(spent(CONFIG, |_| ()), 1);
    let nearly = |h: &Home| h.server.with(|w| w.usage.extend([("own".to_string(), (100.0, 99.0))]));
    assert_eq!(spent(CONFIG, nearly), 0, "99% is not used up");
    assert_eq!(spent(&own("[default]", "[default]\nredeem = false"), |_| ()), 0);
    assert_eq!(spent(&own("fallback = true", "fallback = true\nredeem = false"), |_| ()), 0);
    assert_eq!(spent(&own("97\nweekly = 100", "97\nweekly = 90"), |_| ()), 0, "the last tenth belongs to somebody else");
    assert_eq!(spent(&own("fallback = true", "auto = false"), |_| ()), 0);
    // An account that its owner used up, long before its week ends.
    let by_its_owner = |h: &Home| {
        h.server.with(|w| {
            w.grants = vec![("ann".into(), "g".into(), 1)];
            w.usage.insert("ann".into(), (0.0, 100.0));
        });
    };
    assert_eq!(spent(CONFIG, by_its_owner), 0);
    // The week ends within the hour.
    let soon = |h: &Home| {
        h.run(&["status"]);
        let file = h.dir.join(".local/state/altctl/claude/readings.json");
        let mut readings = Home::json(&file);
        readings["own.team"]["spans"][1]["resets_at"] = (Timestamp::now() + SignedDuration::from_mins(50)).to_string().into();
        fs::write(file, readings.to_string()).unwrap();
    };
    assert_eq!(spent(CONFIG, soon), 0);
}

#[test]
fn a_saved_reset_starts_the_last_step_a_day_earlier() {
    // The week of ann resets the day after tomorrow, so its last step would start at midnight.
    let config = CONFIG.replacen("steps = []\n", "", 1);
    let home = used_up(&config);
    home.server.with(|w| {
        w.grants.clear();
        w.usage.insert("ann".into(), (0.0, 50.0));
    });
    assert!(home.ok(&["run", "--once"]).contains("active own"));
    home.server.with(|w| w.grants.push(("ann".into(), "full-2".into(), 1)));
    later(&home);
    assert!(home.ok(&["run", "--once"]).contains("moved from own to ann"));
    let shown = home.ok(&["status"]);
    assert!(shown.contains("▌ ann · active") && shown.contains("\n▌ Full "), "{shown}");
    assert_eq!(claims(&home), [], "not before the week is used up");
    home.server.with(|w| w.usage.insert("ann".into(), (0.0, 100.0)));
    later(&home);
    assert!(home.ok(&["run", "--once"]).contains("spent a saved limit reset of ann"));
    assert_eq!(claims(&home), [("ann".into(), 100.0)]);
}

#[test]
fn a_claim_without_an_answer_is_the_same_claim_again() {
    let five = || {
        let home = used_up(CONFIG);
        home.server.with(|w| w.grants[0].2 = 5);
        home
    };
    let again = |home: &Home| {
        home.server.with(|w| {
            w.fault = Fault::None;
            w.usage.insert("own".into(), (0.0, 100.0));
        });
        later(home);
        assert!(home.ok(&["run", "--once"]).contains("spent a saved limit reset"));
        assert_eq!(home.server.with(|w| (w.claims.len(), w.grants[0].2)), (1, 4), "one of five");
    };
    let home = five();
    home.server.with(|w| w.fault = Fault::LostReply);
    home.ok(&["run", "--once"]);
    again(&home);
    for step in ["claiming", "claimed"] {
        let home = five();
        assert_eq!(home.command(&["run", "--once"]).env("ALTCTL_ABORT_AT", step).output().unwrap().status.signal(), Some(6), "{step}");
        again(&home);
    }
}

#[test]
fn a_server_that_never_answers_is_left_alone() {
    let home = used_up(CONFIG);
    home.server.with(|w| w.fault = Fault::Busy);
    for _ in 0..5 {
        home.ok(&["run", "--once"]);
        later(&home);
    }
    let tries = Home::json(&home.dir.join(".local/state/altctl/claude/grants.json"))["claims"]["own.team/full-1"]["tries"].clone();
    assert_eq!((tries, claims(&home).len()), (json!(3), 0));
}

#[test]
fn without_its_notes_it_spends_nothing() {
    let home = used_up(CONFIG);
    let file = home.dir.join(".local/state/altctl/claude/grants.json");
    fs::write(&file, "{ broken").unwrap();
    let out = home.run(&["run", "--once"]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("grants.json has another shape"));
    assert_eq!((claims(&home).len(), fs::read_to_string(&file).unwrap().as_str()), (0, "{ broken"));
    fs::remove_file(home.dir.join(".local/bin/claude")).unwrap();
    fs::remove_file(&file).unwrap();
    home.run(&["run", "--once"]);
    assert_eq!(claims(&home).len(), 0, "the version of Claude Code is not known");
}

#[test]
fn a_renewed_token_is_enough_for_an_idle_account() {
    let home = used_up(&CONFIG.replacen("steps = []", "fallback = true\nweekly = 100\nsteps = []", 1));
    home.write_stored("ann", &login("ann", 1, -5));
    home.server.with(|w| {
        w.grants = vec![("ann".into(), "g".into(), 1)];
        w.usage.insert("ann".into(), (0.0, 100.0));
    });
    assert!(home.ok(&["run", "--once"]).contains("spent a saved limit reset of ann"));
    home.check();
}

fn place(home: &Home) -> Place {
    Paths::under(&home.dir).at(&Claude)
}

/// The user presses the button.
fn spend(home: &Home, name: &str, grant: &str) -> Result<(String, Kind), String> {
    engine::spend(&place(home), &Api::test(&home.server.url), &format!("{name}.team"), grant)
}

fn give(home: &Home, all: &[(&str, &str, u32)]) {
    home.server.with(|w| w.grants = all.iter().map(|(a, id, n)| (a.to_string(), id.to_string(), *n)).collect());
}

#[test]
fn a_fable_reset_waits_for_the_user() {
    let home = used_up(CONFIG);
    give(&home, &[("own", "fable-1", 1)]);
    let said = home.ok(&["run", "--once"]);
    assert!(said.contains("wait on fallback"), "{said}");
    assert_eq!(claims(&home), []);
    assert!(home.ok(&["status"]).contains("\n▌ Fable "));
    assert_eq!(spend(&home, "own", "fable-1"), Ok(("own@example.com".into(), Kind::Fable)));
    assert_eq!(claims(&home), [("own".into(), 100.0)]);
    home.ok(&["run", "--once"]);
    assert!(!home.ok(&["status"]).contains("Fable"));
    home.check();
}

#[test]
fn the_user_can_spend_a_reset_at_any_usage() {
    let home = used_up(CONFIG);
    give(&home, &[("ann", "full-1", 2), ("ann", "full-later", 1)]);
    home.server.with(|w| w.usage.insert("ann".into(), (50.0, 12.0)));
    assert!(home.ok(&["status"]).contains(" 12/20%"));
    // An idle account: its token ended, and the button renews it.
    home.write_stored("ann", &login("ann", 1, -5));
    assert_eq!(spend(&home, "ann", "full-1"), Ok(("ann@example.com".into(), Kind::Full)));
    // The next look shows the new usage at once.
    assert!(home.ok(&["status"]).lines().skip_while(|l| !l.trim_start().starts_with("ann")).nth(2).unwrap().contains(" 0/20%"));
    // The second one is another claim, not a repeated one.
    assert!(spend(&home, "ann", "full-1").is_ok());
    assert_eq!(claims(&home), [("ann".into(), 12.0), ("ann".into(), 0.0)]);
    for (grant, why) in [("full-1", "not there any more"), ("full-later", "does not allow"), ("../x", "not there any more")] {
        let said = spend(&home, "ann", grant).unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    assert!(spend(&home, "eve", "full-1").unwrap_err().contains("not here"));
    assert_eq!(claims(&home).len(), 2);
    home.check();
}

#[test]
fn a_press_without_an_answer_is_the_same_claim_again() {
    let home = used_up(CONFIG);
    give(&home, &[("ann", "fable-1", 5)]);
    home.server.with(|w| w.fault = Fault::LostReply);
    assert!(spend(&home, "ann", "fable-1").is_err());
    home.server.with(|w| w.fault = Fault::None);
    assert!(spend(&home, "ann", "fable-1").is_ok());
    assert_eq!(home.server.with(|w| (w.claims.len(), w.grants[0].2)), (1, 4), "one of five");
}

#[test]
fn the_button_is_as_careful_as_the_rules() {
    let home = used_up(CONFIG);
    let file = home.dir.join(".local/state/altctl/claude/grants.json");
    fs::write(&file, "{ broken").unwrap();
    assert!(spend(&home, "own", "full-1").unwrap_err().contains("another shape"));
    fs::remove_file(&file).unwrap();
    // Only Claude Code renews the active login.
    home.write_live(&login("own", 1, -5));
    assert!(spend(&home, "own", "full-1").unwrap_err().contains("use Claude Code once"));
    assert_eq!((claims(&home).len(), home.server.with(|w| w.renewals)), (0, 0));
    home.check();
}

#[test]
fn a_manual_account_is_looked_at_and_spends_only_when_the_user_turned_it_on() {
    let manual = CONFIG.replace("fallback = true", "auto = false");
    let home = used_up(&manual);
    home.ok(&["run", "--once"]);
    assert!(home.ok(&["status"]).contains("\n▌ Full "));
    assert_eq!(claims(&home), []);
    fs::write(home.dir.join(".config/altctl/config.toml"), manual.replace("auto = false", "auto = false\nredeem = true")).unwrap();
    later(&home);
    assert!(home.ok(&["run", "--once"]).contains("spent a saved limit reset of own"));
}

/// Written by version 0.7, which knew no kinds. Not to understand it would stop every reset.
#[test]
fn the_file_of_an_older_version_is_read() {
    let home = Home::new(&["own"]);
    let old = r#"{"seen":{"own.team":{"at":"2026-12-26T10:20:12Z","grants":[{"id":"full-1","usable_now":true,"ends_at":null}]}},"claims":{}}"#;
    fs::write(home.dir.join(".local/state/altctl/claude/grants.json"), old).unwrap();
    let grants = Grants::load(&place(&home)).unwrap();
    let got = grants.next("own.team", now()).unwrap();
    assert_eq!((got.kind, got.left), (Kind::Full, 1));
}

#[test]
fn the_question_starts_with_new_numbers() {
    let home = used_up(CONFIG);
    home.ok(&["run", "--once"]);
    home.server.with(|w| w.usage.insert("ann".into(), (0.0, 13.0)));
    give(&home, &[("ann", "fable-1", 1)]);
    let shown = || home.ok(&["status"]);
    assert!(!shown().contains("13/20%") && !shown().contains("Fable"));
    engine::look(&place(&home), &Api::test(&home.server.url), "ann.team").unwrap();
    assert!(shown().contains("13/20%") && shown().contains("Fable"), "{}", shown());
    assert_eq!(claims(&home).len(), 1, "a look spends nothing");
}
