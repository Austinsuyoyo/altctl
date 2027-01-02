use altctl::change::{self, Done, Refusal, Wish};
use altctl::config::Config;
use altctl::edit::Change;
use altctl::engine::{self, Mode, Round};
use altctl::files::Paths;
use altctl::lab::{self, Outcome};
use altctl::logins::{From, Login};
use altctl::picture::Picture;
use altctl::platform::{self, Place, Platform};
use altctl::policy::{Block, Verdict};
use altctl::server::Api;
use altctl::{report, status as facts};
use jiff::Timestamp;
use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::{IsTerminal, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

const HELP: &str = "\
altctl - rotate AI agent accounts by rules

  altctl watch          all accounts, live
  altctl status         the same, once
  altctl why            why this account

  altctl login <agent>  add an account, or
                        sign in to it again
  altctl switch <name>  use it until it is empty
  altctl release        end that sooner
  altctl remove <name>  forget its login

  altctl set <name>     change its caps, as JSON
                        from stdin; see README
  altctl revert <name>  end its temporary caps
  altctl undo           take the last set back
  altctl status --json  all of it for a program

  altctl run            switch by the rules
  altctl run --dry-run  only log, change nothing
  altctl check          try the installed
                        agents out
  altctl --version

<agent>  claude, codex, copilot or agy
<name>   the email, or the part before its @.
         When two agents have the same one,
         the agent stands before it:
         altctl switch codex ann
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match command(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("altctl: {e}");
            ExitCode::FAILURE
        }
    }
}

