//! A home directory, a server that accepts every refresh token once, and a stand-in for Claude Code.
#![allow(dead_code)]

use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

pub const CONFIG: &str = r#"
timezone = "Asia/Taipei"
[work]
days = []
start = "09:00"
end = "18:00"
[default]
five_hour = 97
five_hour_work = 40
weekly = 20
steps = [{ from = "-1d", five_hour_work = 97, weekly = 100 }]
[[accounts]]
email = "own@example.com"
fallback = true
five_hour_work = 97
weekly = 100
[[accounts]]
email = "ann@example.com"
steps = []
[[accounts]]
email = "bob@example.com"
steps = []
"#;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fault {
    None,
    /// The server spends the token, and the reply never arrives.
    LostReply,
    Busy,
    /// Every answer takes half a second.
    Slow,
    /// The request was wrong, not the login.
    Rejected,
}

pub struct World {
    /// The generation of the only refresh token that still works.
    pub generation: BTreeMap<String, u32>,
    pub usage: BTreeMap<String, (f64, f64)>,
    pub fault: Fault,
    /// Saved limit resets: name of the account, id, how many are left. "fable-..." empties only that model.
    pub grants: Vec<(String, String, u32)>,
    /// Every claim that was counted: request id, account, the week in percent.
    pub claims: Vec<(String, String, f64)>,
    /// Claims that a test moved here because the user made them.
    pub pressed: Vec<(String, String, f64)>,
    pub renewals: u32,
    /// Renewals that a busy server did not make.
    pub refused: u32,
    pub reused: Vec<String>,
    /// Accounts whose newest token reached nobody.
    pub lost: BTreeSet<String>,
    /// The locks of Claude Code. No request may arrive while altctl holds one.
    pub locks: Vec<PathBuf>,
    pub asked_under_lock: bool,
}

pub struct Server {
    pub url: String,
    pub world: Arc<Mutex<World>>,
}

/// Days until the week of an account resets.
fn resets_in(name: &str) -> i64 {
    match name {
        "ann" => 2,
        "bob" => 3,
        _ => 5,
    }
}

impl World {
    fn offers(&self, name: &str, is_claude_code: bool) -> Value {
        if !is_claude_code {
            return json!({ "five_hour": null, "seven_day": null, "cedar_ember": { "eligible": false, "ineligible_reason": "surface", "grants": [] } });
        }
        let ends = (Timestamp::now() + SignedDuration::from_hours(24 * 30)).to_string();
        let own = self.grants.iter().filter(|g| g.0 == name && g.2 > 0);
        let list: Vec<Value> = own.map(|(_, id, left)| {
            let fable = id.starts_with("fable");
            let clears = if fable { json!(["seven_day_overage_included"]) } else { json!(["five_hour", "seven_day"]) };
            let used = if fable { json!({ "seven_day_overage_included": 43.0 }) } else { json!({}) };
            json!({ "id": id, "resets_left": left, "clears": clears, "usable_now": !id.ends_with("later"), "paused": false, "ends_at": ends, "gives_back_weekly": fable, "percent_used": used })
        }).collect();
        json!({ "five_hour": null, "seven_day": null, "cedar_ember": { "eligible": !list.is_empty(), "ineligible_reason": "no_grant", "grants": list } })
    }

    /// Counts a request id once, as the real server does.
    fn claim(&mut self, name: &str, body: &Value) -> &'static str {
        let (request, id) = (body["request_id"].as_str().unwrap(), body["grant_id"].as_str().unwrap());
        assert_eq!(body["program"], "cedar_ember");
        if self.claims.iter().chain(&self.pressed).any(|c| c.0 == request) {
            return "reset";
        }
        let Some(grant) = self.grants.iter_mut().find(|g| g.0 == name && g.1 == id && g.2 > 0) else { return "already_used" };
        grant.2 -= 1;
        let (five, week) = self.usage.get(name).copied().unwrap_or_default();
        self.usage.insert(name.into(), if id.starts_with("fable") { (five, week) } else { (0.0, 0.0) });
        self.claims.push((request.into(), name.into(), week));
        "reset"
    }

    pub fn renew(&mut self, token: &str) -> Option<Value> {
        let (name, generation) = token.strip_prefix("rt-")?.rsplit_once('-')?;
        let known = self.generation.get_mut(name)?;
        if generation.parse() != Ok(*known) {
            self.reused.push(token.into());
            return None;
        }
        *known += 1;
        self.renewals += 1;
        Some(json!({ "access_token": format!("at-{name}-{known}"), "refresh_token": format!("rt-{name}-{known}"), "expires_in": 28800 }))
    }
}

