use std::fs::OpenOptions;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Subcommand;

use super::CliError;
use super::config::ConfigFile;
use super::eval::private_tempdir_with;
use super::sync::{Verb, local_request, service_addr};
use crate::domain::normalize_text;
use crate::schemas::config::Config;
use crate::schemas::{ErrorBody, PROFILE_V, ProfileResponse, ProfileView, ProfileWrite};
use crate::storage::sqlite::private_open;

const READ_TIMEOUT: Duration = Duration::from_secs(10);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const PROFILE_CAP: usize = 1500;
pub const MARKER_DRAFT: &str = "===== your draft is below; this line is removed on save =====";

#[derive(Debug, Subcommand)]
pub enum ProfileCmd {
    /// Edit your profile section in $VISUAL or $EDITOR (service must be running).
    Edit,
}

pub type Editor<'a> = &'a dyn Fn(&Path) -> std::io::Result<bool>;

pub fn run(cmd: ProfileCmd) -> Result<(), CliError> {
    let ProfileCmd::Edit = cmd;
    run_for(&ConfigFile::default_location()?.load_or_default()?)
}

pub(super) fn run_for(config: &Config) -> Result<(), CliError> {
    let data_dir = config.db_path()?.parent().map(Path::to_path_buf);
    let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    run_with(
        config,
        &data_dir.unwrap_or_default(),
        tty,
        &system_editor,
        std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
    )
}

pub fn run_with(
    config: &Config,
    data_dir: &Path,
    tty: bool,
    editor: Editor<'_>,
    mut input: impl BufRead,
    out: &mut impl Write,
) -> Result<(), CliError> {
    if !tty {
        return Err(CliError::NoEditorTerminal);
    }
    let view = call::<_, ProfileView>(config, Verb::<()>::Get, READ_TIMEOUT)?;
    let mut current = view.content.unwrap_or_default();
    let mut base_rev = view.rev;
    if current.chars().count() > PROFILE_CAP {
        writeln!(
            out,
            "current profile is {} chars, over {PROFILE_CAP}; condense it before saving",
            current.chars().count()
        )?;
    }
    let dir = private_tempdir_with("hippocampus-profile-")?;
    let file = dir.path().join("profile.md");
    let mut text = current.clone();
    loop {
        write_private(&file, &text)?;
        if !editor(&file)? {
            return Err(CliError::Profile(
                "the editor exited with an error; nothing was saved".into(),
            ));
        }
        let edited = std::fs::read_to_string(&file)?;
        let draft = strip_marker(&edited);
        if draft.is_empty() {
            writeln!(out, "profile is empty; nothing saved")?;
            return Ok(());
        }
        if draft == normalize_text(&current) {
            writeln!(out, "profile unchanged")?;
            return Ok(());
        }
        let body = ProfileWrite {
            v: PROFILE_V,
            content: draft.clone(),
            base_rev: base_rev.clone(),
        };
        match call::<_, ProfileResponse>(config, Verb::Put(&body), WRITE_TIMEOUT) {
            Ok(ProfileResponse::Written { .. }) => {
                writeln!(out, "profile saved")?;
                return Ok(());
            }
            Ok(ProfileResponse::Unchanged { .. }) => {
                writeln!(out, "profile unchanged")?;
                return Ok(());
            }
            Ok(ProfileResponse::Conflict { rev, content }) => {
                writeln!(
                    out,
                    "the profile changed on another device; showing both versions"
                )?;
                current = content.unwrap_or_default();
                base_rev = rev;
                text = format!("{current}\n\n{MARKER_DRAFT}\n{draft}\n");
            }
            Err(CliError::ProfileRejected(message)) => {
                writeln!(out, "{message}")?;
                write!(out, "Edit again? [Y/n] ")?;
                out.flush()?;
                let mut line = String::new();
                input.read_line(&mut line)?;
                if line.trim().eq_ignore_ascii_case("n") {
                    return Err(keep_draft(data_dir, &edited, out, "aborted"));
                }
                text = draft;
            }
            Err(e) => {
                let kept = keep_draft(data_dir, &edited, out, "not saved");
                return Err(match kept {
                    CliError::Profile(_) => e,
                    io => io,
                });
            }
        }
    }
}