fn command(args: &[&str]) -> Result<(), String> {
    if args.first().is_none_or(|a| *a == "help") || args.iter().any(|a| ["--help", "-h"].contains(a)) {
        print!("{HELP}");
        return Ok(());
    }
    match args {
        ["status"] => status(),
        ["status", "--json"] => answer(facts::all(&paths()?).map_err(Refusal::from)),
        ["set", rest @ ..] => set(rest),
        ["revert", rest @ ..] => revert(rest),
        ["undo", rest @ ..] => undo(rest),
        ["why"] => why(),
        ["watch"] => watch(),
        ["run"] => run(Mode::Act, false),
        ["run", "--once"] => run(Mode::Act, true),
        ["run", "--dry-run"] => run(Mode::Look, false),
        ["run", other, ..] => Err(format!("run takes --dry-run or nothing, not {other:?}")),
        ["login", rest @ ..] => login(rest),
        ["switch", rest @ ..] => switch(rest),
        ["remove", rest @ ..] => remove(rest),
        ["release", rest @ ..] => release(rest),
        ["check", rest @ ..] => check(rest),
        ["--version" | "-V"] => {
            println!("altctl {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        ["status", other, ..] => Err(format!("status takes --json or nothing, not {other:?}")),
        [name @ ("why" | "watch"), other, ..] => Err(format!("{name} takes nothing more, not {other:?}")),
        [other, ..] => Err(format!("there is no command {other:?}. All of them: altctl --help")),
        [] => Ok(()),
    }
}

/// One line for each command, to be copied, with what there is to know about it.
fn lines(all: impl IntoIterator<Item = (String, String)>) -> String {
    let all: Vec<(String, String)> = all.into_iter().collect();
    let width = all.iter().map(|(command, _)| command.chars().count()).max().unwrap_or(0);
    all.iter().map(|(command, about)| format!("\n  {}", format!("{command:<width$}   {about}").trim_end())).collect()
}

/// What a command wants to know when a word is missing or wrong.
fn question(command: &str, wrong: Option<String>) -> String {
    let ask = match command {
        "login" => "sign in to which agent?",
        "switch" => "switch to which account?",
        "remove" => "remove which account?",
        "set" => "set the caps of which account?",
        "revert" => "end the temporary caps of which account?",
        "release" => "end the hold of which agent?",
        _ => "try out which agent?",
    };
    wrong.map_or(ask.into(), |wrong| format!("{wrong}. {}{}", ask[..1].to_uppercase(), &ask[1..]))
}

/// The platform that a word names, or a question with every one that there is.
fn agent(command: &str, word: Option<&&str>) -> Result<&'static dyn Platform, String> {
    word.and_then(|w| platform::find(w)).ok_or_else(|| {
        let each = platform::ALL.iter().map(|p| (platform::command(p.key(), command), String::new()));
        question(command, word.map(|w| format!("there is no agent {w:?}"))) + &lines(each)
    })
}

/// The shortest name that only this account of its platform has.
fn short(login: &Login, all: &[Login]) -> String {
    let names = [login.email.split('@').next().unwrap_or_default(), &login.email];
    let is_one = |name: &&str| !name.is_empty() && all.iter().filter(|l| l.is(name)).count() == 1;
    names.into_iter().find(is_one).unwrap_or(&login.id).to_string()
}

/// The account that the user means: `[agent] <name>`. It stands with its platform, and its id is enough to find it again.
/// An error names the accounts that there are, as commands.
fn account(command: &str, rest: &[&str]) -> Result<(Place, String), String> {
    if let [_, _, other, ..] = rest {
        return Err(format!("{command} takes an agent and a name, not also {other:?}"));
    }
    let paths = paths()?;
    let of = |place: Place| {
        // What is wrong with it shows as soon as the account is used.
        let _ = place.finish_sign_ins();
        let mut logins = place.logins(Timestamp::now()).all;
        logins.sort_by_key(|l| (l.from != From::Live, l.email.to_lowercase()));
        (place, logins)
    };
    let all: Vec<(Place, Vec<Login>)> = platform::used(&paths).map(of).collect();
    let each = |fits: &dyn Fn(&Place, &Login) -> bool| -> Vec<(String, String)> {
        let row = |place: &Place, login: &Login, logins: &[Login]| {
            let about = match login.from {
                _ if !login.usable => "sign in again",
                From::Live => "active",
                From::Store => "",
            };
            (format!("{} {}", place.command(command), short(login, logins)), about.into())
        };
        all.iter().flat_map(|(place, logins)| logins.iter().filter(|l| fits(place, l)).map(|l| row(place, l, logins))).collect()
    };
    // The one in use cannot be removed.
    let can = |login: &Login| command != "remove" || login.from != From::Live;
    let (key, wanted) = match rest {
        [key, wanted] => (Some(*key), Some(*wanted)),
        [wanted] => (None, Some(*wanted)),
        _ => (None, None),
    };
    if let Some(key) = key.filter(|k| platform::find(k).is_none()) {
        return Err(question(command, Some(format!("there is no agent {key:?}"))) + &lines(each(&|_, l| can(l))));
    }
    let here = |place: &Place| key.is_none_or(|k| k == place.platform.key());
    if let Some(wanted) = wanted {
        let logins = all.iter().filter(|(p, _)| here(p)).flat_map(|(p, logins)| logins.iter().map(move |l| (p, l)));
        let found: Vec<(&Place, &Login)> = logins.filter(|(_, l)| l.is(wanted)).collect();
        match found[..] {
            [(place, login)] => return Ok((place.clone(), login.id.clone())),
            [] => {}
            _ => return Err(format!("{wanted:?} is more than one account. Which one?{}", lines(each(&|p, l| here(p) && l.is(wanted))))),
        }
    }
    // Only the agent stands there, or a name that nobody has. An account can have the name of an agent, so that comes first.
    let only = key.or(wanted).and_then(platform::find);
    let rows = each(&|p, l| can(l) && only.is_none_or(|o| o.key() == p.platform.key()));
    if rows.is_empty() {
        let whose = only.map_or("altctl", |o| o.program());
        return Err(match command {
            "remove" => format!("{whose} has no account besides the one in use, and that one stays"),
            _ => format!("{whose} has no account yet: {}", only.map_or("altctl login <agent>".into(), |o| platform::command(o.key(), "login"))),
        });
    }
    let nobody = wanted.filter(|_| key.is_some() || only.is_none()).map(|w| format!("there is no account {w:?}"));
    Err(question(command, nobody) + &lines(rows))
}

fn switch(rest: &[&str]) -> Result<(), String> {
    let (place, id) = account("switch", rest)?;
    let program = place.platform.program();
    let switched = engine::switch(&place, &Api::new(), &id)?;
    println!("active and held: {} ({program})\nuntil it is used up, or: {}", switched.email, place.command("release"));
    // It is the choice of the user, but the owner may count on the rest.
    let verdict = Config::load(&paths()?).ok().and_then(|config| engine::known(&place, &config, &id));
    match verdict {
        Some(v) if v.is_used_up() => println!("It is used up already, so the rules\nchoose another one in a minute."),
        Some(Verdict { block: Some(Block::Cap(minutes)), .. }) => println!("It is at its {} cap already.", report::length(minutes)),
        _ => {}
    }
    if switched.left_behind {
        println!("A {program} that is open goes on\nwith the account of before. Restart it.");
    }
    Ok(())
}

/// For another program: one JSON object on stdout, also when it did not work.
fn answer(what: Result<serde_json::Value, Refusal>) -> Result<(), String> {
    let (json, error) = match what {
        Ok(json) => (json, None),
        Err(Refusal { code, why }) => (serde_json::json!({ "schema": facts::SCHEMA, "error": { "code": code, "message": why } }), Some(why)),
    };
    println!("{json}");
    error.map_or(Ok(()), Err)
}

/// The platform as it is after a change, so that nobody has to ask again.
fn changed(place: &Place, done: Done, saved: bool) -> serde_json::Value {
    let now = Timestamp::now();
    serde_json::json!({
        "schema": facts::SCHEMA,
        "altctl": env!("CARGO_PKG_VERSION"),
        "saved": saved && done.changed,
        "changed": done.changed,
        "revision": done.rules.revision(now),
        "platform": facts::platform(place, &done.rules, now),
    })
}

#[derive(Default)]
struct Options<'a> {
    words: Vec<&'a str>,
    given: Vec<&'a str>,
    revision: Option<&'a str>,
}

