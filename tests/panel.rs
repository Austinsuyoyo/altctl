//! The buttons of `altctl watch`: where they are, what they do, and that nothing is spent by accident.

use altctl::config::Auto;
use altctl::grants::{Grant, Kind};
use altctl::panel::{Action, Button, Job, Page, Panel, Step, Wanted, Who};
use altctl::policy::{Block, Caps, Decision, Limit, Role, Stage, Verdict, Why};
use altctl::screen::{Screen, Section, View};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use proptest::prelude::*;
use std::collections::BTreeMap;

fn now() -> Timestamp {
    "2026-12-26T15:00:34Z".parse().unwrap()
}

fn who(account: &str) -> Who {
    Who { platform: "claude", account: account.into() }
}

fn wanted(account: &str, grant: &str) -> Wanted {
    Wanted { who: who(account), grant: grant.into() }
}

fn grant(id: &str, kind: Kind, used: Option<f64>) -> Grant {
    Grant { id: id.into(), kind, left: 1, usable_now: true, ends_at: "2027-03-09T07:59:00Z".parse().ok(), used, gives_back: kind == Kind::Fable }
}

/// ann has a full and a Fable reset, cat has a Fable reset that would change nothing, and the cap of bob is too low.
struct World {
    decision: Decision,
    names: BTreeMap<String, String>,
    login_ends: BTreeMap<String, Timestamp>,
    saved: BTreeMap<String, Vec<Grant>>,
    auto: BTreeMap<String, Auto>,
}

impl World {
    fn new() -> World {
        let verdict = |id: &str, block| Verdict {
            id: id.into(),
            role: Role::Usual,
            limits: vec![
                Limit { minutes: 300, used: 22.0, cap: 97.0, resets_at: Some(now() + SignedDuration::from_hours(2)) },
                Limit { minutes: 7 * 1440, used: 4.0, cap: 20.0, resets_at: Some(now() + SignedDuration::from_hours(50)) },
            ],
            week: vec![Stage { from: Timestamp::MIN, caps: Caps { five_hour: 97.0, five_hour_work: 40.0, weekly: 20.0 } }],
            block,
            running_out: false,
        };
        let verdicts = vec![verdict("a", None), verdict("b", Some(Block::Cap(10_080))), verdict("c", Some(Block::Manual))];
        World {
            decision: Decision { switch_to: None, why: Why::Best, verdicts },
            names: [("a", "ann"), ("b", "bob"), ("c", "cat")].map(|(a, b)| (a.into(), b.into())).into(),
            login_ends: BTreeMap::from([("a".into(), now() + SignedDuration::from_hours(700))]),
            saved: BTreeMap::from([
                ("a".into(), vec![grant("f1", Kind::Fable, Some(43.0)), grant("g1", Kind::Full, None)]),
                ("c".into(), vec![grant("f2", Kind::Fable, Some(0.0))]),
            ]),
            auto: BTreeMap::from([("a".into(), Auto::On), ("b".into(), Auto::Never(90.0)), ("c".into(), Auto::Off)]),
        }
    }

    fn view(&self, panel: &Panel, width: usize, height: usize, color: bool) -> View {
        let World { decision, names, login_ends, saved, auto } = self;
        let tz = &TimeZone::UTC;
        let (key, program, active) = ("claude", "Claude Code", Some("a"));
        let temporary = &BTreeMap::new();
        let section =
            Section { key, program, left_behind: false, decision, active, names, plans: names, login_ends, temporary, saved, auto, alert: None };
        Screen { sections: vec![section], now: now(), tz, width, color }.full(height, panel)
    }

    fn text(&self, panel: &Panel) -> String {
        self.view(panel, 75, 30, false).lines.join("\n")
    }

    fn key(&self, panel: &mut Panel, code: KeyCode) -> Step {
        let buttons = self.view(panel, 75, 30, false).buttons;
        panel.key(KeyEvent::new(code, KeyModifiers::NONE), &buttons)
    }
}

/// What stands on the screen where a button is.
fn label(view: &View, button: &Button) -> String {
    view.lines[button.y].chars().skip(button.x.start).take(button.x.len()).collect()
}

fn at(page: Page) -> Panel {
    Panel { page, ..Panel::default() }
}

