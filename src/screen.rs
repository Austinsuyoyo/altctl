//! The picture of `status` and `watch`, for any width and height.
//!
//! Every platform has a section, and every account the whole width: its name, its state and how long its login
//! lasts, then its limits below each other, then what else there is to know, one line each. Few words, because the same ones stand there for
//! every account. A full bar means that the cap is reached, whatever the cap is. Grey is a colour here and not the
//! "dim" of terminals, because some draw that half transparent, and then a line falls apart into beads.

use crate::config::Auto;
use crate::grants::{Grant, Kind};
use crate::panel::{Action, Button, Page, Panel, Wanted, Who};
use crate::platform::command;
use crate::policy::{Block, Decision, Limit, Verdict, Why};
use crate::report::{cut, day, kind, length, name};
use jiff::civil::Time;
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use std::collections::BTreeMap;

/// A login that ends so soon is yellow. Early enough to ask the owner.
const REMIND: SignedDuration = SignedDuration::from_hours(3 * 24);

const PLAIN: &str = "0";
const NAME: &str = "1";
const GREY: &str = "38;5;245";
/// For accounts that cannot be used now.
const OFF: &str = "38;5;242";
const TRACK: &str = "38;5;239";
const ACTIVE: &str = "1;36";
const EDGE: &str = "36";
const NOTE: &str = "33";
const ALERT: &str = "1;31";
const GOOD: &str = "32";
const BUTTON: &str = "38;5;253;48;5;239";
/// The button that Enter presses.
const CHOSEN: &str = "1;30;46";
/// The same, when it cannot be undone.
const RISKY: &str = "1;97;41";
const DEAD: &str = "38;5;242;48;5;236";
const ON: &str = "1;30;42";

const RULE: &str = "Uses a saved full reset by itself when 7d is at 100% and does not reset within the hour. Fable resets wait for you.";

/// The accounts of one platform.
pub struct Section<'a> {
    pub key: &'static str,
    pub program: &'a str,
    /// One is open that goes on with the account from before the last switch.
    pub left_behind: bool,
    pub decision: &'a Decision,
    pub active: Option<&'a str>,
    pub names: &'a BTreeMap<String, String>,
    /// Shown only at an account without rules: with them, the caps say more.
    pub plans: &'a BTreeMap<String, String>,
    /// When an account must sign in again, however often its token is renewed.
    pub login_ends: &'a BTreeMap<String, Timestamp>,
    /// When the caps end that take the place of the ones in the config.
    pub temporary: &'a BTreeMap<String, Timestamp>,
    pub saved: &'a BTreeMap<String, Vec<Grant>>,
    pub auto: &'a BTreeMap<String, Auto>,
    /// Something is wrong with altctl itself.
    pub alert: Option<&'a str>,
}

pub struct Screen<'a> {
    pub sections: Vec<Section<'a>>,
    pub now: Timestamp,
    pub tz: &'a TimeZone,
    pub width: usize,
    pub color: bool,
}

/// How much a low window leaves out.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Room {
    Full,
    /// No free line below the name of a platform.
    Close,
    /// Accounts that cannot be used take one line.
    Short,
    /// And nothing stands between the accounts.
    Tight,
}

/// What a terminal shows, and what can be pressed in it.
#[derive(Debug, Default)]
pub struct View {
    pub lines: Vec<String>,
    pub buttons: Vec<Button>,
}

#[derive(Clone)]
struct Piece {
    style: &'static str,
    text: String,
    action: Option<Action>,
}

/// Pieces of text, each with its style.
#[derive(Clone, Default)]
struct Line(Vec<Piece>);

impl Line {
    fn of(style: &'static str, text: impl Into<String>) -> Line {
        Line::default().and(style, text)
    }

    fn and(mut self, style: &'static str, text: impl Into<String>) -> Line {
        self.0.push(Piece { style, text: text.into(), action: None });
        self
    }

