use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::AuthorityError;
use crate::cli::config::write_private_file;

pub(super) const ROOT: &str = "root.crt";
pub(super) const INTERMEDIATE: &str = "intermediate.pem";
pub(super) const SERVER: &str = "server.pem";

pub(super) struct TlsDir {
    data_dir: PathBuf,
    dir: PathBuf,
    staging: PathBuf,
}

impl TlsDir {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            dir: data_dir.join("tls"),
            staging: data_dir.join("tls.tmp"),
        }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    /// Only "not found" counts as absent: any other failure must not look like a first start.
    pub fn exists(&self) -> Result<bool, AuthorityError> {
        match fs::symlink_metadata(&self.dir) {
            Ok(_) => Ok(true),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(io_error(&self.dir)(e)),
        }
    }

    pub fn remove_staging(&self) -> Result<(), AuthorityError> {
        ignore_missing(fs::remove_dir_all(&self.staging)).map_err(io_error(&self.staging))
    }

    /// All files appear at once, by renaming the staging directory.
    pub fn create(&self, files: &[(&str, &str)]) -> Result<(), AuthorityError> {
        create_private_dir(&self.staging).map_err(io_error(&self.staging))?;
        for (name, content) in files {
            let path = self.staging.join(name);
            write_private_file(&path, content.as_bytes()).map_err(io_error(&path))?;
        }
        sync_dir(&self.staging).map_err(io_error(&self.staging))?;
        fs::rename(&self.staging, &self.dir).map_err(io_error(&self.dir))?;
        sync_dir(&self.data_dir).map_err(io_error(&self.data_dir))
    }

    /// Removes a stale renewal file and narrows modes. Never widens them.
    pub fn repair(&self) -> Result<(), AuthorityError> {
        narrow(&self.dir, 0o700).map_err(io_error(&self.dir))?;
        let stale = self.path("server.pem.tmp");
        ignore_missing(fs::remove_file(&stale)).map_err(io_error(&stale))?;
        for name in [ROOT, INTERMEDIATE, SERVER] {
            let path = self.path(name);
            ignore_missing(narrow(&path, 0o600)).map_err(io_error(&path))?;
        }
        Ok(())
    }

    pub fn read(&self, name: &str) -> Result<Vec<u8>, AuthorityError> {
        let path = self.path(name);
        fs::read(&path).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => AuthorityError::Missing(path),
            _ => AuthorityError::Io { path, source: e },
        })
    }

    pub fn replace(&self, name: &str, content: &str) -> Result<(), AuthorityError> {
        let path = self.path(name);
        write_private_file(&path, content.as_bytes()).map_err(io_error(&path))?;
        sync_dir(&self.dir).map_err(io_error(&self.dir))
    }
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> AuthorityError {
    let path = path.to_path_buf();
    |source| AuthorityError::Io { path, source }
}

fn ignore_missing(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(unix)]
fn create_private_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn create_private_dir(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

#[cfg(unix)]
fn narrow(path: &Path, allowed: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)?.permissions().mode() & 0o7777;
    if mode & allowed != mode {
        fs::set_permissions(path, fs::Permissions::from_mode(mode & allowed))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn narrow(path: &Path, _allowed: u32) -> io::Result<()> {
    fs::metadata(path).map(drop)
}

#[cfg(unix)]
fn sync_dir(path: &Path) -> io::Result<()> {
    fs::File::open(path)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir(_path: &Path) -> io::Result<()> {
    Ok(())
}