#[test]
fn every_button_is_where_its_words_are() {
    let world = World::new();
    let labels = |page, width| {
        let view = world.view(&at(page), width, 30, false);
        view.buttons.iter().map(|b| (label(&view, b).trim_end().to_string(), b.action.clone())).collect::<Vec<_>>()
    };
    let ask = |account: &str, id: &str| Action::Ask(wanted(account, id));
    let accounts = [
        ("[Full]", ask("a", "g1")),
        ("[Fable]", ask("a", "f1")),
        ("[Fable]", ask("c", "f2")),
        ("[s Settings]", Action::Settings),
        ("[r Refresh]", Action::Refresh),
        ("[q Quit]", Action::Quit),
    ];
    // Below the bars, and beside them.
    for width in [75, 112, 200] {
        assert_eq!(labels(Page::Accounts, width), accounts.clone().map(|(l, a)| (l.to_string(), a)));
    }
    let settings = [("[ on]  ann", Action::Auto(who("a"))), ("[off]  cat", Action::Auto(who("c"))), ("[q Back]", Action::Back)];
    assert_eq!(labels(Page::Settings, 75), settings.map(|(l, a)| (l.to_string(), a)));
    let question = [("[Cancel]", Action::Back), ("[Use the reset]", Action::Spend(wanted("a", "f1")))];
    assert_eq!(labels(Page::Ask(wanted("a", "f1")), 75), question.map(|(l, a)| (l.to_string(), a)));
}

#[test]
fn the_settings_are_in_the_order_of_the_names() {
    let mut world = World::new();
    world.names.insert("a".into(), "zoe".into());
    let text = world.text(&at(Page::Settings));
    assert!(text.contains("[off]  cat\n\n  [ on]  zoe") && text.contains("never  bob  7d cap is 90%"), "{text}");
    // The dates that the accounts have no room for, as long as the window has.
    let ends = |height| world.view(&at(Page::Settings), 75, height, false).lines.join("\n");
    assert!(ends(30).contains("Login ends\n\n  zoe ") && ends(30).contains(" Sun 01-24 19:00\n"), "{}", ends(30));
    assert!(!ends(11).contains("Login ends") && ends(11).contains("zoe") && !ends(11).contains("more:"), "{}", ends(11));
}

#[test]
fn the_settings_show_the_caps_of_the_week() {
    let mut world = World::new();
    let at_hour = |h: i64| now() + SignedDuration::from_secs(h * 3600 - 34);
    let stage = |h, weekly| Stage { from: at_hour(h), caps: Caps { five_hour: 97.0, five_hour_work: 40.0, weekly } };
    // It is Saturday 15:00.
    world.decision.verdicts[0].week = vec![stage(-20, 30.0), stage(-15, 45.0), stage(-1, 45.0), stage(3, 90.0), stage(33, 100.0)];
    world.decision.verdicts[1].week = vec![stage(-20, 90.0)];
    let shown = |world: &World, width| {
        let lines = world.view(&at(Page::Settings), width, 40, false).lines;
        let from = lines.iter().position(|l| l == "  7d caps").unwrap() + 2;
        lines[from..].iter().take_while(|l| !l.is_empty()).cloned().collect::<Vec<_>>()
    };
    let wide = ["  ann  Fri 19:00 30%  Sat 45%  Sat 18:00 90%  Mon 100%", "  bob  Fri 19:00 90%", "  cat  20%"];
    assert_eq!(shown(&world, 75), wide);
    assert_eq!(shown(&world, 50), ["  ann  Fri 19:00 30%  Sat 45%  Sat 18:00 90%", "       Mon 100%", wide[1], wide[2]]);
    let narrow = ["  ann", "    Fri 19:00 30%  Sat 45%", "    Sat 18:00 90%  Mon 100%", "  bob", "    Fri 19:00 90%", "  cat", "    20%"];
    assert_eq!(shown(&world, 36), narrow);
    // What holds now is bold, and nothing else in the line.
    let lines = world.view(&at(Page::Settings), 75, 40, true).lines;
    let line = lines.iter().find(|l| l.contains("Sat 45%")).unwrap();
    assert!(line.contains("\x1b[1mSat 45%\x1b[0m") && line.matches("\x1b[1m").count() == 1, "{line:?}");
    // A low window leaves out the ends of the logins first.
    let low = world.view(&at(Page::Settings), 75, 18, false).lines.join("\n");
    assert!(low.contains("7d caps") && !low.contains("Login ends") && !low.contains("more:"), "{low}");
}

