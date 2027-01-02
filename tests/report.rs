use altctl::config::Auto;
use altctl::grants::Grant;
use altctl::panel::Panel;
use altctl::policy::{Block, Decision, Limit, Role, Verdict, Why};
use altctl::report::{names, state};
use altctl::screen::{Screen, Section};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use proptest::prelude::*;
use std::collections::BTreeMap;

fn map(rows: &[(&str, &str)]) -> BTreeMap<String, String> {
    rows.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

fn now() -> Timestamp {
    "2026-12-26T15:00:34Z".parse().unwrap()
}

fn verdict(id: &str, five: (f64, f64), week: (f64, f64), block: Option<Block>) -> Verdict {
    Verdict {
        id: id.into(),
        role: Role::Usual,
        limits: vec![
            Limit { minutes: 300, used: five.0, cap: five.1, resets_at: Some(now() + SignedDuration::from_hours(2)) },
            Limit { minutes: 7 * 1440, used: week.0, cap: week.1, resets_at: Some("2027-01-01T15:00:00Z".parse().unwrap()) },
        ],
        week: Vec::new(),
        block,
        running_out: false,
    }
}

struct Case {
    decision: Decision,
    login_ends: BTreeMap<String, Timestamp>,
    alert: Option<&'static str>,
}

fn screen<'a>(case: &'a Case, names: &'a BTreeMap<String, String>, width: usize, color: bool) -> Screen<'a> {
    static UTC: TimeZone = TimeZone::UTC;
    // The resets and their buttons are in tests/panel.rs.
    static NONE: (BTreeMap<String, Vec<Grant>>, BTreeMap<String, Auto>) = (BTreeMap::new(), BTreeMap::new());
    static NO_PLANS: BTreeMap<String, String> = BTreeMap::new();
    static NO_TEMPORARY: BTreeMap<String, Timestamp> = BTreeMap::new();
    let Case { decision, login_ends, alert } = case;
    let section = Section {
        key: "claude",
        program: "Claude Code",
        left_behind: false,
        decision,
        active: Some("a"),
        names,
        plans: &NO_PLANS,
        login_ends,
        temporary: &NO_TEMPORARY,
        saved: &NONE.0,
        auto: &NONE.1,
        alert: *alert,
    };
    Screen { sections: vec![section], now: now(), tz: &UTC, width, color }
}

/// A second platform, without rules and with other limits.
#[test]
fn every_platform_has_its_own_part() {
    let (mut case, names) = everything();
    (case.alert, case.decision.switch_to) = (None, None);
    let days = |n: i64| Some(now() + SignedDuration::from_hours(24 * n));
    let free = |id: &str, used, block| Verdict {
        limits: vec![Limit { minutes: 43_200, used, cap: 100.0, resets_at: days(23) }],
        ..verdict(id, (0.0, 97.0), (0.0, 100.0), block)
    };
    let paid = Verdict { block: None, ..verdict("y", (12.0, 100.0), (34.0, 100.0), None) };
    let verdicts = vec![free("z", 100.0, Some(Block::Cap(43_200))), paid, free("x", 100.0, Some(Block::Cap(43_200)))];
    let other = Case { decision: Decision { switch_to: None, why: Why::ByHand, verdicts }, login_ends: BTreeMap::new(), alert: Some("trouble") };
    let (others, plans) = (map(&[("x", "xan"), ("y", "yan"), ("z", "zoe")]), map(&[("x", "free"), ("y", "plus")]));
    let all = |width| {
        let mut screen = screen(&case, &names, width, false);
        let mut second = self::screen(&other, &others, width, false).sections.remove(0);
        (second.key, second.program, second.active, second.plans) = ("codex", "Codex", Some("x"), &plans);
        screen.sections.push(second);
        screen
    };
    let text = all(58).text();
    assert!(text.starts_with("  altctl                                 Sat 12-26 15:00\n\n  Claude Code\n\n▌ ann · active "), "{text}");
    let expected = "
  Codex
  trouble

▌ xan · active · free · 30d cap
▌ 30d ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ 100%     23d 0h

  yan · plus
  5h  ━━━━──────────────────────────────  12%     2h 00m
  7d  ━━━━━━━━━━━━──────────────────────  34%     5d 23h

  zoe · 30d cap
  30d ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ 100%     23d 0h
";
    assert_eq!(text.split_once("login ended\n").unwrap().1, expected, "\n{text}");
    // One line too low: the free lines below the names of the platforms go first, and every bar stays.
    let height = text.lines().count() + 2;
    let high = |height| all(75).full(height, &Panel::default()).lines.join("\n");
    let (enough, close) = (high(height), high(height - 1));
    assert!(enough.contains("\n  Claude Code\n\n") && enough.contains("  trouble\n\n"), "{enough}");
    assert!(close.contains("\n\n  Claude Code\n▌ ann") && close.contains("  trouble\n▌ xan") && close.contains("\n\n  yan"), "{close}");
    assert_eq!(close.matches("\n  30d ").count() + close.matches("\n▌ 30d ").count(), 2, "{close}");
    // Low windows leave out the same things as with one platform.
    let low = all(75).full(25, &Panel::default()).lines.join("\n");
    assert!(low.contains("  zoe · 30d cap · 23d 0h") && low.contains("\n  Codex\n") && low.contains("  eve ") && !low.contains("more:"), "{low}");
}

/// Without the colours.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut parts = text.split('\x1b');
    out += parts.next().unwrap();
    parts.for_each(|p| out += p.split_once('m').unwrap().1);
    out
}

