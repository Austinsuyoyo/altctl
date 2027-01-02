//! Changes the text of config.toml, and leaves everything else in it as the user wrote it: the order, the spaces and
//! the comments.

use crate::config::{self, Config, Line, first};
use crate::policy::{Caps, Role};
use serde::{Deserialize, Deserializer};
use toml_edit::{Array, ArrayOfTables, DocumentMut, InlineTable, Item, Table, TableLike, Value, value};

const BY_HAND: &str = "change it with an editor";

/// What somebody wants for an account. What is not in it stays as it is.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Change {
    /// From the weekly reset on, as the other two.
    #[serde(deserialize_with = "some")]
    pub five_hour: Option<f64>,
    #[serde(deserialize_with = "some")]
    pub five_hour_work: Option<f64>,
    #[serde(deserialize_with = "some")]
    pub weekly: Option<f64>,
    /// All the steps after the reset.
    #[serde(deserialize_with = "some")]
    pub steps: Option<Vec<Line>>,
    #[serde(deserialize_with = "some")]
    pub auto: Option<bool>,
    #[serde(deserialize_with = "some")]
    pub fallback: Option<bool>,
}

/// A null is a mistake and not the same as a key that is missing.
fn some<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

impl Change {
    pub fn parse(text: &[u8]) -> Result<Change, String> {
        let change: Change = serde_json::from_slice(text).map_err(|e| e.to_string())?;
        if change == Change::default() {
            return Err("nothing to change: give five_hour, five_hour_work, weekly, steps, auto or fallback".into());
        }
        match change.steps.iter().flatten().find(|l| l.from.start == crate::policy::Start::Reset) {
            Some(_) => Err("steps: the caps from the reset on stand beside the steps, not in one from \"reset\"".into()),
            None => Ok(change),
        }
    }

    /// Does it change a cap? If not, it is only about when the account is chosen.
    pub fn has_caps(&self) -> bool {
        self.steps.is_some() || self.caps().iter().any(|c| c.1.is_some())
    }

    fn caps(&self) -> [(&'static str, Option<f64>); 3] {
        [("five_hour", self.five_hour), ("five_hour_work", self.five_hour_work), ("weekly", self.weekly)]
    }

    /// The caps from the reset on, and the steps after it, with this change.
    pub fn after(&self, caps: Caps, steps: &[Line]) -> (Caps, Vec<Line>) {
        let caps = Caps {
            five_hour: self.five_hour.unwrap_or(caps.five_hour),
            five_hour_work: self.five_hour_work.unwrap_or(caps.five_hour_work),
            weekly: self.weekly.unwrap_or(caps.weekly),
        };
        (caps, self.steps.clone().unwrap_or_else(|| steps.to_vec()))
    }
}

pub fn open(text: &str) -> Result<DocumentMut, String> {
    text.parse().map_err(|e: toml_edit::TomlError| e.to_string())
}

fn is(entry: &Table, platform: &str) -> bool {
    entry.get("platform").and_then(Item::as_str).map_or_else(first, String::from) == platform
}

fn accounts(file: &mut DocumentMut) -> Result<&mut ArrayOfTables, String> {
    let accounts = file.entry("accounts").or_insert(Item::ArrayOfTables(ArrayOfTables::new()));
    accounts.as_array_of_tables_mut().ok_or(format!("accounts is no list of [[accounts]]; {BY_HAND}"))
}

/// The entry of an account. One without an entry gets one, which leaves it all its defaults.
pub fn entry<'a>(file: &'a mut DocumentMut, platform: &str, email: &str) -> Result<&'a mut Table, String> {
    let accounts = accounts(file)?;
    let named = |t: &Table| is(t, platform) && t.get("email").and_then(Item::as_str).is_some_and(|e| e.eq_ignore_ascii_case(email));
    let known = accounts.iter().position(named);
    let at = known.unwrap_or_else(|| {
        let mut entry = Table::new();
        entry["email"] = value(email);
        if platform != first() {
            entry["platform"] = value(platform);
        }
        accounts.push(entry);
        accounts.len() - 1
    });
    accounts.get_mut(at).ok_or("accounts has no such entry".into())
}