/// `known`: the options of this command that stand alone. Every one of these commands takes `--revision <text>` too.
fn options<'a>(command: &str, rest: &[&'a str], known: &[&str]) -> Result<Options<'a>, String> {
    let mut all = Options::default();
    let mut rest = rest.iter();
    while let Some(word) = rest.next() {
        match *word {
            "--revision" => all.revision = Some(*rest.next().ok_or("--revision needs the one that `altctl status --json` says")?),
            option if known.contains(&option) => all.given.push(option),
            option if option.starts_with('-') => {
                let known: Vec<&str> = known.iter().copied().chain(["--revision"]).collect();
                return Err(format!("{command} takes {}, not {option:?}", known.join(", ")));
            }
            word => all.words.push(word),
        }
    }
    Ok(all)
}

/// More than any change needs.
const LONGEST: u64 = 64 << 10;

fn set(rest: &[&str]) -> Result<(), String> {
    let Options { words, given, revision } = options("set", rest, &["--until-reset", "--dry-run"])?;
    let (until_reset, dry) = (given.contains(&"--until-reset"), given.contains(&"--dry-run"));
    answer((|| {
        let (place, id) = account("set", &words)?;
        if std::io::stdin().is_terminal() {
            let example = format!("echo '{{\"weekly\": 80}}' | {} {id}", place.command("set"));
            return Err(Refusal::from(format!("set reads the change as JSON from stdin:\n  {example}")));
        }
        let mut text = Vec::new();
        std::io::stdin().take(LONGEST).read_to_end(&mut text).map_err(|e| format!("stdin: {e}"))?;
        let change = Change::parse(&text)?;
        let done = change::set(&paths()?, &Wish { place: &place, id: &id, revision }, &change, until_reset, dry)?;
        Ok(changed(&place, done, !dry))
    })())
}

