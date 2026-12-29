use altctl::config::{Auto, Config, with_auto};
use altctl::policy::{Limits, Role, Start, Step};
use jiff::civil::{Time, Weekday};

const EXAMPLE: &str = include_str!("../config.example.toml");

fn step(from: Start, caps: [Option<f64>; 3]) -> Step {
    Step { from, five_hour: caps[0], five_hour_work: caps[1], weekly: caps[2] }
}

fn time(s: &str) -> Time {
    s.parse().unwrap()
}

#[test]
fn one_default_and_an_entry_for_each_account_that_differs() {
    let config = Config::parse(EXAMPLE).unwrap();
    let rules = |email: &str| {
        let (role, Limits { caps, steps }) = config.rules_for("claude", email);
        (role, [caps.five_hour, caps.five_hour_work, caps.weekly], steps)
    };
    let last_day = || vec![step(Start::Before(1, Time::midnight()), [None, Some(97.0), Some(100.0)])];
    assert_eq!(rules("ME@example.com"), (Role::Fallback, [97.0, 97.0, 100.0], last_day()));
    assert_eq!(rules("work@example.com"), (Role::Usual, [97.0, 40.0, 90.0], vec![]));
    assert_eq!(rules("private@example.com"), (Role::Manual, [97.0, 97.0, 100.0], last_day()));
    assert_eq!(rules("nobody-wrote-this@example.org"), (Role::Usual, [97.0, 40.0, 20.0], last_day()));
    let steps = vec![
        step(Start::Reset, [None, None, Some(30.0)]),
        step(Start::Day(Weekday::Wednesday, Time::midnight()), [None, None, Some(45.0)]),
        step(Start::Day(Weekday::Friday, time("18:00")), [None, None, Some(90.0)]),
    ];
    assert_eq!(rules("team@example.com"), (Role::Usual, [97.0, 40.0, 20.0], steps));
}

#[test]
fn a_step_starts_at_a_day_or_before_the_reset() {
    let start = |from: &str| {
        let text = EXAMPLE.replacen("steps = []", &format!("steps = [{{ from = {from:?}, weekly = 95 }}]"), 1);
        Config::parse(&text).map(|c| c.rules_for("claude", "work@example.com").1.steps[0].from)
    };
    for (from, expected) in [
        ("mon", Start::Day(Weekday::Monday, Time::midnight())),
        ("sun 23:59", Start::Day(Weekday::Sunday, time("23:59"))),
        ("-0d", Start::Before(0, Time::midnight())),
        ("-7d", Start::Before(7, Time::midnight())),
        ("-2d 18:00", Start::Before(2, time("18:00"))),
    ] {
        assert_eq!(start(from), Ok(expected), "{from}");
    }
    for from in
        ["", " ", "monday", "Mon", "mon 24:00", "mon 9", "mon  09:00", "mon 09:00 ", "mon-09:00", "-8d", "2d", "-d", "--1d", "-1", "reset 09:00"]
    {
        assert!(start(from).is_err(), "{from:?} was accepted");
    }
}