/// Sets a key. Only the value, because a comment may stand behind it.
pub fn put(table: &mut dyn TableLike, key: &str, new: impl Into<Value>) {
    match table.get_mut(key).and_then(Item::as_value_mut) {
        Some(old) => {
            let decor = old.decor().clone();
            *old = new.into();
            *old.decor_mut() = decor;
        }
        None => drop(table.insert(key, value(new))),
    }
}

fn number(item: &Item) -> Option<f64> {
    item.as_float().or_else(|| item.as_integer().map(|n| n as f64))
}

fn put_cap(table: &mut dyn TableLike, key: &str, cap: f64) {
    if table.get(key).and_then(number) == Some(cap) {
        return;
    }
    match cap.fract() == 0.0 {
        true => put(table, key, cap as i64),
        false => put(table, key, cap),
    }
}

/// Makes a step in the file the one that is wanted, and touches only what differs.
fn write(step: &mut dyn TableLike, line: &Line) {
    if text(step) != Some(line.from.text.as_str()) {
        put(step, "from", line.from.text.as_str());
    }
    for (key, cap) in [("five_hour", line.five_hour), ("five_hour_work", line.five_hour_work), ("weekly", line.weekly)] {
        match cap {
            Some(cap) => put_cap(step, key, cap),
            None => drop(step.remove(key)),
        }
    }
}

fn text(step: &dyn TableLike) -> Option<&str> {
    step.get("from").and_then(Item::as_str)
}

fn is_reset(from: Option<&str>) -> bool {
    from.is_some_and(|f| f == "reset")
}

/// Which step of the file each wanted one is, in the order for the file. None: a new one. A step from "reset" stays.
fn places(old: &[Option<String>], wanted: &[Line]) -> Vec<(Option<usize>, Option<Line>)> {
    let mut of: Vec<Option<usize>> = wanted.iter().map(|l| old.iter().position(|o| o.as_ref() == Some(&l.from.text))).collect();
    let left: Vec<usize> = (0..old.len()).filter(|i| !of.contains(&Some(*i)) && !is_reset(old[*i].as_deref())).collect();
    if of.iter().filter(|o| o.is_none()).count() == left.len() {
        // As many as before: the others moved, and keep their comments.
        of.iter_mut().filter(|o| o.is_none()).zip(left).for_each(|(o, i)| *o = Some(i));
    }
    let known = |i: usize| of.iter().position(|o| *o == Some(i)).map(|at| wanted[at].clone());
    let mut out: Vec<(Option<usize>, Option<Line>)> = (0..old.len()).map(|i| (Some(i), known(i))).collect();
    out.retain(|(i, line)| line.is_some() || i.is_some_and(|i| is_reset(old[i].as_deref())));
    for (at, line) in wanted.iter().enumerate().filter(|(at, _)| of[*at].is_none()) {
        let before = at.checked_sub(1).and_then(|b| out.iter().position(|(_, l)| l.as_ref() == Some(&wanted[b])));
        let front = out.iter().take_while(|(_, l)| l.is_none()).count();
        out.insert(before.map_or(front, |b| b + 1), (None, Some(line.clone())));
    }
    out
}

/// A step between the commas, with the lines above it and the comment behind its comma.
struct Piece {
    lead: String,
    step: InlineTable,
    tail: String,
}

/// Splits what stands behind a comma: a comment on the same line belongs to the step before it.
fn split(text: &str) -> (&str, &str) {
    match text.find('\n') {
        Some(end) if text[..end].contains('#') => text.split_at(end),
        _ => ("", text),
    }
}