    /// Makes all of it one button.
    fn press(mut self, action: &Action) -> Line {
        self.0.iter_mut().for_each(|p| p.action = Some(action.clone()));
        self
    }

    fn join(mut self, other: Line) -> Line {
        self.0.extend(other.0);
        self
    }

    fn len(&self) -> usize {
        self.0.iter().map(|p| p.text.chars().count()).sum()
    }

    fn pad(self, width: usize) -> Line {
        let missing = width.saturating_sub(self.len());
        self.and(PLAIN, " ".repeat(missing))
    }

    /// Puts `right` at the right end, one space away at least. The left side gives way.
    fn ends(self, right: Line, width: usize) -> Line {
        if right.len() == 0 {
            return self.fit(width);
        }
        let room = width.saturating_sub(right.len());
        self.fit(room.saturating_sub(1)).pad(room).join(right)
    }

    fn fit(self, width: usize) -> Line {
        if self.len() <= width {
            return self;
        }
        let mut left = width;
        let mut out = Line::default();
        for piece in self.0 {
            let n = piece.text.chars().count();
            if n >= left {
                // The rest does not fit, so this piece ends with a mark.
                let text = if left == 0 { String::new() } else { piece.text.chars().take(left - 1).chain(['~']).collect() };
                out.0.push(Piece { text, ..piece });
                break;
            }
            left -= n;
            out.0.push(piece);
        }
        out
    }

    fn show(&self, color: bool) -> String {
        let piece = |Piece { style, text, action }: &Piece| {
            // The colour of a button also fills its spaces.
            if color && action.is_some() && *style != PLAIN {
                return format!("\x1b[{style}m{text}\x1b[0m");
            }
            if color && *style != PLAIN && !text.trim().is_empty() { format!("\x1b[{style}m{text}\x1b[0m") } else { text.clone() }
        };
        self.0.iter().map(piece).collect::<String>().trim_end().to_string()
    }

    /// Pieces beside each other with the same action are one button.
    fn buttons(&self, y: usize) -> Vec<Button> {
        let (mut x, mut out) = (0, Vec::<Button>::new());
        for piece in &self.0 {
            let end = x + piece.text.chars().count();
            if let Some(action) = piece.action.clone().filter(|_| end > x) {
                match out.last_mut() {
                    Some(b) if b.x.end == x && b.action == action => b.x.end = end,
                    _ => out.push(Button { action, x: x..end, y }),
                }
            }
            x = end;
        }
        out
    }
}

/// Breaks a text at spaces.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= width => *line += &format!(" {word}"),
            _ => lines.push(cut(word, width.max(1))),
        }
    }
    lines
}

/// "5d 22h", "3h 20m", "5m"
fn left(from: Timestamp, to: Timestamp) -> String {
    let minutes = (to.duration_since(from).as_secs() / 60).max(0);
    match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
        (0, 0, m) => format!("{m}m"),
        (0, h, m) => format!("{h}h {m:02}m"),
        (d, h, _) => format!("{d}d {h}h"),
    }
}

/// Only the largest part of it: "5d", "3h", "5m"
fn about(from: Timestamp, to: Timestamp) -> String {
    left(from, to).split(' ').next().unwrap_or_default().to_string()
}

