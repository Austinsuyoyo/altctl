//! The logins of one platform: which there are, and everything that changes them. The same for every platform.
//!
//! Only one copy of a login counts. For the active account that is the one of the program, and only the program
//! renews it. For the others it is the one in the store.

use crate::files::{self, step};
use crate::lab;
use crate::platform::{self, Credential, Place, Switching};
use crate::server::{Api, RenewError};
use crate::store::{Record, Store};
use jiff::{SignedDuration, Timestamp};
use std::fs::{self, File};
use std::io;
use std::path::Path;

/// A token that the program gets must last longer than the time before its end at which the program renews it.
const NEEDED: SignedDuration = SignedDuration::from_mins(10);
const SIGN_IN: &str = "login-";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    /// The files of the program. Only the program renews this one.
    Live,
    Store,
}

#[derive(Debug, Clone)]
pub struct Login {
    pub id: String,
    pub email: String,
    pub plan: Option<String>,
    pub credential: Credential,
    pub expires_at: Timestamp,
    pub usable: bool,
    pub login_ends_at: Option<Timestamp>,
    pub from: From,
}

#[derive(Debug, Default)]
pub struct Logins {
    pub active: Option<String>,
    pub all: Vec<Login>,
    /// Accounts that could not be read, without their contents.
    pub problems: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum Installed {
    Already,
    Moved,
}

impl Login {
    /// Does the user mean this one? By its email, the part before its @, or its id.
    pub fn is(&self, wanted: &str) -> bool {
        let same = |name: &str| name.eq_ignore_ascii_case(wanted);
        self.id == wanted || same(&self.email) || self.email.split('@').next().is_some_and(same)
    }
}

impl Logins {
    /// `wanted`: see `Login::is`.
    pub fn find(&self, wanted: &str) -> Result<&Login, String> {
        let found: Vec<&Login> = self.all.iter().filter(|l| l.is(wanted)).collect();
        match found[..] {
            [one] => Ok(one),
            [] => Err(format!("no account {wanted:?}")),
            _ => {
                let each: String = found.iter().map(|l| format!("\n  {}\n    {}", l.email, l.id)).collect();
                Err(format!("{wanted:?} fits more than one account; use the whole email or the id:{each}"))
            }
        }
    }
}

impl Place {
    /// Is there anything of this platform on this computer?
    pub fn is_used(&self) -> bool {
        self.has_store() || self.sign_ins().next().is_some() || !matches!(self.platform.live(&self.home), Ok(None))
    }

    /// Of a platform that altctl only shows, nothing in there counts.
    fn has_store(&self) -> bool {
        self.platform.switching().is_some() && self.store.exists()
    }

    /// An error for a platform that altctl only shows.
    pub fn switching(&self) -> Result<&dyn Switching, String> {
        self.platform.switching().ok_or_else(|| format!("altctl only shows the usage of {} and changes nothing there", self.platform.program()))
    }

    /// One altctl at a time changes the logins and notes of a platform.
    pub fn alone(&self) -> Result<File, String> {
        let alone = || {
            files::private_dir(&self.state)?;
            let lock = files::lock(&self.state.join("lock"))?;
            self.take_old_notes()?;
            Ok(lock)
        };
        alone().map_err(|e: io::Error| format!("{}: {e}", self.state.display()))
    }

    /// Until version 0.13 altctl knew only the first platform, and its notes stood one directory higher.
    /// Without them a hold ends, and a saved reset could be spent twice.
    fn take_old_notes(&self) -> io::Result<()> {
        let Some(old) = self.state.parent().filter(|_| self.platform.key() == platform::ALL[0].key()) else { return Ok(()) };
        let is_old = |name: &str| match name.strip_prefix(SIGN_IN) {
            Some(pid) => !Path::new("/proc").join(pid).exists(),
            None => ["state.json", "grants.json", "checked.json", "run.jsonl"].contains(&name),
        };
        let names = fs::read_dir(old)?.flatten().map(|e| e.file_name()).filter(|n| n.to_str().is_some_and(is_old));
        let left: Vec<_> = names.filter(|n| !self.state.join(n).exists()).collect();
        if left.is_empty() {
            return Ok(());
        }
        let _lock = files::lock(&old.join("lock"))?;
        left.iter().try_for_each(|name| fs::rename(old.join(name), self.state.join(name)))
    }

    pub fn open_store(&self) -> Result<Store, String> {
        Store::open(self.store.clone())
    }

    /// How the user writes a command for this platform.
    pub fn command(&self, name: &str) -> String {
        platform::command(self.platform.key(), name)
    }

    fn live(&self) -> Result<Option<Credential>, String> {
        self.platform.live(&self.home).map_err(|e| format!("active login: {e}"))
    }