impl Server {
    pub fn start(names: &[&str]) -> Server {
        let world = Arc::new(Mutex::new(World {
            generation: names.iter().map(|n| (n.to_string(), 1)).collect(),
            usage: BTreeMap::new(),
            fault: Fault::None,
            grants: Vec::new(),
            claims: Vec::new(),
            pressed: Vec::new(),
            renewals: 0,
            refused: 0,
            reused: Vec::new(),
            lost: BTreeSet::new(),
            locks: Vec::new(),
            asked_under_lock: false,
        }));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let shared = world.clone();
        thread::spawn(move || {
            listener.incoming().flatten().for_each(|s| {
                drop(thread::spawn({
                    let w = shared.clone();
                    move || answer(s, &w)
                }))
            })
        });
        Server { url, world }
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut World) -> T) -> T {
        f(&mut self.world.lock().unwrap())
    }
}

/// Not one that a crash left: nobody waits for those.
fn held(lock: &Path) -> bool {
    fs::metadata(lock).and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|age| age < Duration::from_secs(60)))
}

fn answer(mut stream: TcpStream, world: &Mutex<World>) {
    let mut bytes = Vec::new();
    let mut chunk = [0; 4096];
    let (head, body) = loop {
        let n = stream.read(&mut chunk).unwrap_or(0);
        bytes.extend(&chunk[..n]);
        let text = String::from_utf8_lossy(&bytes).to_string();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head.to_lowercase().lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0);
            if body.len() >= length {
                break (head.to_string(), body.to_string());
            }
        }
        if n == 0 {
            return;
        }
    };
    if world.lock().unwrap().fault == Fault::Slow {
        // Long enough to see a lock that is held during a request.
        for _ in 0..50 {
            thread::sleep(Duration::from_millis(10));
            let mut w = world.lock().unwrap();
            w.asked_under_lock |= w.locks.iter().any(|l| held(l));
        }
    }
    let mut world = world.lock().unwrap();
    world.asked_under_lock |= world.locks.iter().any(|l| held(l));
    let bearer = head.to_lowercase().lines().find_map(|l| Some(l.strip_prefix("authorization: bearer at-")?.trim().to_string())).unwrap_or_default();
    let who = bearer.rsplit_once('-').map_or("", |t| t.0).to_string();
    let is_claude_code = head.contains("claude-cli/9.9.9 (external, cli)");
    let (code, reply) = if head.starts_with("GET") && head.contains("cedar_ember=1") {
        (200, world.offers(&who, is_claude_code))
    } else if head.starts_with("POST /api/organizations/team/reset_rate_limits") {
        assert!(is_claude_code);
        if world.fault == Fault::Busy {
            (503, json!({}))
        } else {
            let result = world.claim(&who, &serde_json::from_str::<Value>(&body).unwrap());
            if world.fault == Fault::LostReply {
                return;
            }
            (200, json!({ "result": result }))
        }
    } else if head.starts_with("POST /v1/oauth/token") {
        let token = serde_json::from_str::<Value>(&body).unwrap()["refresh_token"].as_str().unwrap().to_string();
        match world.fault {
            Fault::Busy => {
                world.refused += 1;
                (503, json!({}))
            }
            Fault::Rejected => (400, json!({ "error": "invalid_client" })),
            fault => {
                let reply = world.renew(&token);
                if fault == Fault::LostReply {
                    if reply.is_some() {
                        world.lost.insert(token[3..].rsplit_once('-').unwrap().0.into());
                    }
                    return;
                }
                reply.map_or((400, json!({ "error": "invalid_grant" })), |r| (200, r))
            }
        }
    } else {
        let (five, week) = world.usage.get(&who).copied().unwrap_or_default();
        let resets = Timestamp::now() + SignedDuration::from_hours(24 * resets_in(&who));
        let five_resets = Timestamp::now() + SignedDuration::from_hours(4);
        (
            200,
            json!({ "five_hour": { "utilization": five, "resets_at": five_resets.to_string() }, "seven_day": { "utilization": week, "resets_at": resets.to_string() } }),
        )
    };
    let reply = reply.to_string();
    let _ = stream.write_all(format!("HTTP/1.1 {code} X\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len()).as_bytes());
}

pub fn login(name: &str, generation: u32, minutes: i64) -> Value {
    let ms = |d| (Timestamp::now() + SignedDuration::from_mins(d)).as_millisecond();
    json!({
        "accessToken": format!("at-{name}-{generation}"), "refreshToken": format!("rt-{name}-{generation}"),
        "expiresAt": ms(minutes), "refreshTokenExpiresAt": ms(60 * 24 * 20), "scopes": ["user:inference"],
        "accountUuid": name, "organizationUuid": "team", "somethingNew": { "keep": [1, 2.50, 1e3] },
    })
}

pub fn account(name: &str) -> Value {
    json!({ "accountUuid": name, "emailAddress": format!("{name}@example.com"), "organizationUuid": "team", "seatTier": "x" })
}

/// What Claude Code keeps next to the login. Odd on purpose: every byte of it must survive.
pub const REST: &str = r#""projects": {"/x": {"n": 1.50, "big": 12345678901234567890123, "e": 1E5, "t": "\u00e9\/"}},
  "numStartups": 7"#;

pub struct Home {
    pub dir: PathBuf,
    pub server: Server,
}

static COUNT: AtomicU32 = AtomicU32::new(0);

impl Home {
    /// own is active; every other account is in the store.
    pub fn new(names: &[&str]) -> Home {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("home-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        let _ = fs::remove_dir_all(&dir);
        for sub in [".claude", ".config/altctl", ".local/share/altctl/claude", ".local/state/altctl/claude", "bin"] {
            fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let home = Home { dir, server: Server::start(names) };
        home.server.with(|w| w.locks = home.lock_dirs().to_vec());
        home.install_claude("9.9.9");
        home.checked("9.9.9", "passed");
        fs::write(home.dir.join(".config/altctl/config.toml"), CONFIG).unwrap();
        fs::write(home.dir.join(".claude.json"), format!("{{\n  \"oauthAccount\": {},\n  {REST}\n}}", account(names[0]))).unwrap();
        Home::private(&home.dir.join(".claude.json"));
        home.write_live(&login(names[0], 1, 300));
        for name in &names[1..] {
            home.write_stored(name, &login(name, 1, 300));
        }
        home
    }

    pub fn write_live(&self, login: &Value) {
        fs::write(self.live(), format!(r#"{{"claudeAiOauth":{login},"mcpOAuth":{{"server":{{"n":1.5}}}}}}"#)).unwrap();
        Home::private(&self.live());
    }

    pub fn write_stored(&self, name: &str, login: &Value) {
        fs::write(self.stored(name), json!({ "login": login, "account": account(name) }).to_string()).unwrap();
    }

    fn private(file: &Path) {
        fs::set_permissions(file, fs::Permissions::from_mode(0o600)).unwrap();
    }

    pub fn checked(&self, version: &str, outcome: &str) {
        let check = json!({ "version": version, "outcome": outcome, "at": Timestamp::now().to_string(), "said": "" });
        fs::write(self.dir.join(".local/state/altctl/claude/checked.json"), check.to_string()).unwrap();
    }

    /// As the installer of Claude Code leaves it: a link to a file with the name of the version.
    pub fn install_claude(&self, version: &str) {
        let (versions, link) = (self.dir.join(".local/share/claude/versions"), self.dir.join(".local/bin/claude"));
        fs::create_dir_all(&versions).unwrap();
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        fs::write(versions.join(version), "").unwrap();
        let _ = fs::remove_file(&link);
        std::os::unix::fs::symlink(versions.join(version), link).unwrap();
    }

    pub fn live(&self) -> PathBuf {
        self.dir.join(".claude/.credentials.json")
    }

    pub fn stored(&self, name: &str) -> PathBuf {
        self.dir.join(format!(".local/share/altctl/claude/{name}.team.json"))
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_altctl"));
        c.args(args).env_clear().env("HOME", &self.dir).env("ALTCTL_TEST_API", &self.server.url);
        c.env("PATH", format!("{}:/usr/bin:/bin", self.dir.join("bin").display()));
        c
    }

    pub fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    pub fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }

    pub fn fails(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(!out.status.success(), "{args:?} worked: {}", String::from_utf8_lossy(&out.stdout));
        String::from_utf8(out.stderr).unwrap()
    }

    pub fn json(path: &Path) -> Value {
        serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
    }

    pub fn active(&self) -> String {
        Home::json(&self.live())["claudeAiOauth"]["accountUuid"].as_str().unwrap().into()
    }

    /// The token that altctl or Claude Code would use next for this account.
    pub fn token(&self, name: &str) -> String {
        let login =
            if self.active() == name { Home::json(&self.live())["claudeAiOauth"].clone() } else { Home::json(&self.stored(name))["login"].clone() };
        login["refreshToken"].as_str().unwrap().into()
    }

    /// Every account can still renew its login, and the files of Claude Code are whole.
    pub fn check(&self) {
        let (generation, lost, under_lock) = self.server.with(|w| (w.generation.clone(), w.lost.clone(), w.asked_under_lock));
        assert!(!under_lock, "a request while Claude Code had to wait");
        for (name, generation) in generation.into_iter().filter(|(name, _)| !lost.contains(name)) {
            assert_eq!(self.token(&name), format!("rt-{name}-{generation}"), "the login of {name} is lost");
        }
        let active = self.active();
        assert_eq!(Home::json(&self.dir.join(".claude.json"))["oauthAccount"], account(&active), "oauthAccount of another account");
        let config = fs::read_to_string(self.dir.join(".claude.json")).unwrap();
        assert!(config.contains(REST), "{config}");
        assert!(fs::read_to_string(self.live()).unwrap().ends_with(r#""mcpOAuth":{"server":{"n":1.5}}}"#));
        assert_eq!(self.locks(), Vec::<PathBuf>::new(), "left locks");
        for file in [self.live(), self.dir.join(".claude.json")] {
            assert_eq!(fs::metadata(file).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    pub fn lock_dirs(&self) -> [PathBuf; 4] {
        [".claude/.oauth_refresh.lock", ".claude.lock", ".claude.json.lock", ".claude/.storage-write.lock"].map(|l| self.dir.join(l))
    }

    pub fn locks(&self) -> Vec<PathBuf> {
        self.lock_dirs().into_iter().filter(|l| l.exists()).collect()
    }

    /// As if the locks that a crash left were two minutes old.
    pub fn age_locks(&self) {
        for lock in self.locks() {
            assert!(Command::new("touch").args(["-d", "-130 seconds"]).arg(lock).status().unwrap().success());
        }
    }

    /// Renews the active login in the order in which Claude Code does it. False: a lock was taken.
    pub fn claude_renews(&self) -> bool {
        let [primary, legacy, _, storage] = self.lock_dirs();
        if fs::create_dir(&primary).is_err() {
            return false;
        }
        if fs::create_dir(&legacy).is_err() {
            fs::remove_dir(&primary).unwrap();
            return false;
        }
        let mut file = Home::json(&self.live());
        let old = file["claudeAiOauth"]["refreshToken"].as_str().unwrap().to_string();
        let new = self.server.with(|w| w.renew(&old)).expect("Claude Code found a token that was used before");
        thread::sleep(Duration::from_millis(5));
        file["claudeAiOauth"]["accessToken"] = new["access_token"].clone();
        file["claudeAiOauth"]["refreshToken"] = new["refresh_token"].clone();
        let start = Instant::now();
        while fs::create_dir(&storage).is_err() {
            assert!(start.elapsed() < Duration::from_secs(8), "nobody releases the storage lock");
            thread::sleep(Duration::from_millis(1));
        }
        let temp = self.dir.join(".claude/.credentials.json.tmp.claude");
        fs::write(&temp, file.to_string()).unwrap();
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o600)).unwrap();
        fs::rename(&temp, self.live()).unwrap();
        for lock in [&storage, &legacy, &primary] {
            fs::remove_dir(lock).unwrap();
        }
        true
    }

    /// A program named claude that signs in as this account when it is told to.
    pub fn fake_claude(&self, name: &str, login: Option<&Value>) {
        let write = login.map_or(String::new(), |l| {
            format!(
                "printf '%s' '{}' > \"$CLAUDE_CONFIG_DIR/.credentials.json\"\nprintf '%s' '{}' > \"$CLAUDE_CONFIG_DIR/.claude.json\"\n",
                json!({ "claudeAiOauth": l }),
                json!({ "oauthAccount": account(name) })
            )
        });
        let script = format!(
            "#!/bin/sh\n[ \"$*\" = 'auth login --claudeai' ] || exit 9\n[ -d \"$CLAUDE_CONFIG_DIR\" ] || exit 8\n[ -z \"$ANTHROPIC_API_KEY\" ] || exit 7\nstat -c %a \"$CLAUDE_CONFIG_DIR\" > \"$HOME/mode\"\necho \"$BROWSER\" > \"$HOME/browser\"\n{write}exit {}\n",
            i32::from(login.is_none())
        );
        let file = self.dir.join("bin/claude");
        // Written by another process: a test that forks meanwhile would keep the file open, and exec refuses that.
        fs::write(self.dir.join("script"), script).unwrap();
        assert!(Command::new("install").arg("-m755").arg(self.dir.join("script")).arg(&file).status().unwrap().success());
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        if !thread::panicking() {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}
