//! Programs that altctl runs by itself, and the ones that the user has open.

use jiff::{SignedDuration, Timestamp};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// `timeout` exits with this when it had to end the program.
pub const TOO_SLOW: i32 = 124;
/// And with this when there is no such program.
pub const NOT_FOUND: i32 = 127;

/// The program and its arguments come after this. It is ended after so many seconds, so that it never stops altctl.
pub fn limited(home: &Path, seconds: u32) -> Command {
    // The service has a PATH without the user's own programs.
    let mut path = home.join(".local/bin").into_os_string();
    path.push(":");
    path.push(std::env::var_os("PATH").unwrap_or_default());
    let mut command = Command::new("timeout");
    command.args(["-k", "10", &seconds.to_string()]).env("PATH", path).stdin(Stdio::null());
    command
}

/// When the open programs started whose file has such a name. `ours` gets a variable of their environment as a path.
pub fn open(name: &str, ours: impl Fn(&dyn Fn(&str) -> Option<PathBuf>) -> bool) -> Vec<Timestamp> {
    let mut started = Vec::new();
    for process in fs::read_dir("/proc").into_iter().flatten().flatten().map(|e| e.path()) {
        let file = fs::read_link(process.join("exe")).unwrap_or_default();
        if !file.file_name().is_some_and(|n| n.as_bytes().starts_with(name.as_bytes())) {
            continue;
        }
        let environment = fs::read(process.join("environ")).unwrap_or_default();
        let variable = |key: &str| {
            let mut rows = environment.split(|b| *b == 0).filter_map(|row| row.strip_prefix(key.as_bytes())?.strip_prefix(b"="));
            rows.find(|v| !v.is_empty()).map(|v| PathBuf::from(OsStr::from_bytes(v)))
        };
        if ours(&variable) {
            // Of one that nobody can tell the start of, the worst: it was there before.
            started.push(start(&process).unwrap_or(Timestamp::MIN));
        }
    }
    started
}

/// Never later than it was: a program must not seem to have the login of a switch that came right after its start.
fn start(process: &Path) -> Option<Timestamp> {
    let now = Timestamp::now();
    let read = |path: PathBuf| fs::read_to_string(path).ok();
    // The name of the program stands in brackets and can hold anything. The start is the 20th word after it, in
    // hundredths of a second since the computer started.
    let ticks: f64 = read(process.join("stat"))?.rsplit_once(')')?.1.split_whitespace().nth(19)?.parse().ok()?;
    let uptime: f64 = read("/proc/uptime".into())?.split_whitespace().next()?.parse().ok()?;
    // The uptime leaves out what is less than a hundredth.
    now.checked_sub(SignedDuration::try_from_secs_f64(uptime + 0.01 - ticks / 100.0).ok()?).ok()
}