impl Section<'_> {
    fn is_active(&self, v: &Verdict) -> bool {
        self.active == Some(v.id.as_str())
    }

    fn is_off(&self, v: &Verdict) -> bool {
        v.block.is_some() && !self.is_active(v)
    }

    /// The account that takes over when the active one reaches its cap.
    fn next(&self) -> Option<&str> {
        if self.decision.why == Why::ByHand {
            return None;
        }
        let others = || self.decision.verdicts.iter().filter(|v| v.block.is_none() && !self.is_active(v));
        others().find(|v| v.has_room()).or_else(|| others().next()).map(|v| v.id.as_str())
    }

    fn reason(v: &Verdict) -> String {
        match v.block {
            // The end of the login says it.
            None | Some(Block::LoginNeeded) => String::new(),
            Some(Block::Manual) => "manual".into(),
            Some(Block::NoReading) => "usage unknown".into(),
            Some(Block::StaleReading) => "usage too old".into(),
            Some(Block::Cap(minutes)) => format!("{} cap", length(minutes)),
        }
    }

    fn state(&self, v: &Verdict) -> Line {
        if self.is_off(v) {
            return Line::of(OFF, Self::reason(v));
        }
        let mut words = Vec::new();
        if self.is_active(v) {
            words.push((ACTIVE, "active".to_string()));
        } else if self.next() == Some(&v.id) {
            words.push((GREY, "next".into()));
        }
        if let Some(plan) = self.plans.get(&v.id).filter(|_| v.week.is_empty()) {
            words.push((GREY, plan.clone()));
        }
        if !Self::reason(v).is_empty() {
            words.push((ALERT, Self::reason(v)));
        }
        let mut line = Line::default();
        for (i, (style, word)) in words.into_iter().enumerate() {
            line = if i == 0 { line } else { line.and(GREY, " · ") }.and(style, word);
        }
        line
    }

    /// Only what is not as usual.
    fn message(&self, now: Timestamp) -> Option<String> {
        // Nobody can take over: say when that ends.
        let free = self.decision.verdicts.iter().filter_map(|v| Some((v.free_at(now)?, name(self.names, &v.id)))).min();
        let first = free.map(|(at, who)| format!("all at a cap, {who} in {}", left(now, at)));
        match (&self.decision.switch_to, self.decision.why) {
            (Some(id), Why::WaitOnFallback) => Some(format!("all at a cap, goes to {}", name(self.names, id))),
            (Some(id), _) => Some(format!("goes to {} in a minute", name(self.names, id))),
            (None, Why::Held) => Some(format!("held, until: {}", command(self.key, "release"))),
            (None, Why::WaitOnFallback) => first.or(Some("none may be used, waits on fallback".into())),
            (None, Why::Stuck) if self.decision.verdicts.len() == 1 => Some(format!("add another: {}", command(self.key, "login"))),
            (None, Why::Stuck) => first.or(Some("no account may be used".into())),
            _ => None,
        }
    }

    /// The active one, the next one, the others that can be used, the rest.
    fn in_order(&self) -> Vec<&Verdict> {
        let mut accounts: Vec<&Verdict> = self.decision.verdicts.iter().collect();
        accounts.sort_by_key(|v| (!self.is_active(v), self.next() != Some(&v.id), v.block.is_some()));
        accounts
    }

    /// What stands above the accounts.
    fn notes(&self, width: usize, now: Timestamp) -> Vec<Line> {
        let mut lines: Vec<Line> = self.message(now).map(|m| margin(Line::of(GREY, m).fit(width))).into_iter().collect();
        if self.left_behind {
            let text = format!("restart {}: an open one still uses the account of before", self.program);
            lines.extend(wrap(&text, width).into_iter().map(|l| margin(Line::of(NOTE, l))));
        }
        lines.extend(self.alert.iter().flat_map(|a| wrap(a, width)).map(|l| margin(Line::of(ALERT, l))));
        lines
    }
}

impl<'a> Screen<'a> {
    fn meter(&self, m: &Limit, width: usize, off: bool) -> Line {
        let share = m.used / m.cap;
        let color = match share {
            _ if off => OFF,
            1.0.. => "31",
            0.8.. => "33",
            _ => "32",
        };
        let bold = match color {
            "31" => "1;31",
            "33" => "1;33",
            "32" => "1;32",
            _ => OFF,
        };
        let grey = if off { OFF } else { GREY };
        let number = Line::of(bold, format!("{:>3.0}", m.used));
        let number = if m.cap < 95.0 { number.and(grey, format!("/{:.0}%", m.cap)) } else { number.and(bold, "%") };
        let time = m.resets_at.filter(|at| *at > self.now && width >= 28).map_or(String::new(), |at| left(self.now, at));
        let times = if width >= 28 { 8 } else { 0 };
        let bar = width.saturating_sub(4 + 1 + 7 + times);
        let filled = match (share * bar as f64).round() as usize {
            _ if m.used <= 0.0 => 0,
            _ if share >= 1.0 => bar,
            // Something is used, and something is left.
            n => n.clamp(1, bar.saturating_sub(1).max(1)).min(bar),
        };
        let track = if self.color { "━" } else { "─" };
        let line = Line::of(grey, format!("{:<4}", length(m.minutes))).and(color, "━".repeat(filled)).and(TRACK, track.repeat(bar - filled));
        line.and(PLAIN, " ").join(number).ends(Line::of(grey, time), width)
    }