    fn id(&self, credential: &Credential) -> Result<String, String> {
        self.platform.about(credential).id.ok_or_else(|| format!("active login: no account id; sign in to {} once", self.platform.program()))
    }

    /// The account of the login that the program uses, also of one without tokens.
    fn live_id(&self) -> Result<Option<String>, String> {
        Ok(self.live()?.and_then(|l| self.platform.about(&l).id))
    }

    /// Reads only.
    pub fn logins(&self, now: Timestamp) -> Logins {
        let mut logins = Logins::default();
        let login = |id: String, credential: Credential, from| {
            let about = self.platform.about(&credential);
            let usable = !(about.blank || about.login_ends_at.is_some_and(|at| at <= now));
            Login {
                id,
                email: about.email,
                plan: about.plan,
                credential,
                expires_at: if from == From::Live && self.platform.renews_when_asked() { Timestamp::MAX } else { about.expires_at },
                usable,
                login_ends_at: about.login_ends_at,
                from,
            }
        };
        match self.live().and_then(|l| l.map(|l| Ok((self.id(&l)?, l))).transpose()) {
            Ok(Some((id, live))) => {
                logins.active = Some(id.clone());
                logins.all.push(login(id, live, From::Live));
            }
            Ok(None) => logins.problems.push("active login: nobody is signed in".into()),
            Err(e) => logins.problems.push(e),
        }
        // The live login is newer than any copy of it; a copy only knows its email.
        let add = |new: Login, all: &mut Vec<Login>| match all.iter_mut().find(|l| l.id == new.id) {
            Some(known) if known.email.is_empty() => known.email = new.email,
            Some(_) => {}
            None => all.push(new),
        };
        if self.has_store() {
            match self.open_store().and_then(|s| Ok((s.ids()?, s))) {
                Ok((ids, store)) => {
                    for id in ids {
                        match store.get(&id) {
                            Ok(Some(Record { credential, dead })) => {
                                let mut new = login(id, credential, From::Store);
                                new.usable &= !dead;
                                add(new, &mut logins.all);
                            }
                            Ok(None) => {}
                            Err(e) => logins.problems.push(e),
                        }
                    }
                }
                Err(e) => logins.problems.push(e),
            }
        }
        for l in logins.all.iter_mut().filter(|l| l.email.is_empty()) {
            l.email = l.id.split('.').next().unwrap_or(&l.id).into();
        }
        logins
    }

    /// Copies the active login into the store, so that a sign-in in the program cannot make the last copy disappear,
    /// and repairs what a crash left behind.
    pub fn mirror(&self, store: &Store) -> Result<(), String> {
        let Some(live) = self.live()?.filter(|l| !self.platform.about(l).blank) else { return Ok(()) };
        let id = self.id(&live)?;
        self.switching()?.mend(self, &live, store.get(&id)?.map(|r| r.credential).as_ref())?;
        store.keep(&id, &live)
    }

    /// Renews a stored login. Its old token works only once, so the new one must reach the disk.
    pub fn renew(&self, store: &Store, api: &Api, id: &str, now: Timestamp) -> Result<(), RenewError> {
        let failed = RenewError::Failed;
        let switching = self.switching().map_err(failed)?;
        if self.live_id().map_err(failed)?.as_deref() == Some(id) {
            return Err(failed(format!("the active login belongs to {}", self.platform.program())));
        }
        let mut record = store.get(id).map_err(failed)?.ok_or_else(|| failed("no such login in the store".into()))?;
        // A full disk must show before the old token is spent.
        store.put(id, &record).map_err(failed)?;
        match switching.renew(&self.home, api, &record.credential, now) {
            Ok(new) => {
                step("renewed");
                record.credential = new;
                (0..3).map(|_| store.put(id, &record)).find(Result::is_ok).unwrap_or_else(|| store.put(id, &record)).map_err(failed)
            }
            Err(RenewError::Dead) => {
                record.dead = true;
                store.put(id, &record).map_err(failed)?;
                Err(RenewError::Dead)
            }
            Err(e) => Err(e),
        }
    }

    /// Before the program gets this login: renews it if it ends soon. Goes on with the old token as long as that is enough.
    pub fn refresh(&self, store: &Store, api: &Api, login: &Login, now: Timestamp) -> Result<(), RenewError> {
        let fresh = self.switching().map_err(RenewError::Failed)?.fresh();
        if login.from == From::Live || login.expires_at >= now + fresh {
            return Ok(());
        }
        self.renew(store, api, &login.id, now).or_else(|e| if e == RenewError::Dead || login.expires_at < now + NEEDED { Err(e) } else { Ok(()) })
    }

