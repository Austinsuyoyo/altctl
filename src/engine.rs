//! One round for one platform: read the logins and the usage, decide, and in `Mode::Act` also renew and switch.

use crate::config::Config;
use crate::files;
use crate::grants::{Claimed, Grant, Grants, Kind};
use crate::logins::{From, Installed, Login, Logins};
use crate::platform::{Place, Resets};
use crate::policy::{self, Account, Decision, Input, Role, Why};
use crate::readings::{Reading, Readings};
use crate::server::{Api, FetchError, RenewError};
use crate::temporary::{Temporaries, Temporary};
use crate::{lab, report, temporary};
use jiff::{SignedDuration, Timestamp};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Slow on purpose: the servers limit requests per account.
const IDLE_PACE: SignedDuration = SignedDuration::from_mins(10);
const ACTIVE_PACE: SignedDuration = SignedDuration::from_mins(3);
const NEAR_CAP_PACE: SignedDuration = SignedDuration::from_mins(1);
const WORTH_A_RESET: SignedDuration = SignedDuration::from_hours(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Changes no login.
    Look,
    Act,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    hold: Option<String>,
    last_switch: Option<Timestamp>,
}

impl State {
    fn load(place: &Place) -> State {
        files::read(&place.state.join("state.json")).ok().flatten().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn save(&self, place: &Place) -> Result<(), String> {
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        files::write_atomic(&place.state.join("state.json"), &bytes).map_err(|e| format!("state: {e}"))
    }
}

pub struct Round {
    pub place: Place,
    pub now: Timestamp,
    pub logins: Logins,
    pub names: BTreeMap<String, String>,
    /// What the server says the account pays for.
    pub plans: BTreeMap<String, String>,
    pub decision: Decision,
    /// The accounts whose usage was asked for, with the error if there was one.
    pub asked: Vec<(String, Option<FetchError>)>,
    /// The account that is active since this round.
    pub moved_to: Option<String>,
    /// Accounts whose limits this round emptied with a saved reset.
    pub reset: Vec<String>,
    /// The saved resets of every account that has some.
    pub saved: BTreeMap<String, Vec<Grant>>,
    pub problems: Vec<String>,
    /// Why there was no round.
    pub broken: Option<String>,
    /// A program is open that goes on with the account from before the last switch.
    pub left_behind: bool,
    /// The caps that take the place of the ones in the config now.
    pub temporary: BTreeMap<String, Temporary>,
    /// Why there are none although the user set some.
    pub no_temporary: Option<String>,
}

impl Round {
    /// Stands for a round that did not work, so that the other platforms are still shown.
    pub fn broken(place: &Place, why: String) -> Round {
        Round {
            place: place.clone(),
            now: Timestamp::now(),
            logins: Logins::default(),
            names: BTreeMap::new(),
            plans: BTreeMap::new(),
            decision: Decision { switch_to: None, why: Why::ByHand, verdicts: Vec::new() },
            asked: Vec::new(),
            moved_to: None,
            reset: Vec::new(),
            saved: BTreeMap::new(),
            problems: Vec::new(),
            broken: Some(why),
            left_behind: false,
            temporary: BTreeMap::new(),
            no_temporary: None,
        }
    }
}

/// The facts of a round that a rule needs.
struct Facts<'a> {
    place: &'a Place,
    config: &'a Config,
    grants: &'a Grants,
    temporary: &'a Temporaries,
    now: Timestamp,
    /// There is one account, and nowhere to go.
    single: bool,
}

