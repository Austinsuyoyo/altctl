//! Paths, and a write that a crash cannot leave half done.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// What altctl has under the home of the user. `Paths::at` leads to the part of one platform.
#[derive(Clone)]
pub struct Paths {
    pub home: PathBuf,
    pub config: PathBuf,
}

impl Paths {
    pub fn under(home: &Path) -> Paths {
        Paths { home: home.into(), config: home.join(".config/altctl/config.toml") }
    }

    /// What altctl notes that is not about one platform.
    pub fn state(&self) -> PathBuf {
        self.home.join(".local/state/altctl")
    }

    /// One altctl at a time changes the config and the caps that take its place for a while. Nobody waits for a server
    /// meanwhile, so this is another lock than the one of a platform.
    pub fn alone_with_config(&self) -> Result<File, String> {
        let state = self.state();
        private_dir(&state).and_then(|()| lock(&state.join("config.lock"))).map_err(|e| format!("{}: {e}", state.display()))
    }
}

pub fn private_dir(dir: &Path) -> io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)
}

/// None: there is no such file.
pub fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Dies here when a test asks for it. Release builds have no such switch.
pub fn step(name: &str) {
    if cfg!(debug_assertions) && std::env::var("ALTCTL_ABORT_AT").is_ok_and(|v| v == name) {
        std::process::abort();
    }
}

/// Not the names that the programs use in the same directories.
const TEMP: &str = ".tmp.altctl-";

/// Removes what a process left that died while it wrote: a part of a file, mostly with a token.
fn sweep(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|n| n.rsplit_once(TEMP)).map(|n| n.1);
        if pid.is_some_and(|pid| !Path::new("/proc").join(pid).exists()) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // A rename onto a link would replace the link, not the file.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_owned();
    name.push(format!("{TEMP}{}", std::process::id()));
    sweep(dir);
    let temp = dir.join(name);
    let write = || {
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        fs::rename(&temp, path)?;
        File::open(dir)?.sync_all()
    };
    write().inspect_err(|_| drop(fs::remove_file(&temp)))
}

/// Removes a file, and what a dead process left of it.
pub fn remove(path: &Path) -> io::Result<()> {
    let dir = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    sweep(dir);
    fs::remove_file(path)?;
    File::open(dir)?.sync_all()
}

/// A file only for its lock.
pub fn open(path: &Path) -> io::Result<File> {
    OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(path)
}

/// Held until the file is dropped.
pub fn lock(path: &Path) -> io::Result<File> {
    let file = open(path)?;
    file.lock()?;
    Ok(file)
}