    /// Makes a stored login the one that the program uses. `again`: also when its account is active already.
    /// The caller is alone. No network in here: the program may wait.
    pub fn install(&self, store: &Store, id: &str, again: bool) -> Result<Installed, String> {
        let switching = self.switching()?;
        lab::allowed(self)?;
        let _still = switching.hold_still(&self.home)?;
        step("locked");
        let target = store.get(id)?.ok_or("no such login in the store")?;
        if self.platform.about(&target.credential).blank {
            return Err("the stored login is empty".into());
        }
        // A login that cannot be read may exist nowhere else.
        if let Some(live) = self.live()?.filter(|l| !self.platform.about(l).blank) {
            let live_id = self.id(&live)?;
            if live_id != id {
                store.keep(&live_id, &live)?;
            } else if !again {
                return Ok(Installed::Already);
            }
        }
        step("kept");
        switching.write(&self.home, &target.credential)?;
        Ok(Installed::Moved)
    }

    /// Adds an account. The sign-in runs in a directory of its own, so the active account does not notice.
    /// Returns its email. `starts`: when nothing is wrong with what the user wrote.
    pub fn sign_in(&self, how: &[&str], starts: impl FnOnce()) -> Result<String, String> {
        let switching = self.switching()?;
        let options = switching.sign_in_options();
        if let Some(wrong) = how.iter().find(|o| !options.contains(o)) {
            let known = if options.is_empty() { "nothing more".into() } else { options.join(" or ") };
            return Err(format!("{} takes {known}, not {wrong:?}", self.command("login")));
        }
        starts();
        let dir = self.state.join(format!("{SIGN_IN}{}", std::process::id()));
        files::private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut command = match switching.sign_in(&dir, how) {
            Ok(command) => command,
            Err(e) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(e);
            }
        };
        // `true` instead of a browser: the usual one is signed in as somebody already, mostly as the wrong account.
        let ended = command.env("BROWSER", "true").status();
        step("signed-in");
        let _alone = self.alone()?;
        match (self.adopt(&dir)?, ended) {
            (Some(email), _) => Ok(email),
            (None, Err(e)) => Err(format!("{}: {e}", command.get_program().display())),
            (None, Ok(_)) => Err("nobody signed in".into()),
        }
    }

    /// Moves the login out of a sign-in directory and removes the directory. On an error it stays for the next try.
    fn adopt(&self, dir: &Path) -> Result<Option<String>, String> {
        let login = self.switching()?.signed_in(dir)?.filter(|l| !self.platform.about(l).blank);
        let mut email = None;
        if let Some(login) = login {
            let id = self.platform.about(&login).id.ok_or("the new login has no account id")?;
            let store = self.open_store()?;
            store.keep(&id, &login)?;
            step("adopted");
            // A live login that altctl cannot read is another matter: the new one is safe in the store.
            if self.live_id().is_ok_and(|live| live.as_ref() == Some(&id)) {
                self.install(&store, &id, true)?;
            }
            let known = store.get(&id)?.map(|r| self.platform.about(&r.credential).email).filter(|e| !e.is_empty());
            email = known.or(Some(id));
        }
        fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(email)
    }

    /// The directories of sign-ins that were interrupted.
    fn sign_ins(&self) -> impl Iterator<Item = std::path::PathBuf> {
        fs::read_dir(&self.state).into_iter().flatten().flatten().filter_map(|entry| {
            let pid = entry.file_name().to_str()?.strip_prefix(SIGN_IN)?.to_string();
            (!Path::new("/proc").join(pid).exists()).then(|| entry.path())
        })
    }

    /// The same, for somebody who is not alone yet and only wants to know the accounts.
    pub fn finish_sign_ins(&self) -> Result<(), String> {
        if self.sign_ins().next().is_none() {
            return Ok(());
        }
        let _alone = self.alone()?;
        self.recover()
    }

    /// Finishes what a sign-in left when it was interrupted. The caller is alone.
    pub fn recover(&self) -> Result<(), String> {
        self.sign_ins().try_for_each(|dir| self.adopt(&dir).map(drop))
    }

    /// Forgets the login of an account that is not active. Returns its email.
    /// The claims in grants.json stay: a saved reset works once, also after a new sign-in.
    pub fn remove(&self, wanted: &str) -> Result<String, String> {
        let switching = self.switching()?;
        let _alone = self.alone()?;
        // What an interrupted sign-in left would bring it back.
        self.recover()?;
        let logins = self.logins(Timestamp::now());
        let login = logins.find(wanted)?;
        if logins.active.as_ref() == Some(&login.id) {
            return Err(format!("{} is active. First use another one: {} <name>", login.email, self.command("switch")));
        }
        switching.forget(&self.home, &login.credential)?;
        self.open_store()?.remove(&login.id)?;
        Ok(login.email.clone())
    }
}