    /// Not a button when there is no action: then it only shows that there could be one.
    fn button(&self, label: &str, action: Option<Action>, chosen: &'static str, panel: &Panel) -> Line {
        let focus = action.is_some() && panel.focus == action;
        let text = match (self.color, focus) {
            (true, _) => format!(" {label} "),
            (false, true) => format!(">{label}<"),
            (false, false) => format!("[{label}]"),
        };
        match action {
            Some(action) => Line::of(if focus { chosen } else { BUTTON }, text).press(&action),
            None => Line::of(DEAD, if self.color { text } else { format!("({label})") }),
        }
    }

    /// The saved resets of an account, the first of every kind with a button. The question behind it says the rest.
    fn resets(&self, s: &Section, id: &str, width: usize, panel: Option<&Panel>) -> Vec<Line> {
        let saved = s.saved.get(id).map_or(&[][..], Vec::as_slice);
        let row = |which: Kind| {
            let first = saved.iter().find(|g| g.kind == which)?;
            let left = saved.iter().filter(|g| g.kind == which).map(|g| g.left).sum::<i64>();
            let label = kind(which).trim_end_matches(" reset");
            let ask = Action::Ask(Wanted { who: Who { platform: s.key, account: id.into() }, grant: first.id.clone() });
            let mut line = panel.map_or_else(|| Line::of(NOTE, label), |p| self.button(label, Some(ask), CHOSEN, p));
            if left > 1 {
                line = line.and(GREY, format!("  {left}x"));
            }
            if !first.usable_now {
                line = line.and(GREY, "  not now");
            }
            Some(line.ends(Line::of(GREY, first.ends_at.map_or(String::new(), |at| about(self.now, at))), width))
        };
        [Kind::Full, Kind::Fable].into_iter().filter_map(row).collect()
    }

    /// How long the login lasts.
    fn login(&self, s: &Section, v: &Verdict) -> Line {
        let ends = s.login_ends.get(&v.id).copied();
        // The server can also refuse it before its time.
        if v.block == Some(Block::LoginNeeded) || ends.is_some_and(|at| at <= self.now) {
            return Line::of(if s.is_active(v) { ALERT } else { NOTE }, "login ended");
        }
        let Some(ends) = ends else { return Line::default() };
        let style = match ends.duration_since(self.now) <= REMIND {
            true => NOTE,
            false if s.is_off(v) => OFF,
            false => GREY,
        };
        Line::of(style, format!("login {}", about(self.now, ends)))
    }

    /// What there is to know about an account besides its usage and its login, one line each. New facts belong here.
    fn facts(&self, s: &Section, v: &Verdict, width: usize, panel: Option<&Panel>) -> Vec<Line> {
        let ends = s.temporary.get(&v.id).filter(|at| **at > self.now);
        let caps = ends.map(|at| Line::of(NOTE, "temporary caps").ends(Line::of(GREY, left(self.now, *at)), width));
        caps.into_iter().chain(self.resets(s, &v.id, width, panel)).collect()
    }