fn revert(rest: &[&str]) -> Result<(), String> {
    let Options { words, revision, .. } = options("revert", rest, &[])?;
    answer((|| {
        let (place, id) = account("revert", &words)?;
        let done = change::revert(&paths()?, &Wish { place: &place, id: &id, revision })?;
        Ok(changed(&place, done, true))
    })())
}

fn undo(rest: &[&str]) -> Result<(), String> {
    let Options { words, revision, .. } = options("undo", rest, &[])?;
    if let Some(other) = words.first() {
        return Err(format!("undo takes --revision or nothing, not {other:?}"));
    }
    answer(change::undo(&paths()?, revision).map(|(place, done)| changed(&place, done, true)))
}

fn remove(rest: &[&str]) -> Result<(), String> {
    let (place, id) = account("remove", rest)?;
    println!("removed: {} ({})", place.remove(&id)?, place.platform.program());
    Ok(())
}

fn release(rest: &[&str]) -> Result<(), String> {
    let paths = paths()?;
    let places: Vec<Place> = match rest {
        [] => platform::used(&paths).collect(),
        [key] => vec![paths.at(agent("release", Some(key))?)],
        [_, other, ..] => return Err(format!("release takes one agent, not also {other:?}")),
    };
    let held: Vec<(Place, String)> = places.into_iter().filter_map(|p| engine::held(&p).map(|id| (p, id))).collect();
    let name = |place: &Place, id: &str| {
        let all = place.logins(Timestamp::now()).all;
        all.iter().find(|l| l.id == id).map_or_else(|| id.to_string(), |l| short(l, &all))
    };
    match &held[..] {
        [] => println!("no account is held: the rules choose already"),
        [(place, id)] => {
            let name = name(place, id);
            engine::release(place)?;
            println!("{name} is not held any more:\nthe rules choose again ({})", place.platform.program());
        }
        _ => return Err(question("release", None) + &lines(held.iter().map(|(p, id)| (p.command("release"), format!("holds {}", name(p, id)))))),
    }
    Ok(())
}

fn paths() -> Result<Paths, String> {
    let home = std::env::var_os("HOME").filter(|h| Path::new(h).is_absolute()).ok_or("HOME is not set")?;
    Ok(Paths::under(Path::new(&home)))
}

/// `known`: problems that were already printed.
fn warn(round: &Round, known: &[String]) {
    let key = round.place.platform.key();
    for problem in round.problems.iter().chain(&round.broken).filter(|p| !known.contains(p)) {
        eprintln!("altctl: {key}: {problem}");
    }
    for (id, error) in &round.asked {
        if let Some(error) = error {
            eprintln!("altctl: {key}: {}: {error}", report::name(&round.names, id));
        }
    }
}

fn look() -> Result<(Config, Vec<Round>), String> {
    let paths = paths()?;
    let config = Config::load(&paths)?;
    let rounds = Picture::rounds(&paths, &config, &Api::new())?;
    rounds.iter().for_each(|r| warn(r, &[]));
    Ok((config, rounds))
}

fn color() -> bool {
    std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none()
}

fn status() -> Result<(), String> {
    let (config, rounds) = look()?;
    let now = rounds.first().map_or_else(jiff::Timestamp::now, |r| r.now);
    let size = std::io::stdout().is_terminal().then(|| crossterm::terminal::size().ok()).flatten();
    let width = size.map_or(40, |s| usize::from(s.0).max(1));
    print!("{}", Picture::new(rounds, config).screen(width, now, color()).text());
    Ok(())
}

fn watch() -> Result<(), String> {
    if !std::io::stdout().is_terminal() {
        return Err("watch needs a terminal. For a file or a pipe: altctl status".into());
    }
    altctl::watch::run(paths()?, Api::new(), color()).map_err(|e| format!("watch: {e}"))
}