impl Facts<'_> {
    fn redeems(&self, login: &Login) -> bool {
        self.config.redeems(self.place.platform.key(), &login.email)
    }

    fn account(&self, login: &Login, reading: Option<&Reading>) -> Account {
        let platform = self.place.platform;
        // The defaults are for accounts that take turns. At a single one a cap would only look as if it did something.
        let has_rules = platform.has_rules() && (!self.single || self.config.names(platform.key(), &login.email));
        let temporary = self.temporary.of(&login.id, reading, self.now).filter(|_| platform.has_rules());
        let (role, limits) = match has_rules || temporary.is_some() {
            true => Some(self.config.rules_for(platform.key(), &login.email))
                .map_or((Role::Usual, None), |(role, limits)| (role, Some(temporary.map_or(limits, Temporary::limits)))),
            false => (Role::Usual, None),
        };
        let reading = reading.cloned().unwrap_or_default();
        Account {
            id: login.id.clone(),
            role,
            limits,
            login_ok: login.usable,
            read_at: reading.read_at,
            blind: reading.failures > 0,
            spans: reading.usage.spans,
            // The saved reset that altctl would spend for this account.
            full_reset: self.grants.next(&login.id, self.now).is_some() && self.redeems(login),
        }
    }

    fn pace(&self, mode: Mode, login: &Login, reading: &Reading) -> SignedDuration {
        if mode == Mode::Look || login.from != From::Live {
            return IDLE_PACE;
        }
        let v = policy::judge(&self.account(login, Some(reading)), self.now, &self.config.calendar);
        let near = v.limits.iter().any(|l| l.used + if l.is_long() { 2.0 } else { 10.0 } >= l.cap);
        if near { NEAR_CAP_PACE } else { ACTIVE_PACE }
    }
}

fn readings_file(place: &Place) -> std::path::PathBuf {
    place.state.join("readings.json")
}

fn save_readings(place: &Place, readings: &Readings) -> Result<(), String> {
    readings.save(&readings_file(place)).map_err(|e| format!("readings: {e}"))
}

/// Spends saved resets of accounts that used up their week. Returns the accounts that are empty again.
fn spend_resets(
    place: &Place,
    (config, temporary): (&Config, &Temporaries),
    api: &Api,
    logins: &Logins,
    readings: &Readings,
    grants: &mut Grants,
    now: Timestamp,
) -> (Vec<String>, Vec<String>) {
    let (mut reset, mut problems) = (Vec::new(), Vec::new());
    let resets: Box<dyn Resets> = match place.platform.resets(&place.home) {
        Ok(Some(resets)) => resets,
        Ok(None) => return (reset, problems),
        Err(e) => return (reset, vec![e]),
    };
    let single = logins.all.len() == 1;
    for login in logins.all.iter().filter(|l| l.usable && l.expires_at > now) {
        // The others are only looked at, to show what they have.
        let may = config.redeems(place.platform.key(), &login.email);
        let reading = readings.0.get(&login.id);
        let recent = reading.and_then(|r| r.read_at).is_some_and(|at| now.duration_since(at) <= policy::STALE_AFTER);
        let judge =
            |grants: &Grants| policy::judge(&Facts { place, config, grants, temporary, now, single }.account(login, reading), now, &config.calendar);
        let used_up = recent && judge(grants).long().is_some_and(|l| l.used >= 100.0);
        if grants.look_due(&login.id, may && used_up, now) {
            let answer = resets.look(api, &login.credential, now);
            problems.extend(answer.as_ref().err().map(|e| format!("{}: {e}", login.email)));
            grants.looked(&login.id, answer.ok(), now);
        }
        // After the look: a saved reset moves the steps that count the days before the reset, and with them the cap.
        let v = judge(grants);
        let at_limit = may && used_up && v.long().is_some_and(|l| l.cap >= 100.0);
        // The week empties by itself soon: the reset is worth more later.
        let soon = v.long().and_then(|l| l.resets_at).is_some_and(|at| at.duration_since(now) < WORTH_A_RESET);
        let Some(grant) = grants.next(&login.id, now).filter(|g| at_limit && !soon && g.usable_now).map(|g| g.id.clone()) else { continue };
        match grants.claim(place, &login.id, &grant, |request| resets.claim(api, &login.credential, &grant, request)) {
            Ok(Claimed::Reset) => reset.push(login.id.clone()),
            Ok(Claimed::No(why)) => problems.push(format!("{}: reset {grant} refused, {why}", login.email)),
            Err(e) => problems.push(format!("{}: reset {grant}: {e}", login.email)),
        }
    }
    (reset, problems)
}

