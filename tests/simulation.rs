//! Random sequences of everything that can happen to the logins. After each step the server, which
//! knows the only token of every account that still works, is compared with the files.

mod common;

use altctl::engine;
use altctl::files::Paths;
use altctl::platform::claude::Claude;
use altctl::server::Api;
use common::{Fault, Home, account, login};
use proptest::prelude::*;
use std::fs;
use std::os::unix::process::ExitStatusExt;

const ALL: [&str; 4] = ["own", "ann", "bob", "eve"];
const STEPS: [&str; 9] = ["locked", "kept", "login-written", "config-written", "renewed", "signed-in", "adopted", "claiming", "claimed"];

#[derive(Clone, Debug)]
enum Op {
    Switch(usize),
    Run,
    Release,
    Look,
    SignIn(usize),
    Remove(usize),
    /// The same as one of the above, but the process dies at a step if it gets there.
    Crash(Box<Op>, usize),
    ClaudeRenews,
    /// /login in Claude Code.
    LoginOutside(usize),
    /// The server refuses the active login, and Claude Code empties it.
    Refused,
    /// Hours pass: the access tokens in the store end, and the readings are old.
    Later,
    Usage(usize, u8, u8),
    /// Anthropic gives an account a saved limit reset: a full one or one for Fable.
    Gift(usize, bool),
    /// The user presses the button of the first reset of this account.
    Press(usize),
    Server(Fault),
}

fn op() -> impl Strategy<Value = Op> {
    let command = prop_oneof![3 => (0..4usize).prop_map(Op::Switch), 4 => Just(Op::Run), 1 => (0..4usize).prop_map(Op::SignIn), 1 => (0..4usize).prop_map(Op::Remove)];
    prop_oneof![
        8 => command.clone(),
        4 => (command, 0..STEPS.len()).prop_map(|(op, step)| Op::Crash(Box::new(op), step)),
        1 => Just(Op::Release),
        1 => Just(Op::Look),
        4 => Just(Op::ClaudeRenews),
        1 => (0..4usize).prop_map(Op::LoginOutside),
        1 => Just(Op::Refused),
        4 => Just(Op::Later),
        3 => (0..4usize, prop_oneof![Just(0u8), Just(97), 0..=100u8], prop_oneof![1 => Just(0u8), 1 => Just(20), 2 => Just(100), 1 => 0..=100u8]).prop_map(|(n, f, w)| Op::Usage(n, f, w)),
        2 => (prop_oneof![3 => Just(0usize), 1 => 1..4usize], any::<bool>()).prop_map(|(n, fable)| Op::Gift(n, fable)),
        2 => (0..4usize).prop_map(Op::Press),
        2 => prop_oneof![2 => Just(Fault::None), 1 => Just(Fault::LostReply), 1 => Just(Fault::Busy)].prop_map(Op::Server),
    ]
}

fn state(home: &Home, file: &str) -> std::path::PathBuf {
    home.dir.join(".local/state/altctl/claude").join(file)
}

fn args(op: &Op) -> Vec<&'static str> {
    match op {
        Op::Switch(n) => vec!["switch", ALL[*n]],
        Op::Run => vec!["run", "--once"],
        Op::Release => vec!["release"],
        Op::Look => vec!["status"],
        Op::SignIn(_) => vec!["login", "claude"],
        Op::Remove(n) => vec!["remove", ALL[*n]],
        _ => unreachable!(),
    }
}

/// A new sign-in: the server gives out a token of a new line, and the account is whole again.
fn sign_in(home: &Home, name: &str) -> serde_json::Value {
    let generation = home.server.with(|w| {
        w.lost.remove(name);
        let g = w.generation.get_mut(name).unwrap();
        *g += 100;
        *g
    });
    login(name, generation, 480)
}

/// Nobody can use an account that was removed, until it signs in again.
fn removed(home: &Home, n: usize) {
    if home.active() != ALL[n] && !home.stored(ALL[n]).exists() {
        home.server.with(|w| w.lost.insert(ALL[n].into()));
    }
}