#[test]
fn an_account_with_steps_has_only_its_own() {
    let steps = |more: &str| {
        let text = EXAMPLE.replacen("steps = []", more, 1);
        assert_ne!(text, EXAMPLE);
        Config::parse(&text).unwrap().rules_for("claude", "work@example.com").1.steps.len()
    };
    assert_eq!(steps(""), 1, "the default");
    assert_eq!(steps(r#"steps = [{ from = "tue", weekly = 1 }, { from = "tue 01:00", five_hour = 1 }]"#), 2);
}

#[test]
fn mistakes_are_errors() {
    for (from, to) in [
        ("weekly = 90", "wekly = 90"),
        ("weekly = 90", "weekly = 900"),
        ("weekly = 90", "weekly = -1"),
        ("weekly = 90", "weekly = nan"),
        ("\"mon\"", "\"monday\""),
        ("start = \"09:00\"", "start = \"19:00\""),
        ("2027-01-01", "2027-13-01"),
        ("Asia/Taipei", "Asia/Nowhere"),
        ("private@example.com", "Me@example.com"),
        ("auto = false", "auto = \"no\""),
        ("fallback = true", "fallback = true\nauto = false"),
        ("fallback = true", "platform = \"nobody\""),
        // A GitHub login has no @, so this entry would be for nobody.
        ("auto = false", "platform = \"copilot\""),
        ("weekly = 45", "weekly = 101"),
        ("weekly = 45", "weekly = nan"),
        ("weekly = 45", "wekly = 45"),
        ("weekly = 45", ""),
        ("weekly = 45 }", "weekly = 45 }, { from = \"wed 00:00\", five_hour = 1 }"),
        ("\"wed\"", "\"monday\""),
        ("steps = []", "steps = [{ from = \"reset\", weekly = 90 }]"),
        ("weekly = 100 }", "weekly = 100 }, { from = \"reset\", weekly = 20 }"),
        ("weekly = 100 }", "weekly = 101 }"),
        // The keys of older versions are not silently without effect.
        ("[default]", "[borrowed]"),
        ("steps = []", "role = \"borrowed\""),
        ("steps = []", "burn = false"),
        ("five_hour_work = 40\n", ""),
        ("five_hour_work = 40\n", "five_hour_work = 40\nburn_days = 1\n"),
    ] {
        assert!(EXAMPLE.contains(from), "{from}");
        assert!(Config::parse(&EXAMPLE.replacen(from, to, 1)).is_err(), "{to:?} was accepted");
    }
}

#[test]
fn every_platform_has_entries_of_its_own() {
    let entry = |platform: &str, cap: u8| format!("\n[[accounts]]\nplatform = \"{platform}\"\nemail = \"all@example.com\"\nweekly = {cap}\n");
    let config = Config::parse(&(EXAMPLE.to_string() + &entry("claude", 6) + &entry("codex", 7) + &entry("agy", 8))).unwrap();
    let cap = |platform: &str| config.rules_for(platform, "all@example.com").1.caps.weekly;
    assert_eq!([cap("claude"), cap("codex"), cap("agy"), cap("copilot")], [6.0, 7.0, 8.0, 20.0]);
    assert!(config.names("codex", "ALL@example.com") && !config.names("copilot", "all@example.com"));
    // The same one twice for one platform is a mistake.
    assert!(Config::parse(&(EXAMPLE.to_string() + &entry("codex", 7) + &entry("codex", 8))).unwrap_err().contains("repeats an email"));
}

#[test]
fn an_account_of_copilot_is_named_by_its_github_login() {
    let entry = |email: &str| Config::parse(&format!("{EXAMPLE}\n[[accounts]]\nplatform = \"copilot\"\nemail = \"{email}\"\nweekly = 7\n"));
    assert_eq!(entry("octocat").unwrap().rules_for("copilot", "octocat").1.caps.weekly, 7.0);
    assert!(entry("me@example.com").unwrap_err().contains("GitHub login"));
}

#[test]
fn a_choice_changes_one_value_and_nothing_else() {
    let on_off = |text: &str, email: &str, on: bool| {
        let new = with_auto(text, "claude", email, on).unwrap();
        assert_eq!(Config::parse(&new).unwrap().redeems("claude", email), on);
        new
    };
    // A new key in an entry that is there, also when the case of the email is another one.
    let off = on_off(EXAMPLE, "Me@Example.com", false);
    assert_eq!(off, EXAMPLE.replacen("97\nweekly = 100\n", "97\nweekly = 100\nredeem = false\n", 1));
    // A comment behind the value stays.
    let commented = off.replace("weekly = 100\nredeem = false", "weekly = 100\nredeem = false # mine");
    assert_eq!(on_off(&commented, "me@example.com", true), commented.replace("redeem = false # mine", "redeem = true # mine"));
    // An account that the file does not name gets an entry, and keeps the defaults.
    let new = on_off(EXAMPLE, "new@example.com", false);
    assert_eq!(new, format!("{EXAMPLE}\n[[accounts]]\nemail = \"new@example.com\"\nredeem = false\n"));
    assert_eq!(
        Config::parse(&new).unwrap().rules_for("claude", "new@example.com"),
        Config::parse(EXAMPLE).unwrap().rules_for("claude", "new@example.com")
    );
    // A file without any account.
    let none = &EXAMPLE[..EXAMPLE.find("[[accounts]]").unwrap()];
    on_off(none, "new@example.com", false);
    on_off(EXAMPLE, "private@example.com", true);
}

#[test]
fn a_file_that_cannot_be_changed_is_refused() {
    let inline =
        EXAMPLE[..EXAMPLE.find("[[accounts]]").unwrap()].replacen("timezone", "accounts = [{ email = \"a@b.c\", fallback = true }]\ntimezone", 1);
    assert!(Config::parse(&inline).is_ok());
    assert!(with_auto(&inline, "claude", "a@b.c", false).unwrap_err().contains("editor"));
    assert!(with_auto("weekly = ", "claude", "a@b.c", false).is_err());
    assert!(with_auto(&EXAMPLE.replace("weekly = 90", "weekly = 900"), "claude", "me@example.com", false).is_err());
}

#[test]
fn a_cap_below_100_never_reaches_a_reset() {
    let example = EXAMPLE.replacen("redeem = false", "redeem = true", 1);
    let config = Config::parse(&example).unwrap();
    let auto = ["me", "work", "team", "private", "unnamed"].map(|n| config.auto("claude", &format!("{n}@example.com")));
    assert_eq!(auto, [Auto::On, Auto::Never(90.0), Auto::Never(90.0), Auto::Off, Auto::On]);
    // What the first step replaces does not count, and the highest cap may stand in the middle.
    let text = example.replacen("weekly = 20\n", "weekly = 100\n", 1).replacen("weekly = 90 }", "weekly = 25 }", 1);
    assert_eq!(Config::parse(&text).unwrap().auto("claude", "team@example.com"), Auto::Never(45.0));
}
