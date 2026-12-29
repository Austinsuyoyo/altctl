//! A new version of a program is tried out before altctl touches its files again.
//!
//! The scripts are in tests/lab. They check the login files with made-up accounts and without network.

use crate::files;
use crate::platform::{Place, Trial};
use crate::program;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use std::fs;
use std::process::Output;

/// The exit code of the script when this computer cannot run it.
const NOT_HERE: i32 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Passed,
    Failed,
    /// Nobody knows. The versions before worked, so altctl goes on.
    NotPossible,
    /// Failed, and the user wants to go on.
    Accepted,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Check {
    pub version: String,
    pub outcome: Outcome,
    pub at: Timestamp,
    pub said: String,
}

fn known(place: &Place) -> Option<Check> {
    serde_json::from_slice(&files::read(&place.state.join("checked.json")).ok()??).ok()
}

fn keep(place: &Place, check: &Check) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(check).map_err(|e| e.to_string())?;
    files::private_dir(&place.state).and_then(|()| files::write_atomic(&place.state.join("checked.json"), &bytes)).map_err(|e| format!("check: {e}"))
}

/// The version of the program that is installed now, if it is one to try out.
fn version(place: &Place) -> Option<String> {
    place.platform.switching()?.trial(&place.home).map(|t| t.version)
}

/// Is there a test for the program that is installed now?
pub fn can_check(place: &Place) -> bool {
    version(place).is_some()
}

/// May altctl change the files of the program that is installed now?
pub fn allowed(place: &Place) -> Result<(), String> {
    let (Some(version), program) = (version(place), place.platform.program()) else { return Ok(()) };
    match known(place).filter(|c| c.version == version) {
        Some(check) if check.outcome == Outcome::Failed => {
            Err(format!("{program} {version} works differently: no switches. See: {}", place.command("check")))
        }
        Some(_) => Ok(()),
        None => Err(format!("{program} {version} is not checked yet")),
    }
}

/// Checks a version that is new here. The result, if there was something to check.
pub fn ensure(place: &Place) -> Result<Option<Check>, String> {
    match version(place) {
        Some(version) if known(place).is_none_or(|c| c.version != version) => check(place).map(Some),
        _ => Ok(None),
    }
}

pub fn check(place: &Place) -> Result<Check, String> {
    let Trial { version, script } = trial(place)?;
    files::private_dir(&place.state).map_err(|e| e.to_string())?;
    let (outcome, said) = match run(place, script) {
        Err(e) => (Outcome::NotPossible, e.to_string()),
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout).to_string() + &String::from_utf8_lossy(&out.stderr);
            match out.status.code() {
                Some(0) => (Outcome::Passed, text),
                // Also without Python.
                Some(NOT_HERE | program::NOT_FOUND) => (Outcome::NotPossible, text),
                _ => (Outcome::Failed, text),
            }
        }
    };
    let check = Check { version, outcome, at: Timestamp::now(), said };
    keep(place, &check)?;
    Ok(check)
}

fn trial(place: &Place) -> Result<Trial, String> {
    let why = "it is not from its own installer, or altctl has no test for it";
    place.switching()?.trial(&place.home).ok_or_else(|| format!("nothing to try out for {}: {why}", place.platform.program()))
}

pub fn accept(place: &Place) -> Result<String, String> {
    let version = trial(place)?.version;
    keep(place, &Check { version: version.clone(), outcome: Outcome::Accepted, at: Timestamp::now(), said: String::new() })?;
    Ok(version)
}

fn run(place: &Place, script: &str) -> std::io::Result<Output> {
    // After an update of altctl the running one has a file without a name.
    let altctl = std::env::current_exe()?.to_string_lossy().trim_end_matches(" (deleted)").to_string();
    let mut command = program::limited(&place.home, 400);
    match std::env::var_os("ALTCTL_TEST_LAB").filter(|_| cfg!(debug_assertions)) {
        Some(stub) => command.arg("sh").arg(stub),
        None => {
            let file = place.state.join("lab.py");
            fs::write(&file, script)?;
            command.args(["python3", "-B"]).arg(file).arg("--retry")
        }
    };
    command.env("ALTCTL_BIN", altctl).output()
}