fn pieces(steps: &Array) -> Result<(Vec<Piece>, String), String> {
    let raw = |r: Option<&toml_edit::RawString>| r.and_then(|r| r.as_str()).unwrap_or_default().to_string();
    let mut pieces: Vec<Piece> = Vec::new();
    for step in steps.iter() {
        let mut table = step.as_inline_table().ok_or(format!("steps has something else than steps; {BY_HAND}"))?.clone();
        let before = raw(table.decor().prefix());
        let (tail, lead) = if pieces.is_empty() { ("", before.as_str()) } else { split(&before) };
        if let Some(last) = pieces.last_mut() {
            last.tail += tail;
        }
        // Behind the last step, without a comma.
        let after = raw(table.decor().suffix());
        table.decor_mut().clear();
        pieces.push(Piece { lead: lead.into(), step: table, tail: after.trim_end().into() });
    }
    let end = steps.trailing().as_str().unwrap_or_default().to_string();
    let (tail, end) = split(&end);
    if let Some(last) = pieces.last_mut() {
        last.tail += tail;
    }
    Ok((pieces, end.into()))
}

fn write_list(steps: &mut Array, wanted: &[Line]) -> Result<(), String> {
    let (mut old, mut end) = pieces(steps)?;
    let froms: Vec<Option<String>> = old.iter().map(|p| text(&p.step).map(String::from)).collect();
    let places = places(&froms, wanted);
    let lines = old.iter().any(|p| p.lead.contains('\n')) || (old.is_empty() && places.len() > 1);
    let comma = if old.is_empty() { lines } else { steps.trailing_comma() };
    // Without the comments: only the line and the indent.
    let lead = old.last().and_then(|p| p.lead.rsplit_once('\n')).map_or("\n  ".into(), |(_, indent)| format!("\n{indent}"));
    let mut new: Vec<Piece> = Vec::new();
    for (at, line) in places {
        let mut piece = match at {
            Some(i) => Piece { lead: std::mem::take(&mut old[i].lead), step: old[i].step.clone(), tail: std::mem::take(&mut old[i].tail) },
            None => Piece { lead: if lines { lead.clone() } else { " ".into() }, step: InlineTable::new(), tail: String::new() },
        };
        if let Some(line) = line {
            let keys = piece.step.len();
            write(&mut piece.step, &line);
            // The space before the bracket belongs to the last key, and that may be another one now.
            if piece.step.len() != keys && !piece.step.to_string().contains('#') {
                piece.step.fmt();
            }
        }
        new.push(piece);
    }
    let broken = |text: &str| if text.contains('\n') { text.to_string() } else { lead.clone() };
    let mut tail = String::new();
    steps.clear();
    for (i, mut piece) in new.into_iter().enumerate() {
        if i == 0 && !lines {
            piece.lead = piece.lead.trim_start().into();
        }
        if !tail.is_empty() {
            piece.lead = broken(&piece.lead);
        }
        *piece.step.decor_mut() = toml_edit::Decor::new(format!("{tail}{}", piece.lead), "");
        tail = piece.tail;
        steps.push_formatted(Value::InlineTable(piece.step));
    }
    if lines || !tail.is_empty() {
        end = if end.contains('\n') { end } else { "\n".into() };
    }
    steps.set_trailing_comma(comma && !steps.is_empty());
    steps.set_trailing(format!("{tail}{end}"));
    Ok(())
}

fn write_tables(steps: &mut ArrayOfTables, wanted: &[Line]) {
    let old: Vec<Table> = steps.iter().cloned().collect();
    let froms: Vec<Option<String>> = old.iter().map(|t| text(t).map(String::from)).collect();
    steps.clear();
    for (at, line) in places(&froms, wanted) {
        let mut table = at.map_or_else(Table::new, |i| old[i].clone());
        if let Some(line) = line {
            write(&mut table, &line);
        }
        steps.push(table);
    }
}

fn write_steps(entry: &mut Table, wanted: &[Line]) -> Result<(), String> {
    // Without its steps a list of tables would be no key at all, and the defaults would come back.
    if wanted.is_empty() && entry.get("steps").is_some_and(Item::is_array_of_tables) {
        entry["steps"] = value(Array::new());
    }
    match entry.entry("steps").or_insert_with(|| value(Array::new())) {
        Item::ArrayOfTables(steps) => write_tables(steps, wanted),
        item => write_list(item.as_array_mut().ok_or(format!("steps is no list; {BY_HAND}"))?, wanted)?,
    }
    Ok(())
}