#[test]
fn a_shared_name_shows_its_domain() {
    let got = names(&map(&[("1", "kim@one.example"), ("2", "kim@two.example"), ("3", "lee@one.example")]));
    assert_eq!(got, map(&[("1", "kim@one.example"), ("2", "kim@two.example"), ("3", "lee")]));
}

fn everything() -> (Case, BTreeMap<String, String>) {
    let decision = Decision {
        switch_to: Some("b".into()),
        why: Why::SoonerReset,
        verdicts: vec![
            verdict("a", (22.0, 97.0), (4.0, 20.0), None),
            verdict("b", (97.0, 97.0), (85.0, 100.0), None),
            verdict("c", (41.0, 40.0), (0.0, 20.0), Some(Block::Cap(300))),
            verdict("d", (0.0, 97.0), (91.0, 90.0), Some(Block::Cap(10_080))),
            verdict("e", (0.0, 97.0), (0.0, 20.0), Some(Block::LoginNeeded)),
        ],
    };
    let end = |id: &str, at: &str| (id.to_string(), at.parse().unwrap());
    let login_ends = BTreeMap::from([
        end("a", "2026-12-29T13:09:00Z"),
        end("b", "2027-01-26T10:58:00Z"),
        end("d", "2027-01-15T19:03:00Z"),
        end("e", "2026-12-24T04:20:00Z"),
    ]);
    let names = map(&[("a", "ann"), ("b", "bob.with.a.long.n~"), ("c", "cat"), ("d", "dan"), ("e", "eve")]);
    (Case { decision, login_ends, alert: Some("Claude Code 2.1.360 failed the check, no switches until it is fixed") }, names)
}

#[test]
fn one_column() {
    let (case, names) = everything();
    let expected = "\
\u{20} altctl                                 Sat 12-26 15:00
  goes to bob.with.a.long.n~ in a minute
  Claude Code 2.1.360 failed the check, no switches
  until it is fixed

▌ ann · active                                  login 2d
▌ 5h  ━━━━━━━━──────────────────────────  22%     2h 00m
▌ 7d  ━━━━━━━───────────────────────────   4/20%  5d 23h

  bob.with.a.long.n~ · next                    login 30d
  5h  ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━  97%     2h 00m
  7d  ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━─────  85%     5d 23h

  cat · 5h cap
  5h  ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━  41/40%  2h 00m
  7d  ──────────────────────────────────   0/20%  5d 23h

  dan · 7d cap                                 login 20d
  5h  ──────────────────────────────────   0%     2h 00m
  7d  ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━  91/90%  5d 23h

  eve                                        login ended
";
    let got = screen(&case, &names, 58, false).text();
    assert_eq!(got, expected, "\n{got}");
}

#[test]
fn a_low_window_keeps_what_can_be_used() {
    let (mut case, names) = everything();
    (case.alert, case.decision.switch_to) = (None, None);
    let low = |height| screen(&case, &names, 75, false).full(height, &Panel::default()).lines;
    let (short, tight, less) = (low(16), low(13), low(9));
    let text = short.join("\n");
    assert!(text.contains("  dan · 7d cap · 5d 23h ") && text.contains("\n\n  bob") && text.contains("\n\n  cat"), "{text}");
    assert!(!tight[..10].iter().any(String::is_empty) && tight.join("").contains("eve"), "{tight:?}");
    // The end of the login has no line of its own, so it stays.
    for lines in [short, tight] {
        assert_eq!(lines.iter().filter(|l| l.contains(" login ")).count(), 4, "{lines:?}");
    }
    assert!(less[6].contains("more") && less[8].contains("q Quit"), "{less:?}");
}