pub fn round(place: &Place, config: &Config, api: &Api, mode: Mode) -> Result<Round, String> {
    let _alone = place.alone()?;
    let platform = place.platform;
    // Of a platform that altctl only shows, it has no logins to keep.
    let (mode, fresh) = platform.switching().map_or((Mode::Look, SignedDuration::ZERO), |s| (mode, s.fresh()));
    let now = Timestamp::now();
    let mut problems = Vec::new();
    let mut readings = Readings::load(&readings_file(place));
    let known = readings.clone();
    let mut state = State::load(place);
    let mut store = None;
    if mode == Mode::Act {
        let opened = place.open_store()?;
        problems.extend(place.recover().err());
        // Nothing may move before the active login has a copy.
        place.mirror(&opened)?;
        let due = place.logins(now).all.into_iter().find(|l| {
            let due = readings.0.get(&l.id).is_none_or(|r| r.due(now, IDLE_PACE));
            l.from == From::Store && l.usable && l.expires_at < now + fresh && due
        });
        if let Some(l) = due
            && let Err(e) = place.renew(&opened, api, &l.id, now)
        {
            problems.push(format!("{}: {e}", l.email));
            readings.0.entry(l.id).or_default().failed(now, None);
        }
        store = Some(opened);
    }
    let mut logins = place.logins(now);
    // Without the claims of before, a reset could be spent twice.
    let loaded = Grants::load(place);
    problems.extend(loaded.as_ref().err().cloned());
    // A broken file must not stop the switches: then the caps of the config hold.
    let (temporary, no_temporary) = Temporaries::or_none(place);
    problems.extend(no_temporary.clone());
    let (may_spend, mut grants) = (loaded.is_ok() && mode == Mode::Act, loaded.unwrap_or_default());
    let ask = |readings: &mut Readings, grants: &Grants, logins: &Logins| {
        let facts = Facts { place, config, grants, temporary: &temporary, now, single: logins.all.len() == 1 };
        readings.refresh(&logins.all, now, |l, r| facts.pace(mode, l, r), |l| platform.usage(&place.home, api, &l.credential))
    };
    let mut asked = ask(&mut readings, &grants, &logins);
    if let Some(store) = &store {
        // Refused before the end of its token: somebody signed it out. A renewal tells whether the login still works.
        let refused = asked.iter().filter(|(_, e)| *e == Some(FetchError::Refused(401))).map(|(id, _)| id.clone());
        let refused: Vec<String> =
            refused.filter(|id| logins.active.as_ref() != Some(id) && readings.0.get(id).is_some_and(|r| !r.renewed)).collect();
        for id in &refused {
            match place.renew(store, api, id, now) {
                Ok(()) => {
                    let reading = readings.0.entry(id.clone()).or_default();
                    (reading.retry_at, reading.renewed) = (None, true);
                }
                Err(RenewError::Dead) => {}
                Err(e) => problems.push(format!("{id}: {e}")),
            }
        }
        if !refused.is_empty() {
            logins = place.logins(now);
        }
    }
    let mut reset = Vec::new();
    if may_spend {
        let before = grants.clone();
        let (emptied, trouble) = spend_resets(place, (config, &temporary), api, &logins, &readings, &mut grants, now);
        problems.extend(trouble);
        if grants != before {
            grants.save(place)?;
        }
        if !emptied.is_empty() {
            readings.0.retain(|id, _| !emptied.contains(id));
            asked.extend(ask(&mut readings, &grants, &logins));
        }
        reset = emptied;
    }
    if readings != known {
        save_readings(place, &readings)?;
    }
    let facts = Facts { place, config, grants: &grants, temporary: &temporary, now, single: logins.all.len() == 1 };
    let saved = logins.all.iter().map(|l| (l.id.clone(), grants.saved(&l.id, now))).filter(|s| !s.1.is_empty()).collect();
    let mut accounts: Vec<Account> = logins.all.iter().map(|l| facts.account(l, readings.0.get(&l.id))).collect();
    let (last_switch, hold) = (state.last_switch, state.hold.clone());
    let active = logins.active.as_deref();
    let decide =
        |accounts: &[Account]| decide(place, &Input { now, calendar: &config.calendar, accounts, active, last_switch, hold: hold.as_deref() });
    let mut decision = decide(&accounts);
    let mut moved_to = None;
    if let Some(store) = store {
        if state.hold.is_some() && decision.why != Why::Held {
            state.hold = None;
            state.save(place)?;
        }
        let may_switch = lab::allowed(place);
        problems.extend(may_switch.as_ref().err().cloned());
        while let Some(id) = decision.switch_to.clone().filter(|_| may_switch.is_ok()) {
            if let Some(login) = logins.all.iter().find(|l| l.id == id && l.from == From::Store && l.expires_at < now + fresh) {
                let reading = readings.0.entry(id.clone()).or_default();
                let waits = reading.retry_at.is_some_and(|at| at > now);
                let renewed = if waits { Err(None) } else { place.refresh(&store, api, login, now).map_err(Some) };
                if let Err(e) = renewed {
                    if let Some(e) = e {
                        problems.push(format!("{}: {e}", login.email));
                        reading.failed(now, None);
                        save_readings(place, &readings)?;
                    }
                    // The next best one: to stay could mean to go on with a blocked account.
                    accounts.iter_mut().filter(|a| a.id == id).for_each(|a| a.login_ok = false);
                    decision = decide(&accounts);
                    continue;
                }
            }
            match place.install(&store, &id, false) {
                Ok(_) => {
                    // Not the start of the round: a program that started since then has the old login too.
                    state.last_switch = Some(Timestamp::now());
                    state.save(place)?;
                    moved_to = Some(id);
                }
                Err(e) => problems.push(format!("switch: {e}")),
            }
            break;
        }
    }
    let names = report::names(&logins.all.iter().map(|l| (l.id.clone(), l.email.clone())).collect());
    // The server knows a new plan before the next token does.
    let plan = |l: &Login| readings.0.get(&l.id).and_then(|r| r.usage.plan.clone()).or_else(|| l.plan.clone());
    let plans = logins.all.iter().filter_map(|l| Some((l.id.clone(), plan(l)?))).collect();
    problems.extend(logins.problems.iter().cloned());
    let left_behind = left_behind(place, state.last_switch);
    if mode == Mode::Act && temporary.has_ended(&readings, now) {
        problems.extend(temporary::forget_ended(place, &readings, now).err());
    }
    let temporary = temporary.in_force(&readings, now);
    let place = place.clone();
    Ok(Round {
        place,
        now,
        logins,
        names,
        plans,
        decision,
        asked,
        moved_to,
        reset,
        saved,
        problems,
        broken: None,
        left_behind,
        temporary,
        no_temporary,
    })
}

