//! Content-addressed part store: `parts/<aa>/<sha256>.bin`, each part written once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn sha256(b: &[u8]) -> String {
    hex(&Sha256::digest(b))
}

pub fn unhex(s: &str) -> Result<Vec<u8>, String> {
    if !s.len().is_multiple_of(2) {
        return Err(format!("odd-length hex {s:?}"));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| format!("hex {s:?}: {e}")))
        .collect()
}

pub struct Parts {
    root: PathBuf,
    cache: HashMap<String, Arc<Vec<u8>>>,
    writing: bool,
    /// Bytes and files written (write mode).
    pub bytes: u64,
    pub files: u64,
}

impl Parts {
    /// A store that writes new parts under `root` (and keeps them in memory).
    pub fn create(root: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
        Ok(Self {
            root: root.to_path_buf(),
            cache: HashMap::new(),
            writing: true,
            bytes: 0,
            files: 0,
        })
    }

    /// A read-only store over `root`.
    pub fn open(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            cache: HashMap::new(),
            writing: false,
            bytes: 0,
            files: 0,
        }
    }

    fn path(&self, sha: &str) -> PathBuf {
        self.root.join(&sha[..2]).join(format!("{sha}.bin"))
    }

    /// Store `data`; returns its SHA-256.
    pub fn put(&mut self, data: &[u8]) -> Result<String, String> {
        let sha = sha256(data);
        if !self.writing {
            return Err("part store is read-only".into());
        }
        if !self.cache.contains_key(&sha) {
            let p = self.path(&sha);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&p, data).map_err(|e| format!("{}: {e}", p.display()))?;
            self.bytes += data.len() as u64;
            self.files += 1;
            self.cache.insert(sha.clone(), Arc::new(data.to_vec()));
        }
        Ok(sha)
    }

    /// Read part `sha`, checking its digest.
    pub fn get(&mut self, sha: &str) -> Result<Arc<Vec<u8>>, String> {
        if let Some(b) = self.cache.get(sha) {
            return Ok(b.clone());
        }
        if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err(format!("bad part id {sha:?}"));
        }
        let p = self.path(sha);
        let data = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        if sha256(&data) != sha {
            return Err(format!("part {sha} is corrupt"));
        }
        let data = Arc::new(data);
        self.cache.insert(sha.to_string(), data.clone());
        Ok(data)
    }
}