#[test]
fn every_account_has_its_own_line_at_every_width() {
    let (case, names) = everything();
    let text = |width| screen(&case, &names, width, false).text();
    for width in [40, 111, 112, 200, 300] {
        for line in text(width).lines() {
            assert!(["ann", "bob.", "cat", "dan", "eve"].iter().filter(|n| line.contains(**n)).count() <= 1, "{line}");
        }
    }
    // Nothing stays empty on the right of a wide window.
    for width in [100, 101, 140, 300] {
        let view = screen(&case, &names, width, false).full(40, &Panel::default()).lines.join("\n");
        for shown in [text(width), view] {
            let ends = |what: &str| shown.lines().find(|l| l.contains(what)).unwrap().trim_end().chars().count();
            assert_eq!([ends("Sat "), ends("login 2d"), ends("5h  "), ends("7d  ")], [width - 2; 4], "{shown}");
        }
    }
}

#[test]
fn the_login_shows_how_long_it_lasts() {
    let (mut case, names) = everything();
    let shows = |case: &Case, id: &str, text: &str| {
        let shown = screen(case, &names, 75, true).text();
        let line = shown.lines().find(|l| l.contains(names[id].as_str())).unwrap().to_string();
        assert!(line.ends_with(text), "{line:?}");
    };
    let (yellow, grey, dark, red) = ("33", "38;5;245", "38;5;242", "1;31");
    let mut lasts = |id: &str, minutes: i64, colour: &str, text: &str| {
        case.login_ends.insert(id.into(), now() + SignedDuration::from_mins(minutes));
        shows(&case, id, &format!("\x1b[{colour}m{text}\x1b[0m"));
    };
    let days = |n: i64| n * 24 * 60;
    lasts("a", days(28) + 5, grey, "login 28d");
    lasts("d", days(28) + 5, dark, "login 28d");
    lasts("a", days(3) + 1, grey, "login 3d");
    lasts("a", days(3), yellow, "login 3d");
    lasts("d", days(3), yellow, "login 3d");
    lasts("a", 5 * 60 + 9, yellow, "login 5h");
    lasts("a", 9, yellow, "login 9m");
    lasts("a", 0, red, "login ended");
    lasts("d", -5, yellow, "login ended");
    // The server refused it before its time.
    lasts("e", days(28), yellow, "login ended");
    case.login_ends.clear();
    assert!(!screen(&case, &names, 75, false).text().contains("login 2"));
}

#[test]
fn a_long_name_gives_way_before_the_state() {
    let decision = Decision { switch_to: None, why: Why::Best, verdicts: vec![verdict("a", (0.0, 97.0), (20.0, 20.0), Some(Block::Cap(10_080)))] };
    let case = Case { decision, login_ends: BTreeMap::from([("a".into(), now() + SignedDuration::from_hours(700))]), alert: None };
    let text = screen(&case, &map(&[("a", "somebody.long.na~")]), 40, false).text();
    assert!(text.contains("\n▌ somebod~ · active · 7d cap login 29d\n"), "{text}");
}

/// 7d is right below 5h, with a bar of the same length, for every account.
#[test]
fn both_limits_are_aligned_for_every_account() {
    let (case, names) = everything();
    for width in [28, 32, 40, 53, 54, 64, 75, 111, 112, 146, 300] {
        let text = screen(&case, &names, width, false).text();
        let lines: Vec<&str> = text.lines().collect();
        let bar = |line: &str, word: &str| {
            let start = line.find(word)?;
            Some((line[..start].chars().count(), line[start + word.len()..].chars().take_while(|c| "━─".contains(*c)).count()))
        };
        let rows: Vec<usize> = (0..lines.len()).filter(|i| bar(lines[*i], "5h  ").is_some_and(|b| b.1 > 1)).collect();
        assert_eq!(rows.len(), 4, "{width}\n{text}");
        for i in &rows {
            assert_eq!(
                (bar(lines[*i], "5h  "), bar(lines[i + 1], "7d  ")),
                (bar(lines[rows[0]], "5h  "), bar(lines[rows[0]], "5h  ")),
                "{width}\n{text}"
            );
        }
    }
}

