use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::sqlite::{create_dir, private_open};
use crate::domain::is_sha256_hex;

#[derive(Debug, thiserror::Error)]
pub enum BlobError {
    #[error("blob name is not a SHA-256 hex digest")]
    BadHash,
    #[error("blob bytes do not match their SHA-256")]
    HashMismatch,
    #[error("blob store i/o error")]
    Io(#[from] std::io::Error),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Put {
    Written,
    Existing,
}

#[derive(Clone, Debug)]
pub struct BlobStore {
    root: PathBuf,
}

pub fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

impl BlobStore {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn beside(db: &Path) -> Self {
        Self::new(db.parent().unwrap_or(Path::new("")).join("blobs"))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self, sha256: &str) -> Result<PathBuf, BlobError> {
        if !is_sha256_hex(sha256) {
            return Err(BlobError::BadHash);
        }
        Ok(self.root.join(sha256))
    }

    pub fn has(&self, sha256: &str) -> Result<bool, BlobError> {
        Ok(self.path(sha256)?.is_file())
    }

    pub fn put(&self, sha256: &str, bytes: &[u8]) -> Result<Put, BlobError> {
        let target = self.path(sha256)?;
        if hex_digest(bytes) != sha256 {
            return Err(BlobError::HashMismatch);
        }
        self.prepare_root()?;
        if matches!(fs::read(&target), Ok(existing) if hex_digest(&existing) == sha256) {
            return Ok(Put::Existing);
        }
        let tmp = self.root.join(format!("{sha256}.tmp"));
        match fs::remove_file(&tmp) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        if let Err(e) = write_durable(&tmp, bytes).and_then(|()| fs::rename(&tmp, &target)) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        Ok(Put::Written)
    }

    pub fn list(&self) -> Result<Vec<String>, BlobError> {
        let entries = match fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
        };
        let mut out = Vec::new();
        for entry in entries {
            if let Ok(name) = entry?.file_name().into_string()
                && is_sha256_hex(&name)
            {
                out.push(name);
            }
        }
        out.sort();
        Ok(out)
    }

    pub fn remove(&self, sha256: &str) -> Result<(), BlobError> {
        match fs::remove_file(self.path(sha256)?) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    pub fn sync(&self) -> Result<(), BlobError> {
        #[cfg(unix)]
        File::open(&self.root)?.sync_all()?;
        Ok(())
    }

    fn prepare_root(&self) -> std::io::Result<()> {
        create_dir(&self.root)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&self.root, fs::Permissions::from_mode(0o700))?;
        }
        Ok(())
    }
}

fn write_durable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = private_open(OpenOptions::new().write(true).create_new(true)).open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}
