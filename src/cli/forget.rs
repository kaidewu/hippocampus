use std::io::{BufRead, IsTerminal, Write};
use std::time::Duration;

use clap::Args;
use uuid::Uuid;

use super::CliError;
use super::config::ConfigFile;
use super::sync::{Verb, local_request, service_addr};
use crate::schemas::config::Config;
use crate::schemas::{
    ConversationPreview, ErrorBody, FORGET_V, ForgetConversationResponse, ForgetDone,
    ForgetPreview, ForgetResponse, HandleKindName, PurgeName,
};

const PREVIEW_TIMEOUT: Duration = Duration::from_secs(30);
const CONFIRM_TIMEOUT: Duration = Duration::from_secs(300);
const CONFIRM_WORD: &str = "forget";

#[derive(Debug, Args)]
pub struct ForgetArgs {
    /// Handle of the node (n:...) or document (d:...) to erase.
    pub handle: String,
    /// Skip the confirmation prompt (required without a terminal).
    #[arg(long)]
    pub yes: bool,
    /// Also erase the documents linked to the node.
    #[arg(long, conflicts_with = "conversation")]
    pub with_documents: bool,
    /// Treat the argument as a Claude Code session id (or a prefix of 8 or more characters).
    #[arg(long)]
    pub conversation: bool,
}

pub fn run(args: ForgetArgs) -> Result<(), CliError> {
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
    args: &ForgetArgs,
    mut input: impl BufRead,
    out: &mut impl Write,
    tty: bool,
) -> Result<(), CliError> {
    if !args.yes && !tty {
        return Err(CliError::NoTerminal);
    }
    if args.conversation {
        return run_conversation(config, args, &mut input, out);
    }
    let call = |confirm: Option<Uuid>, timeout| {
        let request = ForgetRequestBody {
            v: FORGET_V,
            handle: &args.handle,
            with_documents: args.with_documents,
            confirm,
        };
        local_request::<_, ForgetResponse>(
            service_addr(config),
            config.local.token.as_deref(),
            "/v1/forget",
            Verb::Post(Some(&request)),
            timeout,
            forget_error,
        )
    };
    let ForgetResponse::Preview(preview) = call(None, PREVIEW_TIMEOUT)? else {
        return Err(unexpected());
    };
    write!(out, "{}", render_preview(&preview, args.with_documents))?;
    if !args.yes {
        write!(out, "Type \"{CONFIRM_WORD}\" to confirm: ")?;
        out.flush()?;
        let mut line = String::new();
        input.read_line(&mut line)?;
        if line.trim() != CONFIRM_WORD {
            return Err(CliError::Forget("aborted; nothing was forgotten".into()));
        }
    }
    let ForgetResponse::Done(done) = call(Some(preview.target_id), CONFIRM_TIMEOUT)? else {
        return Err(unexpected());
    };
    writeln!(out, "{}", render_done(&done))?;
    Ok(())
}

#[derive(serde::Serialize)]
struct ForgetRequestBody<'a> {
    v: u8,
    handle: &'a str,
    with_documents: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirm: Option<Uuid>,
}

fn unexpected() -> CliError {
    CliError::Forget("the service answer is unexpected".into())
}

fn forget_error(status: u16, text: &str) -> CliError {
    let code = serde_json::from_str::<ErrorBody>(text)
        .map(|b| b.error)
        .unwrap_or_default();
    let message = match (status, code.as_str()) {
        (400, "not_forgettable") => "the Self node cannot be forgotten".to_owned(),
        (400, "ambiguous_handle") => "the handle is ambiguous; use a longer handle".to_owned(),
        (400, _) => "the handle is not valid".to_owned(),
        (404, _) => "no node or document has this handle".to_owned(),
        (409, _) => "changed since the preview; run forget again".to_owned(),
        (410, _) => "already forgotten".to_owned(),
        (422, _) => "the service does not support this request; update hippocampus".to_owned(),
        (503, _) => "the service storage is unavailable; see the service log".to_owned(),
        (other, _) => format!("the service answered {other}"),
    };
    CliError::Forget(message)
}