#[test]
fn an_account_shows_which_resets_it_has() {
    let mut world = World::new();
    let rows = |world: &World, width| -> Vec<String> {
        let lines = world.view(&Panel::default(), width, 30, false).lines;
        lines.into_iter().filter(|l| l.contains("[Fu") || l.contains("[Fa")).collect()
    };
    for width in [40, 75, 100] {
        let row = |start: &str| format!("{start}{:>1$}", "72d", width - 2 - start.chars().count());
        assert_eq!(rows(&world, width), [row("▌ [Full]"), row("▌ [Fable]"), row("  [Fable]")], "bob has none");
    }
    let first = &mut world.saved.get_mut("a").unwrap()[1];
    (first.left, first.usable_now, first.ends_at) = (2, false, None);
    assert_eq!(rows(&world, 40)[0], "▌ [Full]  2x  not now");
}

#[test]
fn the_question_says_what_would_happen() {
    let mut world = World::new();
    let ask = |world: &World, account: &str, id: &str| world.text(&at(Page::Ask(wanted(account, id))));
    let full = ask(&world, "a", "g1");
    assert!(full.contains("Use the full reset of ann?") && full.contains("Now 5h is at 22% and 7d at 4%. 7d resets by itself in 2d 2h."), "{full}");
    assert!(full.contains("cannot be undone. It is saved till Tue 03-09 07:59."), "{full}");
    assert!(ask(&world, "a", "f1").contains("Fable is at 43% now."));
    let nothing = ask(&world, "c", "f2");
    assert!(nothing.contains("Use the Fable reset of cat?") && nothing.contains("Fable is at 0% now: this would change nothing."), "{nothing}");
    // Until the server answered, the numbers are old: they are not shown, and there is nothing to press.
    let waits = world.text(&Panel { waits: Some("Asks"), ..at(Page::Ask(wanted("a", "f1"))) });
    assert!(waits.contains("Asks ...") && !waits.contains("43%") && waits.contains("(Use the reset)"), "{waits}");
    world.saved.get_mut("a").unwrap()[0].usable_now = false;
    let not_now = ask(&world, "a", "f1");
    assert!(not_now.contains("does not allow it now") && not_now.contains("(Use the reset)"), "{not_now}");
    world.saved.clear();
    assert!(ask(&world, "a", "f1").contains("not there any more"));
}

#[test]
fn from_the_button_to_the_server_with_keys_only() {
    let world = World::new();
    let mut panel = Panel::default();
    assert_eq!(world.key(&mut panel, KeyCode::Enter), Step::Stay, "nothing is chosen at the start");
    world.key(&mut panel, KeyCode::Down);
    world.key(&mut panel, KeyCode::Down);
    assert!(world.text(&panel).contains(">Fable<"));
    assert_eq!(world.key(&mut panel, KeyCode::Enter), Step::Work(Job::Look(who("a"))));
    // The careless second Enter says no.
    assert!(world.text(&panel).contains(">Cancel<"));
    assert_eq!(world.key(&mut panel, KeyCode::Enter), Step::Stay);
    assert_eq!(panel.page, Page::Accounts);
    // No second question before the first one has its answer.
    for code in [KeyCode::Down, KeyCode::Enter] {
        assert_eq!(world.key(&mut panel, code), Step::Stay);
    }
    panel.done(Ok(None));
    assert_eq!(world.key(&mut panel, KeyCode::Enter), Step::Work(Job::Look(who("a"))));
    panel.done(Ok(None));
    world.key(&mut panel, KeyCode::Right);
    assert_eq!(world.key(&mut panel, KeyCode::Char(' ')), Step::Work(Job::Spend(wanted("a", "g1"))));
    assert!(panel.page == Page::Accounts && world.text(&panel).contains("Uses the reset ..."));
    panel.done(Ok(Some("used: it".into())));
    assert!(world.text(&panel).contains("  used: it\n  [s Settings]"));
    panel.done(Err("the server refused".into()));
    assert!(world.text(&panel).contains("the server refused"));
    world.key(&mut panel, KeyCode::Up);
    world.key(&mut panel, KeyCode::Char('s'));
    assert!(panel.page == Page::Settings && !world.text(&panel).contains("refused"));
}

#[test]
fn letters_and_escape() {
    let world = World::new();
    let mut panel = Panel::default();
    assert_eq!(world.key(&mut panel, KeyCode::Char('r')), Step::Work(Job::Read));
    for (page, code) in [(Page::Settings, KeyCode::Esc), (Page::Ask(wanted("a", "f1")), KeyCode::Char('q'))] {
        panel.page = page;
        assert_eq!(world.key(&mut panel, code), Step::Stay);
        assert_eq!(panel.page, Page::Accounts, "back, not out");
    }
    assert_eq!(world.key(&mut panel, KeyCode::Esc), Step::Quit);
    panel.page = Page::Settings;
    assert_eq!(panel.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), &[]), Step::Quit);
}

