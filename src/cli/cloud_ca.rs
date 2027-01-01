use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use crate::domain::{AuthorityCert, AuthorityCertError};
use crate::schemas::config::Config;

#[derive(Debug, thiserror::Error)]
pub enum CaError {
    #[error("this device is not linked to a cloud")]
    NotLinked,
    #[error(
        "this device stores no authority: its cloud is linked over http:// or uses a certificate from a public authority"
    )]
    NoAuthority,
    #[error("{} already exists; it is not overwritten", .0.display())]
    Exists(PathBuf),
    #[error("cannot export the stored authority")]
    Authority(#[from] AuthorityCertError),
    #[error("cannot write {}", path.display())]
    Io { path: PathBuf, source: io::Error },
}

pub fn export(config: &Config, file: &Path, out: &mut impl Write) -> Result<(), CaError> {
    let link = config.cloud.as_ref().ok_or(CaError::NotLinked)?;
    let pem = link
        .authority
        .as_ref()
        .ok_or(CaError::NoAuthority)?
        .to_pem();
    let fingerprint = AuthorityCert::from_pem(pem.as_bytes())?.fingerprint();
    let failed = |source| CaError::Io {
        path: file.to_owned(),
        source,
    };
    // `create_new` also refuses a symlink, dangling or not.
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(file)
        .map_err(|source| match source.kind() {
            io::ErrorKind::AlreadyExists => CaError::Exists(file.to_owned()),
            _ => failed(source),
        })?;
    if let Err(source) = target
        .write_all(pem.as_bytes())
        .and_then(|()| target.sync_all())
    {
        drop(target);
        let _ = fs::remove_file(file);
        return Err(failed(source));
    }
    writeln!(
        out,
        "authority written to {}\nfingerprint: {fingerprint}",
        file.display()
    )
    .map_err(failed)
}
