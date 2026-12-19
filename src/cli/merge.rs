use std::io::{BufRead, IsTerminal, Write};
use std::time::Duration;

use clap::Args;

use super::CliError;
use super::config::ConfigFile;
use super::sync::{Verb, local_request, service_addr};
use crate::schemas::config::Config;
use crate::schemas::{ErrorBody, MERGE_V, MergePair, MergePreview, MergeRequest, MergeResponse};

const PREVIEW_TIMEOUT: Duration = Duration::from_secs(30);
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(300);
const CONFIRM_WORD: &str = "merge";

#[derive(Debug, Args)]
pub struct MergeArgs {
    /// Handle of the first node (n:...).
    pub a: String,
    /// Handle of the second node (n:...); the older node survives.
    pub b: String,
    /// Skip the confirmation prompt (required without a terminal).
    #[arg(long)]
    pub yes: bool,
}

pub fn run(args: MergeArgs) -> Result<(), CliError> {
    let config = ConfigFile::default_location()?.load_or_default()?;
    let tty = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    run_with(
        &config,
        &args,
        std::io::stdin().lock(),
        &mut std::io::stdout().lock(),
        tty,
    )
}

pub fn run_with(
    config: &Config,
    args: &MergeArgs,
    mut input: impl BufRead,
    out: &mut impl Write,
    tty: bool,
) -> Result<(), CliError> {
    if !args.yes && !tty {
        return Err(CliError::NoTerminalMerge);
    }
    let call = |confirm: Option<MergePair>, timeout| {
        let request = MergeRequest {
            v: MERGE_V,
            a: args.a.clone(),
            b: args.b.clone(),
            confirm,
        };
        local_request::<_, MergeResponse>(
            service_addr(config),
            config.local.token.as_deref(),
            "/v1/merge",
            Verb::Post(Some(&request)),
            timeout,
            merge_error,
        )
    };
    let preview = match call(None, PREVIEW_TIMEOUT)? {
        MergeResponse::Preview(preview) => preview,
        MergeResponse::Already(done) => {
            writeln!(out, "Already merged into {}.", done.survivor)?;
            return Ok(());
        }
        MergeResponse::Done(_) => return Err(unexpected()),
    };
    write!(out, "{}", render_preview(&preview))?;
    if !args.yes {
        write!(out, "Type \"{CONFIRM_WORD}\" to confirm: ")?;
        out.flush()?;
        let mut line = String::new();
        input.read_line(&mut line)?;
        if line.trim() != CONFIRM_WORD {
            return Err(CliError::Merge("aborted; nothing was merged".into()));
        }
    }
    match call(Some(preview.pair), CONFIRM_TIMEOUT)? {
        MergeResponse::Done(done) | MergeResponse::Already(done) => {
            writeln!(out, "Merged into {}; queued for sync.", done.survivor)?;
            Ok(())
        }
        MergeResponse::Preview(_) => Err(unexpected()),
    }
}

fn unexpected() -> CliError {
    CliError::Merge("the service answer is unexpected".into())
}

fn merge_error(status: u16, text: &str) -> CliError {
    let code = serde_json::from_str::<ErrorBody>(text)
        .map(|b| b.error)
        .unwrap_or_default();
    let message = match (status, code.as_str()) {
        (400, "invalid_handle") => "merge takes node handles (n:...)".to_owned(),
        (400, "ambiguous_handle") => "a handle is ambiguous; use a longer handle".to_owned(),
        (400, "same_node") => "both handles name the same node".to_owned(),
        (400, "not_mergeable") => "the Self node cannot be merged".to_owned(),
        (400, _) => "a handle is not valid".to_owned(),
        (404, _) => "no node has one of these handles".to_owned(),
        (409, _) => "changed since the preview; run merge again".to_owned(),
        (410, _) => "one of the nodes was forgotten".to_owned(),
        (422, _) => "the service does not support this request; update hippocampus".to_owned(),
        (503, _) => "the service storage is unavailable; see the service log".to_owned(),
        (other, _) => format!("the service answered {other}"),
    };
    CliError::Merge(message)
}

fn render_preview(p: &MergePreview) -> String {
    let mut text = format!(
        "Merge \"{}\" ({}, {}) into \"{}\" ({}, {}); the oldest node survives.\n",
        p.loser.name,
        p.loser.handle,
        p.loser.node_type.as_str(),
        p.survivor.name,
        p.survivor.handle,
        p.survivor.node_type.as_str(),
    );
    text.push_str(&format!(
        "  moves: aliases {}   links {}   documents {}   attachments {}\n",
        p.aliases, p.links, p.documents, p.attachments
    ));
    if p.self_links > 0 {
        text.push_str(&format!(
            "  links between the two nodes ({}) are dropped\n",
            p.self_links
        ));
    }
    text.push_str("  summary: newest of the two is kept; the loser's name becomes an alias\n");
    text
}