    fn block(&self, s: &Section, v: &Verdict, room: Room, panel: Option<&Panel>) -> Vec<Line> {
        let off = s.is_off(v);
        let edge = || if s.is_active(v) { Line::of(EDGE, "▌").and(PLAIN, " ") } else { Line::of(PLAIN, "  ") };
        let inner = self.inner();
        let unknown = matches!(v.block, Some(Block::LoginNeeded | Block::NoReading));
        let mut state = s.state(v);
        if off && room > Room::Close && !unknown && inner >= 46 {
            let free = v.blocking().and_then(|l| l.resets_at);
            state = state.join(free.map_or(Line::default(), |at| Line::of(OFF, format!(" · {}", left(self.now, at)))));
        }
        if state.len() > 0 {
            state = Line::of(if off { OFF } else { GREY }, " · ").join(state);
        }
        let login = self.login(s, v);
        // The name gives way before the state does.
        let short = cut(name(s.names, &v.id), inner.saturating_sub(state.len() + login.len() + 1).max(8));
        let label = Line::of(if off { OFF } else { NAME }, short).join(state);
        let mut lines = vec![edge().join(label.ends(login, inner))];
        if !unknown && !(off && room > Room::Close) {
            lines.extend(v.limits.iter().map(|m| edge().join(self.meter(m, inner, off))));
        }
        lines.extend(self.facts(s, v, inner, panel).into_iter().map(|l| edge().join(l)));
        lines
    }

    /// The width between the margins.
    fn inner(&self) -> usize {
        self.width.saturating_sub(4)
    }

    /// The first lines of every page.
    fn head(&self, title: &str, clock: &str) -> Vec<Line> {
        let inner = self.inner();
        let clock = Line::of(GREY, self.now.to_zoned_datetime(self.tz.clone()).strftime(clock).to_string());
        vec![margin(Line::of(GREY, title).ends(clock, inner))]
    }

    /// What is wrong, on a page without sections.
    fn alerts(&self) -> impl Iterator<Item = Line> {
        let inner = self.inner();
        self.sections.iter().filter_map(|s| s.alert).flat_map(move |a| wrap(a, inner)).map(|l| margin(Line::of(ALERT, l)))
    }

    /// The accounts of every platform in the order of their names: a row must not move away from under a finger.
    fn by_name<'s, T>(&'s self, rows: impl Fn(&'s Section<'a>) -> Vec<(&'s str, T)>) -> Vec<(&'s Section<'a>, &'s str, T)> {
        let mut all = Vec::new();
        for s in &self.sections {
            let mut rows: Vec<_> = rows(s).into_iter().map(|(id, row)| (s, id, row)).collect();
            rows.sort_by_key(|r| (name(s.names, r.1), r.1));
            all.extend(rows);
        }
        all
    }

    /// What came of the last action. It has a place of its own, so that no button moves away from under a finger.
    fn news(&self, panel: &Panel) -> Vec<Line> {
        let (style, text) = match (&panel.said, panel.waits) {
            (Some(Ok(text)), _) => (GOOD, text.clone()),
            (Some(Err(text)), _) => (ALERT, text.clone()),
            (None, Some(text)) => (NOTE, format!("{text} ...")),
            (None, None) => return vec![Line::default()],
        };
        wrap(&text, self.inner()).into_iter().map(|l| margin(Line::of(style, l))).collect()
    }

