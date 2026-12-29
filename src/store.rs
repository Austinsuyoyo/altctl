//! The logins of the accounts that are not active, one directory for each platform.
//! For the active one it holds a copy that nobody uses.

use crate::platform::Credential;
use crate::{files, json};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Record {
    #[serde(flatten)]
    pub credential: Credential,
    /// The server refused it for good.
    #[serde(default)]
    pub dead: bool,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open(dir: PathBuf) -> Result<Store, String> {
        files::private_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(Store { dir })
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    pub fn get(&self, id: &str) -> Result<Option<Record>, String> {
        let bytes = files::read(&self.file(id)).map_err(|e| format!("store: {e}"))?;
        bytes.map(|b| serde_json::from_slice(&b).map_err(|e| format!("store: {id}: {}", json::error(&e)))).transpose()
    }

    pub fn put(&self, id: &str, record: &Record) -> Result<(), String> {
        let bytes = serde_json::to_vec(record).map_err(|e| json::error(&e))?;
        files::write_atomic(&self.file(id), &bytes).map_err(|e| format!("store: {e}"))
    }

    /// Stores a login that works now, and keeps what is known about its account.
    pub fn keep(&self, id: &str, login: &Credential) -> Result<(), String> {
        let old = self.get(id)?;
        let mut new = Record { credential: login.clone(), dead: false };
        if let Some(old) = old.as_ref().filter(|_| login.account.is_null()) {
            new.credential.account = old.credential.account.clone();
        }
        if old.as_ref() == Some(&new) { Ok(()) } else { self.put(id, &new) }
    }

    pub fn remove(&self, id: &str) -> Result<(), String> {
        files::remove(&self.file(id)).map_err(|e| format!("store: {e}"))
    }

    pub fn ids(&self) -> Result<Vec<String>, String> {
        let entries = std::fs::read_dir(&self.dir).map_err(|e| format!("store: {e}"))?;
        let mut ids: Vec<String> = entries.flatten().filter_map(|e| e.file_name().to_str()?.strip_suffix(".json").map(String::from)).collect();
        ids.sort();
        Ok(ids)
    }
}