#[test]
fn a_finger_may_miss_by_one_line() {
    let world = World::new();
    let mut panel = at(Page::Settings);
    let buttons = world.view(&panel, 75, 30, false).buttons;
    let (ann, cat) = (&buttons[0], &buttons[1]);
    assert_eq!(panel.click(60, ann.y, &buttons), Step::Auto(who("a")), "the whole row is the button");
    assert_eq!(panel.focus, Some(Action::Auto(who("a"))), "and stays chosen");
    assert_eq!(panel.click(5, cat.y + 1, &buttons), Step::Auto(who("c")));
    assert_eq!(panel.click(5, cat.y + 2, &buttons), Step::Stay);
    assert_eq!(panel.click(0, ann.y, &buttons), Step::Stay);
    // Rows without space between them: only the one that was hit.
    let low = world.view(&panel, 75, 11, false).buttons;
    assert_eq!((low[1].y - low[0].y, panel.click(5, low[1].y, &low)), (2, Step::Auto(who("c"))), "bob is between them");
}

/// What a phone or a mouse shows of a button must be the button: its colour fills all of it.
#[test]
fn the_colour_of_a_button_fills_it() {
    let world = World::new();
    let panel = Panel { focus: Some(Action::Ask(wanted("c", "f2"))), ..Panel::default() };
    let text = world.view(&panel, 75, 30, true).lines.join("\n");
    assert!(text.contains("\x1b[38;5;253;48;5;239m Full \x1b[0m") && text.contains("\x1b[1;30;46m Fable \x1b[0m"), "{text}");
    let risky = Panel { focus: Some(Action::Spend(wanted("a", "f1"))), ..at(Page::Ask(wanted("a", "f1"))) };
    assert!(world.view(&risky, 75, 30, true).lines.join("\n").contains("\x1b[1;97;41m Use the reset \x1b[0m"));
}

#[derive(Clone, Debug)]
enum Touch {
    Key(KeyCode),
    Click(usize, usize),
    Answer(bool),
}

fn touch() -> impl Strategy<Value = Touch> {
    let keys = [KeyCode::Enter, KeyCode::Char(' '), KeyCode::Tab, KeyCode::Down, KeyCode::Up, KeyCode::Char('s'), KeyCode::Char('r'), KeyCode::Esc];
    prop_oneof![
        6 => prop::sample::select(keys.to_vec()).prop_map(Touch::Key),
        3 => (0usize..80, 0usize..32).prop_map(|(x, y)| Touch::Click(x, y)),
        2 => any::<bool>().prop_map(Touch::Answer),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 1500, failure_persistence: None, ..ProptestConfig::default() })]

    /// A reset is spent only by a button that was on the screen, below the question about this very reset,
    /// after the server answered, and never by an Enter right after the first one.
    #[test]
    fn nothing_is_spent_by_accident(touches in prop::collection::vec(touch(), 1..60), width in 30usize..160, height in 8usize..40, color: bool) {
        let world = World::new();
        let mut panel = Panel::default();
        let (mut asked, mut touched): (Option<Who>, u32) = (None, 0);
        for touch in touches {
            let view = world.view(&panel, width, height, color);
            prop_assert_eq!(view.lines.len(), height);
            for b in &view.buttons {
                prop_assert!(b.y < height && b.x.end <= width && !b.x.is_empty(), "{b:?}");
            }
            let before = panel.page.clone();
            let waits = panel.waits.is_some();
            let enter = matches!(touch, Touch::Key(KeyCode::Enter | KeyCode::Char(' ')));
            let step = match touch {
                Touch::Key(code) => panel.key(KeyEvent::new(code, KeyModifiers::NONE), &view.buttons),
                Touch::Click(x, y) => panel.click(x, y, &view.buttons),
                Touch::Answer(good) => {
                    if waits {
                        panel.done(if good { Ok(None) } else { Err("x".into()) });
                    }
                    continue;
                }
            };
            touched += 1;
            match step {
                Step::Quit => break,
                Step::Work(Job::Look(account)) => {
                    prop_assert!(!waits && panel.focus == Some(Action::Back));
                    (asked, touched) = (Some(account), 0);
                }
                Step::Work(Job::Spend(w)) => {
                    prop_assert!(!waits && before == Page::Ask(w.clone()) && asked == Some(w.who.clone()));
                    prop_assert!(view.buttons.iter().any(|b| b.action == Action::Spend(w.clone())));
                    prop_assert!(!enter || touched > 1);
                    prop_assert_eq!(&panel.page, &Page::Accounts);
                    asked = None;
                }
                _ => {}
            }
        }
    }
}