    /// The 7d caps of every account from its last reset to the next one. What holds now is bold.
    fn weeks(&self) -> Vec<Line> {
        let inner = self.inner();
        let rows = self.by_name(|s| s.decision.verdicts.iter().filter(|v| !v.week.is_empty()).map(|v| (v.id.as_str(), v)).collect());
        let rows: Vec<(&str, &Verdict)> = rows.into_iter().map(|(s, id, v)| (name(s.names, id), v)).collect();
        let longest = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
        // Below the name when there is little room beside it.
        let beside = inner >= longest + 36;
        let indent = if beside { longest + 2 } else { 2 };
        let mut lines = Vec::new();
        for (name, v) in rows {
            let mut line = Line::of(PLAIN, name);
            if !beside {
                lines.push(std::mem::take(&mut line));
            }
            let mut stages: Vec<(String, f64)> = Vec::new();
            let mut now = 0;
            for stage in &v.week {
                if stages.last().is_none_or(|s| s.1 != stage.caps.weekly) {
                    let from = stage.from.to_zoned_datetime(self.tz.clone());
                    let from = match stage.from == Timestamp::MIN {
                        true => String::new(),
                        false => from.strftime(if from.time() == Time::midnight() { "%a " } else { "%a %H:%M " }).to_string(),
                    };
                    stages.push((format!("{from}{:.0}%", stage.caps.weekly), stage.caps.weekly));
                }
                now = if stage.from <= self.now { stages.len() - 1 } else { now };
            }
            for (i, (text, _)) in stages.into_iter().enumerate() {
                if line.len() > indent && line.len() + 2 + text.len() > inner {
                    lines.push(std::mem::take(&mut line));
                }
                line = if line.len() > indent { line.and(PLAIN, "  ") } else { line.pad(indent) };
                line = line.and(if i == now { NAME } else { GREY }, text);
            }
            lines.push(line);
        }
        lines.into_iter().map(|l| margin(l.fit(inner))).collect()
    }

    /// For which accounts altctl spends full resets by itself, then the caps of the week, then when the logins end.
    /// `apart`: with a free line between the accounts. `more`: how many of the other parts there is room for.
    fn settings(&self, clock: &str, panel: &Panel, apart: bool, more: usize) -> Vec<Line> {
        let inner = self.inner();
        let mut lines = self.head("altctl · settings", clock);
        lines.extend(self.alerts());
        lines.extend([Line::default(), margin(Line::of(NAME, "Auto full reset"))]);
        lines.extend(wrap(RULE, inner).into_iter().map(|l| margin(Line::of(GREY, l))));
        let rows = self.by_name(|s| s.auto.iter().map(|(id, auto)| (id.as_str(), *auto)).collect());
        for (i, (s, id, auto)) in rows.into_iter().enumerate() {
            let name = name(s.names, id);
            let action = Action::Auto(Who { platform: s.key, account: id.into() });
            let focus = panel.focus.as_ref() == Some(&action);
            let (style, text) = match (auto, self.color) {
                (Auto::Never(_), _) => (OFF, "never"),
                (Auto::On, true) => (ON, "  on "),
                (Auto::Off, true) => (BUTTON, " off "),
                (Auto::On, false) => (ON, "[ on]"),
                (Auto::Off, false) => (BUTTON, "[off]"),
            };
            let edge = if focus { Line::of(EDGE, "▌").and(PLAIN, " ") } else { Line::of(PLAIN, "  ") };
            let row = Line::of(style, text).and(PLAIN, "  ");
            let row = match auto {
                Auto::Never(cap) => row.and(OFF, format!("{name}  7d cap is {cap:.0}%")).fit(inner),
                _ => row.and(if focus { NAME } else { PLAIN }, name).fit(inner).pad(inner).press(&action),
            };
            lines.extend((i == 0 || apart).then(Line::default));
            lines.push(edge.join(row));
        }
        let ends = self.by_name(|s| s.login_ends.iter().map(|(id, at)| (id.as_str(), *at)).collect());
        let weeks = self.weeks();
        if more > 0 && !weeks.is_empty() {
            lines.extend([Line::default(), margin(Line::of(NAME, "7d caps")), Line::default()]);
            lines.extend(weeks);
        }
        if more > 1 && !ends.is_empty() {
            lines.extend([Line::default(), margin(Line::of(NAME, "Login ends")), Line::default()]);
            let row = |(s, id, at): (&Section, &str, Timestamp)| {
                let style = if at.duration_since(self.now) <= REMIND { NOTE } else { GREY };
                margin(Line::of(PLAIN, name(s.names, id)).ends(Line::of(style, day(at, self.tz)), inner.min(48)))
            };
            lines.extend(ends.into_iter().map(row));
        }
        lines
    }