fn check(rest: &[&str]) -> Result<(), String> {
    let paths = paths()?;
    match rest {
        [] => {
            let places: Vec<Place> = platform::used(&paths).filter(lab::can_check).collect();
            if places.is_empty() {
                return Err("there is no agent here that altctl can try out".into());
            }
            println!("this takes up to a minute; no real login is used");
            // Every one of them, also after one that failed.
            let failed: Vec<String> = places.iter().filter_map(|p| try_out(p).err()).collect();
            if failed.is_empty() { Ok(()) } else { Err(failed.join("\naltctl: ")) }
        }
        ["--accept"] => {
            let each = platform::used(&paths).filter(lab::can_check).map(|p| (format!("{} --accept", p.command("check")), String::new()));
            Err(format!("accept the installed version of which agent?{}", lines(each)))
        }
        [key] => {
            let place = paths.at(agent("check", Some(key))?);
            println!("this takes some seconds; no real login is used");
            try_out(&place)
        }
        [key, "--accept"] => {
            let place = paths.at(agent("check", Some(key))?);
            println!("altctl switches with {} {}", place.platform.program(), lab::accept(&place)?);
            Ok(())
        }
        [_, other, ..] => Err(format!("check takes an agent and --accept, not {other:?}")),
    }
}

fn try_out(place: &Place) -> Result<(), String> {
    let check = lab::check(place)?;
    println!("{}", check.said.trim_end());
    let program = place.platform.program();
    match check.outcome {
        Outcome::Failed => Err(format!("{program}: no switches until this is fixed, or: {} --accept", place.command("check"))),
        Outcome::NotPossible => Err(format!("{program}: this computer cannot try it out; altctl goes on")),
        _ => Ok(()),
    }
}

fn why() -> Result<(), String> {
    let (config, rounds) = look()?;
    for (i, round) in rounds.iter().enumerate() {
        if rounds.len() > 1 {
            println!("{}{}", if i > 0 { "\n" } else { "" }, round.place.platform.program());
        }
        println!("{}\n  {}\n", report::headline(&round.decision, &round.names), report::why(round.decision.why));
        println!("in order of preference:");
        for (i, v) in round.decision.verdicts.iter().enumerate() {
            println!("{}. {}\n   {}", i + 1, report::name(&round.names, &v.id), report::state(v));
            if let Some(temporary) = round.temporary.get(&v.id) {
                println!("   temporary caps until {}", report::day(temporary.ends_at, &config.calendar.tz));
            }
        }
    }
    Ok(())
}

fn login(rest: &[&str]) -> Result<(), String> {
    let paths = paths()?;
    // Nobody shall sign in to the wrong one because of a word that is missing.
    let place = paths.at(agent("login", rest.first())?);
    let email = place.sign_in(&rest[1..], || {
        println!("The active account does not change.\nOpen the link in a private window and\nsign in as the account to add.\n");
    })?;
    println!("signed in: {email} ({})", place.platform.program());
    let all = place.logins(Timestamp::now()).all;
    let key = place.platform.key();
    // With a second account the caps begin to count, also for the first one.
    if let Some(config) = Config::load(&paths).ok().filter(|_| all.len() > 1) {
        let nameless: String = all.iter().filter(|l| !config.names(key, &l.email)).map(|l| format!("\n  {}", l.email)).collect();
        if !nameless.is_empty() {
            println!(
                "\nThese have the caps of [default], until they\nhave an entry with platform = \"{key}\" in\n{}:{nameless}",
                paths.config.display()
            );
        }
    }
    Ok(())
}

/// What `run` printed about a platform, so that it says everything once.
#[derive(Default)]
struct Told {
    line: String,
    problem: String,
    known: Vec<String>,
}