fn apply(home: &Home, op: &Op) {
    match op {
        Op::Switch(_) | Op::Run | Op::Release | Op::SignIn(_) | Op::Remove(_) => {
            if let Op::SignIn(n) = op {
                home.fake_claude(ALL[*n], Some(&sign_in(home, ALL[*n])));
            }
            let before = home.active();
            let known = ALL.map(|name| home.stored(name).exists());
            let out = home.run(&args(op));
            let (said, problems) = (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string());
            assert!(!problems.contains("panicked"), "{problems}");
            match op {
                Op::SignIn(_) => {
                    assert!(out.status.success(), "{problems}");
                    assert_eq!(home.active(), before, "a sign-in changed the active account");
                }
                Op::Remove(n) => {
                    assert_eq!(home.active(), before, "a removal changed the active account");
                    assert_eq!(out.status.success(), known[*n] && before != ALL[*n], "{problems}");
                    assert_eq!(home.stored(ALL[*n]).exists(), known[*n] && before == ALL[*n]);
                    removed(home, *n);
                }
                Op::Switch(n) if out.status.success() => assert_eq!(home.active(), ALL[*n]),
                Op::Switch(_) => assert_eq!(home.active(), before, "a failed switch moved: {problems}"),
                Op::Run if problems.is_empty() => {
                    // An account over its cap, other than the fallback, is not in use after a round without a problem.
                    // Only the user may choose it all the same, as long as something is left of it.
                    let active = home.active();
                    let (five, week) = home.server.with(|w| w.usage.get(&active).copied().unwrap_or_default());
                    let nowhere_to_go = said.contains("(all blocked, no fallback)");
                    let chosen = said.contains("(held by you)") && five < 100.0 && week < 100.0;
                    assert!(active == "own" || (five < 97.0 && week < 20.0) || nowhere_to_go || chosen, "{active} at {five}/{week}: {said}");
                }
                _ => {}
            }
        }
        Op::Look => {
            let files = || [home.live(), home.dir.join(".claude.json"), home.stored("ann"), home.stored("bob")].map(|f| fs::read(f).ok());
            let before = files();
            home.ok(&["status"]);
            assert_eq!(files(), before, "looking changed a login");
        }
        Op::Crash(op, step) => {
            if let Op::SignIn(n) = **op {
                home.fake_claude(ALL[n], Some(&sign_in(home, ALL[n])));
            }
            let generation = home.server.with(|w| w.generation.clone());
            let out = home.command(&args(op)).env("ALTCTL_ABORT_AT", STEPS[*step]).output().unwrap();
            if out.status.signal() == Some(6) && STEPS[*step] == "renewed" {
                // The one moment that cannot be saved: the server answered, and the disk does not know yet.
                home.server.with(|w| {
                    let spent = w.generation.iter().find(|(name, g)| generation[*name] != **g).map(|(name, _)| name.clone());
                    w.lost.extend(spent);
                });
            }
            if let Op::Remove(n) = **op {
                removed(home, n);
            }
            home.age_locks();
            // The next round finishes what is open.
            home.run(&["run", "--once"]);
            home.locks().iter().for_each(|l| fs::remove_dir(l).unwrap());
        }
        Op::ClaudeRenews => {
            let active = home.active();
            let works = home.server.with(|w| !w.lost.contains(&active)) && !home.token(&active).is_empty();
            if works {
                assert!(home.claude_renews());
            }
        }
        Op::LoginOutside(n) => {
            // The service made a round since Claude Code renewed the login that goes away now.
            home.run(&["run", "--once"]);
            home.write_live(&sign_in(home, ALL[*n]));
            let config = home.dir.join(".claude.json");
            let text = fs::read_to_string(&config).unwrap();
            let old = Home::json(&config)["oauthAccount"].to_string();
            assert!(text.contains(&old));
            fs::write(&config, text.replace(&old, &account(ALL[*n]).to_string())).unwrap();
        }
        Op::Refused => {
            let active = home.active();
            home.server.with(|w| {
                *w.generation.get_mut(&active).unwrap() += 1;
                w.lost.insert(active.clone());
            });
            let mut blank = login(&active, 0, 0);
            blank["accessToken"] = "".into();
            blank["refreshToken"] = "".into();
            home.write_live(&blank);
        }
        Op::Later => {
            for name in ALL.into_iter().filter(|name| home.stored(name).exists()) {
                let mut record = Home::json(&home.stored(name));
                record["login"]["expiresAt"] = 1_700_000_000_000i64.into();
                if home.active() != name {
                    fs::write(home.stored(name), record.to_string()).unwrap();
                }
            }
            for file in ["readings.json", "state.json"] {
                let _ = fs::remove_file(state(home, file));
            }
            forget_looks(home);
        }
        Op::Usage(n, five, week) => {
            home.server.with(|w| w.usage.insert(ALL[*n].into(), (f64::from(*five), f64::from(*week))));
            let _ = fs::remove_file(state(home, "readings.json"));
        }
        Op::Press(n) => {
            let id = format!("{}.team", ALL[*n]);
            let api = Api::test(&home.server.url);
            let gift = home.server.with(|w| w.grants.iter().find(|g| g.0 == ALL[*n] && g.2 > 0).map(|g| g.1.clone()));
            let (before, count) = (home.active(), home.server.with(|w| w.claims.len()));
            let done = engine::spend(&Paths::under(&home.dir).at(&Claude), &api, &id, gift.as_deref().unwrap_or("none"));
            let claims = home.server.with(|w| w.claims.split_off(count));
            assert!(claims.len() <= 1 && claims.iter().all(|c| c.1 == ALL[*n]), "{claims:?}");
            assert!(done.is_err() || gift.is_some(), "{done:?}");
            home.server.with(|w| w.pressed.extend(claims));
            assert_eq!(home.active(), before);
        }
        Op::Gift(n, fable) => {
            home.server.with(|w| {
                let id = format!("{}-{}", if *fable { "fable" } else { "gift" }, w.grants.len());
                w.grants.push((ALL[*n].into(), id, 1));
            });
            forget_looks(home);
        }
        Op::Server(fault) => home.server.with(|w| w.fault = *fault),
    }
}