    /// What a reset would do, before it is spent.
    fn ask(&self, clock: &str, wanted: &Wanted, panel: &Panel) -> Vec<Line> {
        let inner = self.inner();
        let edge = |l: Line| Line::of(EDGE, "▌").and(PLAIN, " ").join(l);
        let Some(s) = self.sections.iter().find(|s| s.key == wanted.who.platform) else { return Vec::new() };
        let who = name(s.names, &wanted.who.account);
        let back = |label: &str| self.button(label, Some(Action::Back), CHOSEN, panel);
        let mut lines = self.head("altctl", clock);
        lines.extend(self.alerts());
        lines.push(Line::default());
        let mut say = |style: &'static str, text: &str| lines.extend(wrap(text, inner).into_iter().map(|l| edge(Line::of(style, l))));
        let Some(grant) = s.saved.get(&wanted.who.account).into_iter().flatten().find(|g| g.id == wanted.grant) else {
            say(NAME, &format!("This reset of {who} is not there any more."));
            lines.extend([edge(Line::default()), edge(back("Back").fit(inner))]);
            return lines;
        };
        say(NAME, &format!("Use the {} of {who}?", kind(grant.kind).replace("Full", "full")));
        say(PLAIN, "");
        let of_account = || s.decision.verdicts.iter().find(|v| v.id == wanted.who.account);
        let limits = of_account().into_iter().flat_map(|v| &v.limits).map(|l| length(l.minutes)).collect::<Vec<_>>().join(" and ");
        let full = format!("It empties {}.", if limits.is_empty() { "every limit" } else { &limits });
        say(
            GREY,
            match (grant.kind, grant.gives_back) {
                (Kind::Full, _) => &full,
                (Kind::Fable, true) => "It empties the limit of Fable. 7d gets back what Fable used.",
                (Kind::Fable, false) => "It empties the limit of Fable. 5h and 7d stay.",
            },
        );
        match (panel.waits, grant.kind, grant.used) {
            // The numbers are up to an hour old until the server answers.
            (Some(waits), ..) => say(NOTE, &format!("{waits} ...")),
            (None, Kind::Full, _) => {
                if let Some(v) = of_account() {
                    let now: Vec<String> = v.limits.iter().map(|l| format!("{} at {:.0}%", length(l.minutes), l.used)).collect();
                    let now = now.join(" and ").replacen(" at", " is at", 1);
                    let long = v.long().and_then(|l| Some((length(l.minutes), l.resets_at.filter(|at| *at > self.now)?)));
                    let long = long.map_or(String::new(), |(name, at)| format!(" {name} resets by itself in {}.", left(self.now, at)));
                    say(NOTE, &format!("Now {now}.{long}"));
                }
            }
            (None, Kind::Fable, Some(used)) if used <= 0.0 => say(ALERT, "Fable is at 0% now: this would change nothing."),
            (None, Kind::Fable, Some(used)) => say(NOTE, &format!("Fable is at {used:.0}% now.")),
            (None, Kind::Fable, None) => say(NOTE, "The server does not say how much Fable used."),
        }
        if !grant.usable_now {
            say(ALERT, "The server does not allow it now.");
        }
        let till = grant.ends_at.map_or(String::new(), |at| format!(" It is saved till {}.", day(at, self.tz)));
        say(GREY, &format!("It cannot be undone.{till}"));
        // Not before the numbers above are new.
        let spend = (panel.waits.is_none() && grant.usable_now).then(|| Action::Spend(wanted.clone()));
        let buttons = back("Cancel").and(PLAIN, "   ").join(self.button("Use the reset", spend, RISKY, panel));
        lines.extend([edge(Line::default()), edge(buttons.fit(inner))]);
        lines
    }

