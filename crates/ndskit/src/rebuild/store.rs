//! Content-addressed part store: `parts/<aa>/<sha256>.bin`, each part written once.
//!
//! Parts live on disk only: the store remembers which ids it has written, never their
//! bytes, so unpacking and packing a cartridge hold one object at a time rather than the
//! whole decoded image (reads come back through the page cache).

use std::collections::HashSet;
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
    written: HashSet<String>,
    writing: bool,
    /// Bytes and files written (write mode).
    pub bytes: u64,
    pub files: u64,
}

impl Parts {
    /// A store that writes new parts under `root`.
    pub fn create(root: &Path) -> Result<Self, String> {
        std::fs::create_dir_all(root).map_err(|e| format!("{}: {e}", root.display()))?;
        Ok(Self {
            root: root.to_path_buf(),
            written: HashSet::new(),
            writing: true,
            bytes: 0,
            files: 0,
        })
    }

    /// A read-only store over `root`.
    pub fn open(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            written: HashSet::new(),
            writing: false,
            bytes: 0,
            files: 0,
        }
    }

    fn path(&self, sha: &str) -> PathBuf {
        part_path(&self.root, sha)
    }

    /// The stored size of part `sha` (0 when it is missing or the id is malformed).
    pub fn len_of(&self, sha: &str) -> u64 {
        if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
            return 0;
        }
        std::fs::metadata(self.path(sha)).map_or(0, |m| m.len())
    }

    /// The directory the parts live in.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Store `data`; returns its SHA-256.
    pub fn put(&mut self, data: &[u8]) -> Result<String, String> {
        let sha = sha256(data);
        if !self.writing {
            return Err("part store is read-only".into());
        }
        if !self.written.contains(&sha) {
            let p = self.path(&sha);
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
            }
            std::fs::write(&p, data).map_err(|e| format!("{}: {e}", p.display()))?;
            self.bytes += data.len() as u64;
            self.files += 1;
            self.written.insert(sha.clone());
        }
        Ok(sha)
    }

    /// Read part `sha`, checking its digest.
    pub fn get(&mut self, sha: &str) -> Result<Arc<Vec<u8>>, String> {
        read_part(&self.root, sha).map(Arc::new)
    }
}

fn part_path(root: &Path, sha: &str) -> PathBuf {
    root.join(&sha[..2]).join(format!("{sha}.bin"))
}

/// Read part `sha` from the store at `root`, checking its digest (usable from worker
/// threads without the store itself).
pub fn read_part(root: &Path, sha: &str) -> Result<Vec<u8>, String> {
    if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("bad part id {sha:?}"));
    }
    let p = part_path(root, sha);
    let data = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    if sha256(&data) != sha {
        return Err(format!("part {sha} is corrupt"));
    }
    Ok(data)
}