/// The next round asks again which resets there are.
fn forget_looks(home: &Home) {
    if let Ok(text) = fs::read(state(home, "grants.json")) {
        let mut grants: serde_json::Value = serde_json::from_slice(&text).unwrap();
        grants["seen"] = serde_json::json!({});
        fs::write(state(home, "grants.json"), grants.to_string()).unwrap();
    }
}

/// Resets are spent only for the fallback (the others have a cap below 100 here), only at 100%.
fn check_claims(home: &Home) {
    home.server.with(|w| {
        for (request, name, week) in &w.claims {
            assert!(name == "own" && *week >= 100.0, "{request} spent a reset of {name} at {week}%");
        }
        let spent = w.grants.iter().filter(|g| g.2 == 0);
        assert_eq!(w.claims.len() + w.pressed.len(), spent.clone().count());
        assert!(spent.filter(|g| g.1.starts_with("fable")).count() <= w.pressed.len(), "a Fable reset went away without the user");
    });
}

fn simulate(ops: &[Op]) {
    let home = Home::new(&ALL);
    // So that every account has a file from the start.
    home.write_stored("own", &login("own", 1, 300));
    for op in ops {
        apply(&home, op);
        home.check();
        check_claims(&home);
    }
    // At the end the server is well: every account that is not lost can be used.
    home.server.with(|w| w.fault = Fault::None);
    apply(&home, &Op::Later);
    for name in ALL {
        let lost = home.server.with(|w| w.lost.contains(name));
        let worked = home.run(&["switch", name]).status.success();
        assert!(worked || lost, "{name} cannot be used any more");
    }
    home.check();
}

/// ALTCTL_CASES=200 cargo test --test simulation: a longer look.
fn cases() -> u32 {
    std::env::var("ALTCTL_CASES").ok().and_then(|n| n.parse().ok()).unwrap_or(12)
}

/// Four of them, so that they use four processors.
macro_rules! simulations {
    ($($name:ident)*) => { proptest! {
        #![proptest_config(ProptestConfig { cases: cases(), failure_persistence: None, max_shrink_iters: 150, ..ProptestConfig::default() })]
        $(#[test] fn $name(ops in prop::collection::vec(op(), 1..25)) { simulate(&ops); })*
    } };
}

simulations! { whatever_happens_no_login_is_lost whatever_happens_2 whatever_happens_3 whatever_happens_4 }

/// Found by the simulations above: bob is at his cap, the login of own is refused, and no answer renews the others.
#[test]
fn it_stays_where_it_is_when_no_other_login_works() {
    use Op::*;
    let crash = |op| Crash(Box::new(op), 0);
    simulate(&[Usage(2, 0, 20), crash(Switch(2)), Refused, Switch(2), Later, crash(Switch(0)), Switch(2), Server(Fault::LostReply), Later, Run, Run]);
}