    /// The last line: buttons with their keys, and how to choose the others.
    fn foot(&self, panel: &Panel) -> Line {
        let bar = |all: &[(&str, Action)]| {
            let each = all.iter().map(|(label, action)| self.button(label, Some(action.clone()), CHOSEN, panel));
            each.reduce(|a, b| a.and(PLAIN, " ").join(b)).unwrap_or_default()
        };
        let bar = match panel.page {
            Page::Accounts => bar(&[("s Settings", Action::Settings), ("r Refresh", Action::Refresh), ("q Quit", Action::Quit)]),
            Page::Settings => bar(&[("q Back", Action::Back)]),
            // Its buttons stand below the question.
            Page::Ask(_) => Line::default(),
        };
        let hint = if matches!(panel.page, Page::Ask(_)) { "↑↓ choose · enter press · q cancel" } else { "↑↓ choose · enter press" };
        let inner = self.inner();
        let hint = if bar.len() + 2 + hint.chars().count() <= inner { Line::of(GREY, hint) } else { Line::default() };
        margin(bar.ends(hint, inner))
    }

    fn accounts(&self, clock: &str, room: Room, panel: Option<&Panel>) -> Vec<Line> {
        let mut lines = self.head("altctl", clock);
        if self.sections.is_empty() {
            lines.extend([Line::default(), margin(Line::of(GREY, "no account yet: altctl login <agent>").fit(self.inner()))]);
        }
        for s in &self.sections {
            // Somebody with one platform needs no word for it.
            if self.sections.len() > 1 {
                lines.extend((room < Room::Tight).then(Line::default));
                lines.push(margin(Line::of(GREY, s.program).fit(self.inner())));
            }
            lines.extend(s.notes(self.inner(), self.now));
            let mut was_off = false;
            for (i, v) in s.in_order().into_iter().enumerate() {
                // Accounts without bars stand together.
                let off = room > Room::Close && s.is_off(v);
                let together = off && std::mem::replace(&mut was_off, off);
                let below_name = i == 0 && self.sections.len() > 1 && room > Room::Full;
                if room < Room::Tight && !together && !below_name {
                    lines.push(Line::default());
                }
                lines.extend(self.block(s, v, room, panel));
            }
        }
        lines
    }

    fn show(&self, lines: Vec<Line>) -> impl Iterator<Item = String> {
        lines.into_iter().map(|l| l.fit(self.width).show(self.color))
    }

    /// For a terminal that scrolls.
    pub fn text(&self) -> String {
        self.show(self.accounts("%a %m-%d %H:%M", Room::Full, None)).map(|l| l + "\n").collect()
    }

    /// Exactly `height` lines, with the keys in the last one and news above them.
    pub fn full(&self, height: usize, panel: &Panel) -> View {
        let clock = "%a %H:%M:%S";
        let asks = matches!(panel.page, Page::Ask(_)) && panel.said.is_none();
        // The question says by itself that it waits.
        let mut news = if asks { vec![Line::default()] } else { self.news(panel) };
        news.truncate(height.saturating_sub(1) / 2);
        let room = height.saturating_sub(1 + news.len());
        let pictures = match &panel.page {
            Page::Accounts => [Room::Full, Room::Close, Room::Short, Room::Tight].map(|r| self.accounts(clock, r, Some(panel))).to_vec(),
            Page::Settings => [(true, 2), (false, 2), (false, 1), (false, 0)].map(|(a, m)| self.settings(clock, panel, a, m)).to_vec(),
            Page::Ask(wanted) => vec![self.ask(clock, wanted, panel)],
        };
        let mut lines = pictures.iter().find(|p| p.len() <= room).or(pictures.last()).cloned().unwrap_or_default();
        if lines.len() > room {
            lines.truncate(room.saturating_sub(1));
            lines.push(Line::of(GREY, "  more: make the window higher"));
        }
        lines.resize(room, Line::default());
        lines.extend(news);
        lines.push(self.foot(panel));
        lines.truncate(height);
        let lines: Vec<Line> = lines.into_iter().map(|l| l.fit(self.width)).collect();
        View {
            buttons: lines.iter().enumerate().flat_map(|(y, l)| l.buttons(y)).collect(),
            lines: lines.iter().map(|l| l.show(self.color)).collect(),
        }
    }
}

fn margin(line: Line) -> Line {
    Line::of(PLAIN, "  ").join(line)
}