fn call<B: serde::Serialize, T: serde::de::DeserializeOwned>(
    config: &Config,
    verb: Verb<'_, B>,
    timeout: Duration,
) -> Result<T, CliError> {
    local_request(
        service_addr(config),
        config.local.token.as_deref(),
        "/v1/profile",
        verb,
        timeout,
        profile_error,
    )
}

fn profile_error(status: u16, text: &str) -> CliError {
    let code = serde_json::from_str::<ErrorBody>(text)
        .map(|b| b.error)
        .unwrap_or_default();
    match (status, code.as_str()) {
        (422, "too_long") => CliError::ProfileRejected(format!(
            "the profile is over {PROFILE_CAP} characters; shorten it"
        )),
        (422, "not_english") => {
            CliError::ProfileRejected("the profile must be written in English".into())
        }
        (422, "unsupported") => CliError::Profile(
            "the service does not support this request; update hippocampus".into(),
        ),
        (422, other) => CliError::ProfileRejected(format!("the profile was rejected ({other})")),
        (503, _) => {
            CliError::Profile("the service storage is unavailable; see the service log".into())
        }
        (other, _) => CliError::Profile(format!("the service answered {other}")),
    }
}

fn strip_marker(text: &str) -> String {
    let kept: Vec<&str> = text.lines().filter(|l| l.trim() != MARKER_DRAFT).collect();
    normalize_text(&kept.join("\n"))
}

fn write_private(path: &Path, text: &str) -> std::io::Result<()> {
    private_open(OpenOptions::new().write(true).create(true).truncate(true))
        .open(path)?
        .write_all(text.as_bytes())
}

fn keep_draft(data_dir: &Path, text: &str, out: &mut impl Write, verb: &str) -> CliError {
    let stamp = super::backup::utc_stamp();
    let path: PathBuf = data_dir.join(format!("profile-draft-{stamp}.md"));
    let saved = private_open(OpenOptions::new().write(true).create_new(true))
        .open(&path)
        .and_then(|mut f| f.write_all(text.as_bytes()));
    match saved {
        Ok(()) => {
            let _ = writeln!(out, "draft kept at {}", path.display());
            CliError::Profile(format!("{verb}; your draft is in {}", path.display()))
        }
        Err(e) => CliError::Io(e),
    }
}

fn system_editor(file: &Path) -> std::io::Result<bool> {
    let editor = pick_editor(std::env::var("VISUAL").ok(), std::env::var("EDITOR").ok());
    #[cfg(unix)]
    let mut command = {
        let mut c = std::process::Command::new("sh");
        c.arg("-c").arg(format!("{editor} \"$1\"")).arg("sh");
        c
    };
    #[cfg(not(unix))]
    let mut command = {
        let mut parts = editor.split_whitespace();
        let mut c = std::process::Command::new(parts.next().unwrap_or("notepad"));
        c.args(parts);
        c
    };
    Ok(command.arg(file).status()?.success())
}

fn pick_editor(visual: Option<String>, editor: Option<String>) -> String {
    [visual, editor]
        .into_iter()
        .flatten()
        .find(|v| !v.trim().is_empty())
        .unwrap_or_else(|| if cfg!(windows) { "notepad" } else { "vi" }.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_prefers_visual_then_editor_then_default() {
        let s = |v: &str| Some(v.to_owned());
        assert_eq!(pick_editor(s("a"), s("b")), "a");
        assert_eq!(pick_editor(s(" "), s("b")), "b");
        assert_eq!(
            pick_editor(None, None),
            if cfg!(windows) { "notepad" } else { "vi" }
        );
    }

    #[test]
    fn strip_marker_removes_only_marker_lines() {
        let text = format!("one\n{MARKER_DRAFT}\ntwo\n");
        assert_eq!(strip_marker(&text), "one\ntwo");
    }
}