fn run(mode: Mode, once: bool) -> Result<(), String> {
    let paths = paths()?;
    let mut rules = Config::load(&paths)?;
    let api = Api::new();
    let mut told: BTreeMap<&str, Told> = BTreeMap::new();
    let mut last_problem = String::new();
    let mut alive = None;
    println!("altctl {}{}", env!("CARGO_PKG_VERSION"), if mode == Mode::Look { " dry run: changes no login" } else { "" });
    loop {
        let mut problem = String::new();
        // Somebody who only looks for it can have it for a moment, so it tries again in the next round.
        if mode == Mode::Act && alive.is_none() {
            alive = facts::running(&paths);
        }
        // A broken edit keeps the last good rules.
        match Config::load(&paths) {
            Ok(new) => rules = new,
            Err(e) => problem = e,
        }
        if problem != last_problem && !problem.is_empty() {
            eprintln!("altctl: {problem}");
        }
        let mut worked = problem.is_empty();
        for place in platform::used(&paths) {
            worked &= turn(&place, &rules, &api, mode, told.entry(place.platform.key()).or_default());
        }
        if mode == Mode::Act
            && let Err(e) = facts::note_round(&paths)
        {
            eprintln!("altctl: {e}");
        }
        if once {
            return if worked { Ok(()) } else { Err("the round failed".into()) };
        }
        last_problem = problem;
        thread::sleep(Duration::from_secs(60));
    }
}

/// One round of one platform. Trouble in it does not stop the others. False: it did not work.
fn turn(place: &Place, rules: &Config, api: &Api, mode: Mode, told: &mut Told) -> bool {
    let key = place.platform.key();
    let mut problem = String::new();
    if mode == Mode::Act {
        match lab::ensure(place) {
            Ok(None) => {}
            Ok(Some(check)) => {
                println!("checked {} {}: {:?}", place.platform.program(), check.version, check.outcome);
                if check.outcome != Outcome::Passed {
                    eprintln!("{}", check.said.trim_end());
                }
            }
            Err(e) => problem = e,
        }
    }
    match engine::round(place, rules, api, mode) {
        Ok(round) => {
            warn(&round, &told.known);
            let name = |id: Option<&str>| id.map_or("none", |id| report::name(&round.names, id)).to_string();
            let active = name(round.logins.active.as_deref());
            let line = match &round.moved_to {
                Some(id) => format!("{key}: moved from {active} to {} ({})", name(Some(id)), report::why(round.decision.why)),
                None => format!("{key}: active {active}: {} ({})", report::headline(&round.decision, &round.names), report::why(round.decision.why)),
            };
            for id in &round.reset {
                println!("{key}: spent a saved limit reset of {}", name(Some(id)));
            }
            let changed = line != told.line || !round.reset.is_empty();
            if changed {
                println!("{line}");
                if round.moved_to.is_some() && round.left_behind {
                    println!("{key}: a {} that is open goes on with the account of before", place.platform.program());
                }
            }
            if (changed || !round.asked.is_empty())
                && let Err(e) = record(mode, &round)
            {
                problem = format!("record: {e}");
            }
            told.line = line;
            told.known = round.problems;
        }
        Err(e) => problem = e,
    }
    if problem != told.problem && !problem.is_empty() {
        eprintln!("altctl: {key}: {problem}");
    }
    told.problem = problem;
    told.problem.is_empty()
}

/// One row for each new fact, to judge the rules afterwards.
fn record(mode: Mode, round: &Round) -> std::io::Result<()> {
    let row = serde_json::json!({ "at": round.now, "active": round.logins.active, "moved_to": round.moved_to, "reset": round.reset, "decision": round.decision });
    let path = round.place.state.join(if mode == Mode::Look { "dry-run.jsonl" } else { "run.jsonl" });
    // Some days of rows, twice.
    if fs::metadata(&path).is_ok_and(|m| m.len() > 4 << 20) {
        fs::rename(&path, path.with_extension("jsonl.old"))?;
    }
    let mut file = OpenOptions::new().append(true).create(true).mode(0o600).open(path)?;
    file.write_all(format!("{row}\n").as_bytes())
}