/// The step of the entry that starts at the reset.
fn reset_step(entry: &mut Table) -> Option<&mut dyn TableLike> {
    match entry.get_mut("steps")? {
        Item::ArrayOfTables(steps) => steps.iter_mut().map(|t| t as &mut dyn TableLike).find(|t| is_reset(text(*t))),
        item => item.as_array_mut()?.iter_mut().filter_map(Value::as_inline_table_mut).map(|t| t as &mut dyn TableLike).find(|t| is_reset(text(*t))),
    }
}

/// Where the cap from the reset on stands: in a step from "reset" if the user wrote it there.
fn put_first(entry: &mut Table, key: &str, cap: f64) {
    match reset_step(entry).filter(|s| s.contains_key(key)) {
        Some(step) => put_cap(step, key, cap),
        None => put_cap(entry, key, cap),
    }
}

fn role(written: &Config, platform: &str, email: &str) -> Role {
    written.rules_for(platform, email).0
}

/// The text of the file with this change in it.
pub fn with_change(old: &str, platform: &str, email: &str, change: &Change) -> Result<String, String> {
    let known = Config::parse(old)?;
    let before = known.written(platform, email);
    let (caps, steps) = change.after(before.caps, &before.steps);
    config::check("the change", [None; 3], &config::steps(&steps))?;
    let mut file = open(old)?;
    if change.fallback == Some(true) {
        // One account of a platform has this role, and it moves in the same write.
        for other in accounts(&mut file)?.iter_mut().filter(|t| is(t, platform)) {
            let same = other.get("email").and_then(Item::as_str).is_some_and(|e| e.eq_ignore_ascii_case(email));
            if !same && other.get("fallback").and_then(Item::as_bool) == Some(true) {
                put(other, "fallback", false);
            }
        }
    }
    let entry = self::entry(&mut file, platform, email)?;
    let is_role = |role: Role| known.rules_for(platform, email).0 == role;
    if let Some(on) = change.fallback.filter(|on| *on != is_role(Role::Fallback)) {
        put(entry, "fallback", on);
    }
    if let Some(on) = change.auto.filter(|on| *on == is_role(Role::Manual)) {
        put(entry, "auto", on);
    }
    if steps != before.steps {
        write_steps(entry, &steps)?;
    }
    change.caps().into_iter().filter_map(|(key, cap)| Some((key, cap?))).for_each(|(key, cap)| put_first(entry, key, cap));
    // The order in which they stand in the file says nothing.
    let sorted = |lines: &[Line]| {
        let mut lines = lines.to_vec();
        lines.sort_by(|a, b| a.from.text.cmp(&b.from.text));
        lines
    };
    let is_done = |text: &str| {
        let config = Config::parse(text)?;
        let now = config.written(platform, email);
        let chosen = change.fallback.is_none_or(|on| on == (role(&config, platform, email) == Role::Fallback))
            && change.auto.is_none_or(|on| on != (role(&config, platform, email) == Role::Manual));
        Ok::<bool, String>(chosen && (now.caps, sorted(&now.steps)) == (caps, sorted(&steps)))
    };
    let new = file.to_string();
    if is_done(&new)? {
        return Ok(new);
    }
    // A step from "reset" in [default] stands above the caps of an entry, until the entry has steps of its own. And it
    // does not count any more as soon as it has them.
    let entry = self::entry(&mut file, platform, email)?;
    if !entry.contains_key("steps") {
        write_steps(entry, &steps)?;
    }
    for (key, cap) in [("five_hour", caps.five_hour), ("five_hour_work", caps.five_hour_work), ("weekly", caps.weekly)] {
        put_first(entry, key, cap);
    }
    let new = file.to_string();
    if is_done(&new)? { Ok(new) } else { Err(format!("the change has no effect; {BY_HAND}")) }
}