fn decide(place: &Place, input: &Input) -> Decision {
    match place.platform.has_rules() {
        true => policy::decide(input),
        false => policy::describe(input.accounts, input.now, input.calendar),
    }
}

fn left_behind(place: &Place, last_switch: Option<Timestamp>) -> bool {
    let switching = place.platform.switching().filter(|s| !s.follows());
    switching.zip(last_switch).is_some_and(|(s, at)| s.left_behind(&place.home, at))
}

pub struct Switched {
    pub email: String,
    /// A program is open that goes on with the account of before.
    pub left_behind: bool,
}

/// Moves to the account that the user names, and holds it if the rules would choose another one.
pub fn switch(place: &Place, api: &Api, wanted: &str) -> Result<Switched, String> {
    place.switching()?;
    lab::ensure(place)?;
    lab::allowed(place)?;
    let _alone = place.alone()?;
    let now = Timestamp::now();
    let store = place.open_store()?;
    place.recover()?;
    place.mirror(&store)?;
    let logins = place.logins(now);
    let login = logins.find(wanted)?;
    if !login.usable {
        return Err(format!("{}: sign in again: {}", login.email, place.command("login")));
    }
    place.refresh(&store, api, login, now).map_err(|e| format!("{}: {e}", login.email))?;
    let installed = place.install(&store, &login.id, false)?;
    // A hold on the account that is active already moves nothing, so nothing is left behind by it.
    let last_switch = if installed == Installed::Moved { Some(Timestamp::now()) } else { State::load(place).last_switch };
    State { hold: Some(login.id.clone()), last_switch }.save(place)?;
    Ok(Switched { email: login.email.clone(), left_behind: left_behind(place, last_switch) })
}