/// The cells of the 7d bar, and the colour of the used part.
fn week(used: f64, cap: f64) -> (usize, usize, String) {
    let block = (used >= cap).then_some(Block::Cap(10_080));
    let decision = Decision { switch_to: None, why: Why::Best, verdicts: vec![verdict("a", (0.0, 97.0), (used, cap), block)] };
    let case = Case { decision, login_ends: BTreeMap::new(), alert: None };
    let text = screen(&case, &map(&[("a", "ann")]), 75, true).text();
    let row = text.split_once("7d  ").unwrap().1.split_once("\x1b[0m").unwrap().1;
    let part = |style: &str| row.split_once(style).map_or(0, |r| r.1.chars().take_while(|c| *c == '━').count());
    let colour = row.trim_start_matches("\x1b[").split_once('m').unwrap().0.to_string();
    (part(&format!("\x1b[{colour}m")), part("\x1b[38;5;239m"), colour)
}

#[test]
fn a_full_bar_means_that_the_cap_is_reached() {
    let (green, yellow, red) = ("32", "33", "31");
    for (used, cap, colour) in [
        (4.0, 20.0, green),
        (15.9, 20.0, green),
        (16.0, 20.0, yellow),
        (20.0, 20.0, red),
        (79.0, 100.0, green),
        (99.9, 100.0, yellow),
        (100.0, 100.0, red),
    ] {
        let (used_cells, free_cells, got) = week(used, cap);
        assert_eq!(got, colour, "{used} of {cap}");
        assert_eq!(free_cells == 0, used >= cap, "{used} of {cap}");
        let share = used_cells as f64 / (used_cells + free_cells) as f64;
        assert!((share - used / cap).abs() < 0.03, "{used} of {cap} fills {share}");
    }
    assert_eq!(week(0.01, 100.0).0, 1, "a little is not nothing");
}

/// Some terminals draw "dim" half transparent, and a line of it falls apart into beads.
#[test]
fn grey_is_a_real_colour() {
    let (case, names) = everything();
    let text = screen(&case, &names, 75, true).text();
    assert!(text.contains("\x1b[38;5;239m") && !text.contains("\x1b[2m") && !text.contains("\x1b[7m"));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn it_fits_every_window(width in 1usize..330, height in 1usize..50, color: bool, near in 0i64..400_000,
        rows in prop::collection::vec((0.0..120.0f64, prop_oneof![Just(20.0), Just(40.0), Just(90.0), Just(97.0), Just(100.0)], 0usize..7), 0..9),
        name in "[a-z.~]{1,18}", ends in -400_000i64..9_000_000, alert in prop::option::of("[a-z ]{0,120}"), why in 0usize..8, next: bool) {
        let blocks = [None, Some(Block::Manual), Some(Block::LoginNeeded), Some(Block::NoReading), Some(Block::StaleReading), Some(Block::Cap(300)), Some(Block::Cap(10_080))];
        let whys = [Why::Best, Why::Held, Why::CoolingDown, Why::SoonerReset, Why::RunningOut, Why::ActiveBlocked, Why::WaitOnFallback, Why::Stuck];
        let ids = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
        let resets = Some(now() + SignedDuration::from_secs(near));
        let verdicts = rows.iter().zip(ids).map(|((used, cap, block), id)| {
            let mut v = verdict(id, (*used, *cap), (*used, *cap), blocks[*block]);
            v.limits[1].resets_at = resets;
            v
        }).collect();
        let decision = Decision { switch_to: (next && !rows.is_empty()).then(|| "a".into()), why: whys[why], verdicts };
        let names: BTreeMap<String, String> = ids.iter().map(|i| (i.to_string(), name.clone())).collect();
        let alert = alert.map(|a| &*a.leak());
        let case = Case { decision, login_ends: ids.map(|i| (i.to_string(), now() + SignedDuration::from_secs(ends))).into(), alert };
        let screen = screen(&case, &names, width, color);
        let full = screen.full(height, &Panel::default()).lines;
        prop_assert_eq!(full.len(), height);
        for line in full.iter().map(String::as_str).chain(screen.text().lines()) {
            prop_assert!(plain(line).chars().count() <= width, "{} columns: {:?}", width, plain(line));
        }
    }
}

#[test]
fn an_account_near_its_cap_says_so() {
    let v = |weekly, block| verdict("a", (0.0, 97.0), (weekly, 100.0), block);
    assert_eq!(state(&v(97.0, None)), "usable");
    assert_eq!(state(&v(99.0, None)), "usable, nearly at a cap");
    assert_eq!(state(&v(100.0, Some(Block::Cap(10_080)))), "7d cap reached");
}