fn render_preview(p: &ForgetPreview, with_documents: bool) -> String {
    let kind = match p.kind {
        HandleKindName::Node => "node",
        HandleKindName::Document => "document",
    };
    let mut text = format!(
        "Forget {kind} \"{}\" ({}) on every device and the cloud.\n",
        p.label, p.handle
    );
    if p.kind == HandleKindName::Node {
        text.push_str(&format!(
            "  merged duplicates: {}   aliases: {}   links: {}   attachments: {} (file deleted everywhere)\n",
            p.merged, p.aliases, p.links, p.attachments
        ));
    }
    if !p.documents.is_empty() {
        let note = if with_documents {
            "will be erased"
        } else {
            "kept unless --with-documents"
        };
        text.push_str(&format!("  linked documents ({note}):\n"));
        for d in &p.documents {
            text.push_str(&format!(
                "    {} {} {}  \"{}\"\n",
                d.handle, d.date, d.kind, d.first_line
            ));
        }
    }
    text.push_str("  Not erased: other documents or summaries that mention this name");
    if p.backups > 0 {
        text.push_str(&format!(
            "; backups in <data dir>/backups ({} file",
            p.backups
        ));
        text.push_str(if p.backups == 1 { ")" } else { "s)" });
    }
    text.push_str(". This cannot be undone.\n");
    text
}

fn render_done(done: &ForgetDone) -> String {
    let purge = match done.purge {
        PurgeName::Done => "disk purge done",
        PurgeName::Busy => "disk purge pending, retried automatically",
        PurgeName::Clean => "nothing to purge",
    };
    format!(
        "Forgotten: {} redacts queued for sync; {purge}.",
        done.redacted
    )
}

#[derive(serde::Serialize)]
struct ConversationBody<'a> {
    v: u8,
    session: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    confirm: Option<Uuid>,
}

fn run_conversation(
    config: &Config,
    args: &ForgetArgs,
    input: &mut impl BufRead,
    out: &mut impl Write,
) -> Result<(), CliError> {
    let call = |confirm: Option<Uuid>, timeout| {
        let request = ConversationBody {
            v: FORGET_V,
            session: &args.handle,
            confirm,
        };
        local_request::<_, ForgetConversationResponse>(
            service_addr(config),
            config.local.token.as_deref(),
            "/v1/forget/conversation",
            Verb::Post(Some(&request)),
            timeout,
            conversation_error,
        )
    };
    let ForgetConversationResponse::Preview(preview) = call(None, PREVIEW_TIMEOUT)? else {
        return Err(unexpected());
    };
    write!(out, "{}", render_conversation(&preview))?;
    if !args.yes {
        write!(out, "Type \"{CONFIRM_WORD}\" to confirm: ")?;
        out.flush()?;
        let mut line = String::new();
        input.read_line(&mut line)?;
        if line.trim() != CONFIRM_WORD {
            return Err(CliError::Forget("aborted; nothing was forgotten".into()));
        }
    }
    let ForgetConversationResponse::Done(done) = call(Some(preview.target_id), CONFIRM_TIMEOUT)?
    else {
        return Err(unexpected());
    };
    writeln!(out, "{}", render_done(&done))?;
    Ok(())
}

fn conversation_error(status: u16, text: &str) -> CliError {
    let code = serde_json::from_str::<ErrorBody>(text)
        .map(|b| b.error)
        .unwrap_or_default();
    let message = match (status, code.as_str()) {
        (400, "ambiguous_handle") => "the session id is ambiguous; use a longer prefix".to_owned(),
        (400, _) => {
            "the session id is not valid; use the full id or at least 8 characters".to_owned()
        }
        (404, _) => "no conversation has this session id".to_owned(),
        (409, _) => "changed since the preview; run forget again".to_owned(),
        (410, _) => "already forgotten".to_owned(),
        (422, _) => "the service does not support this request; update hippocampus".to_owned(),
        (503, _) => "the service storage is unavailable; see the service log".to_owned(),
        (other, _) => format!("the service answered {other}"),
    };
    CliError::Forget(message)
}

fn render_conversation(p: &ConversationPreview) -> String {
    let date = p
        .started_at
        .and_then(chrono::DateTime::from_timestamp_millis)
        .map_or_else(
            || "unknown date".to_owned(),
            |d| d.format("%Y-%m-%d").to_string(),
        );
    let turns = p
        .msg_count
        .map_or_else(|| "unknown".to_owned(), |n| n.to_string());
    let mut text = format!(
        "Forget conversation {} ({}) on every device and the cloud.\n  \"{}\"  {date}  turns: {turns}   raw transcripts: {} (files deleted everywhere)\n",
        p.external_id, p.client, p.title, p.raw_blobs
    );
    text.push_str("  Not erased: other documents or summaries that mention this conversation");
    if p.backups > 0 {
        text.push_str(&format!(
            "; backups in <data dir>/backups ({} file{})",
            p.backups,
            if p.backups == 1 { "" } else { "s" }
        ));
    }
    text.push_str(". This cannot be undone.\n");
    text
}