/// What the server says now about the saved resets of an account. The caller is alone.
fn ask_grants(place: &Place, api: &Api, id: &str, now: Timestamp) -> Result<(Login, Box<dyn Resets>, Grants), String> {
    let find = || place.logins(now).all.into_iter().find(|l| l.id == id).ok_or("this account is not here any more".to_string());
    let mut login = find()?;
    if !login.usable {
        return Err(format!("{}: sign in again: {}", login.email, place.command("login")));
    }
    if login.from == From::Store && login.expires_at < now + place.switching()?.fresh() {
        place.refresh(&place.open_store()?, api, &login, now).map_err(|e| format!("{}: {e}", login.email))?;
        login = find()?;
    }
    if login.expires_at <= now {
        return Err(format!("{}: its token ended; use {} once, then try again", login.email, place.platform.program()));
    }
    let resets = place.platform.resets(&place.home)?.ok_or("this platform has no saved resets")?;
    let mut grants = Grants::load(place)?;
    let answer = resets.look(api, &login.credential, now).map_err(|e| format!("{}: {e}", login.email))?;
    grants.looked(id, Some(answer), now);
    grants.save(place)?;
    Ok((login, resets, grants))
}

/// Reads the saved resets and the usage of an account again, before the user decides about a reset.
pub fn look(place: &Place, api: &Api, id: &str) -> Result<(), String> {
    let _alone = place.alone()?;
    let now = Timestamp::now();
    let (login, ..) = ask_grants(place, api, id, now)?;
    let usage = place.platform.usage(&place.home, api, &login.credential).map_err(|e| format!("{}: {e}", login.email))?;
    let mut readings = Readings::load(&readings_file(place));
    readings.0.insert(id.into(), Reading { read_at: Some(now), usage, ..Reading::default() });
    save_readings(place, &readings)
}

/// Spends a saved reset because the user says so, whatever the rules are. Returns the email of the account.
pub fn spend(place: &Place, api: &Api, id: &str, grant: &str) -> Result<(String, Kind), String> {
    let _alone = place.alone()?;
    let now = Timestamp::now();
    let (login, resets, mut grants) = ask_grants(place, api, id, now)?;
    let found = grants.saved(id, now).into_iter().find(|g| g.id == grant).ok_or("this reset is not there any more")?;
    if !found.usable_now {
        return Err("the server does not allow this reset now".into());
    }
    // Before the claim: also without an answer to it, the old usage may be wrong.
    let mut readings = Readings::load(&readings_file(place));
    readings.0.remove(id);
    save_readings(place, &readings)?;
    grants.reopen(id, grant);
    match grants.claim(place, id, grant, |request| resets.claim(api, &login.credential, grant, request))? {
        Claimed::Reset => Ok((login.email, found.kind)),
        Claimed::No(why) => Err(format!("the server refused this reset: {why}")),
    }
}

/// How a platform is by the last readings.
pub struct Seen {
    pub logins: Logins,
    pub readings: Readings,
    pub accounts: Vec<Account>,
    pub decision: Decision,
    /// What comes after the active account, and why.
    pub next: (Option<String>, Why),
    pub held: Option<String>,
    pub left_behind: bool,
}

/// Looks only at the files. Asks no server, starts no program and waits for nobody.
pub fn seen(place: &Place, config: &Config, temporary: &Temporaries, now: Timestamp) -> Seen {
    let (logins, readings, state) = (place.logins(now), Readings::load(&readings_file(place)), State::load(place));
    let grants = Grants::load(place).unwrap_or_default();
    let facts = Facts { place, config, grants: &grants, temporary, now, single: logins.all.len() == 1 };
    let accounts: Vec<Account> = logins.all.iter().map(|l| facts.account(l, readings.0.get(&l.id))).collect();
    let (active, hold, last_switch) = (logins.active.as_deref(), state.hold.as_deref(), state.last_switch);
    let input = Input { now, calendar: &config.calendar, accounts: &accounts, active, last_switch, hold };
    let decision = decide(place, &input);
    let next = match place.platform.has_rules() {
        true => policy::next(&input, &decision),
        false => (None, Why::ByHand),
    };
    Seen { decision, next, held: state.hold, left_behind: left_behind(place, last_switch), logins, readings, accounts }
}

/// How an account is by the last readings. Asks nobody.
pub fn known(place: &Place, config: &Config, id: &str) -> Option<policy::Verdict> {
    let seen = seen(place, config, &Temporaries::or_none(place).0, Timestamp::now());
    seen.decision.verdicts.into_iter().find(|v| v.id == id)
}

/// The id of the account that the user holds.
pub fn held(place: &Place) -> Option<String> {
    State::load(place).hold
}

pub fn release(place: &Place) -> Result<(), String> {
    let _alone = place.alone()?;
    State { hold: None, ..State::load(place) }.save(place)
}
