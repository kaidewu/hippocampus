pub mod instructions;
pub mod render;
pub mod render_brief;
pub mod render_recall;

use std::sync::Arc;

use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ContentBlock, ErrorData, Implementation, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{RoleServer, ServerHandler, tool, tool_handler, tool_router};

use crate::domain::types::MAX_CLIENT;
use crate::schemas::{PersonaOutcome, ReadInput, RecallInput, RememberInput, UpdatePersonaInput};

use self::instructions::INSTRUCTIONS;
use crate::services::{MemoryService, RecallService, ServiceError};

const REMEMBER_DESC: &str = "Save what the user shared. Pass their words verbatim in `text`, and \
list the people, places, themes and other entities it mentions with Spanish names and summaries. \
Link entities with lowercase slug types such as friend_of. Returns the document and node handles \
(d:..., n:...). Re-sending the same text is safe; entities are matched by name, alias or handle. `possible duplicates` lists similar existing \
nodes; they are never merged, reuse the existing handle via `ref` if it is the same thing. \
`status` works only on an existing OpenThread, with `text` and `author: \"user\"`: `closed` when \
the user says it is resolved, `open` when they reopen it or say it is still open. Only the user's \
own statement closes a thread, never your own judgment.";

const READ_DESC: &str = "Read a node card (n:...) with its aliases, summary, links and documents, \
a document (d:...) with its full text, or a persona section (p:identity, ...) with its text and rev. \
Long node cards (over 10,000 chars) and \
documents come in pages: call again with the `offset` the page gives to get the rest. Handles come from `remember`, `recall` and `brief` results.";

const BRIEF_DESC: &str = "Call once at the start of a session. Returns the user's profile, the Self \
node, the persona sections with their `rev`, the open threads (handle, name, date of last news, \
summary; newest news first) and the full lexicon of the user's own expressions (\"expression\" → \
meaning: summary). At most 20,000 chars: when it is over, open threads are dropped first, oldest \
first, and counted; then persona sections are cut and listed as omitted; open one with \
`read(\"p:<section>\")`. Open threads are context: mention one only when it relates to the \
conversation, and ask at most one follow-up question per session; if that thread has had no news for \
over 60 days, ask whether it is still open. The user can ask to review them all. Save the answer with \
`remember` on that thread with its `status`, also when it is still open. No arguments.";

const UPDATE_PERSONA_DESC: &str = "Replace one persona section with a merged, condensed Spanish text \
(max 1,500 chars; never append). `section`: identity, ideology_values, tastes_likes, \
dislikes_boundaries or communication_patterns; `profile` is user-only. `base_rev`: the section's \
`rev` from `brief` or `read`. If the section changed since that rev, nothing is written and the \
result is a conflict with the current text and rev: merge your change into it and call again with \
the new rev. Only durable things the user stated.";

const RECALL_DESC: &str = "Search the user's memory before answering about their life, people, \
tastes or history. `query` in the user's words, any language. Optional `focus`: node handles to \
center on. Returns the best matches in detail (nodes, links, document excerpts) and further ones \
as one line each under `## more`, within `max_chars` (default 20000, 2000-48000; raise it for a broad \
question). A `## more` line is partial: call `read` with its handle before relying on it. `## omitted` \
lists relevant handles that did not fit. `closed <date>` marks a thread the user has resolved: speak \
of it as past.";

#[derive(Clone)]
pub struct HippocampusMcp {
    memory: Arc<MemoryService>,
    recall: Arc<RecallService>,
    tool_router: ToolRouter<Self>,
}

fn tool_text(text: String, is_error: bool) -> CallToolResult {
    let content = vec![ContentBlock::text(text)];
    if is_error {
        CallToolResult::error(content)
    } else {
        CallToolResult::success(content)
    }
}

fn failure(e: &ServiceError) -> CallToolResult {
    tool_text(render::error_block(&e.to_tool_error()), true)
}

pub fn client_stamp(ctx: &RequestContext<RoleServer>) -> String {
    let name = ctx.client_info().map(|i| i.name).unwrap_or_default();
    let clean: String = name
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .collect();
    let stamp: String = clean.trim().chars().take(MAX_CLIENT).collect();
    if stamp.is_empty() {
        "unknown".to_owned()
    } else {
        stamp
    }
}

#[tool_router]
impl HippocampusMcp {
    pub fn new(memory: Arc<MemoryService>, recall: Arc<RecallService>) -> Self {
        Self {
            memory,
            recall,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(description = REMEMBER_DESC)]
    async fn remember(
        &self,
        Parameters(input): Parameters<RememberInput>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let client = client_stamp(&ctx);
        Ok(match self.memory.remember(input, &client).await {
            Ok(outcome) => tool_text(render::remember_line(&outcome), false),
            Err(e) => failure(&e),
        })
    }

    #[tool(description = READ_DESC)]
    async fn read(
        &self,
        Parameters(input): Parameters<ReadInput>,
    ) -> Result<CallToolResult, ErrorData> {
        let offset = input.offset.unwrap_or(0);
        Ok(match self.memory.read(input).await {
            Ok(out) => match render::read_output(&out, offset) {
                Ok(text) => tool_text(text, false),
                Err(e) => failure(&ServiceError::Invalid(vec![e])),
            },
            Err(e) => failure(&e),
        })
    }

    #[tool(description = BRIEF_DESC)]
    async fn brief(&self) -> Result<CallToolResult, ErrorData> {
        Ok(match self.memory.brief().await {
            Ok(out) => tool_text(render_brief::brief_text(&out), false),
            Err(e) => failure(&e),
        })
    }

    #[tool(description = UPDATE_PERSONA_DESC)]
    async fn update_persona(
        &self,
        Parameters(input): Parameters<UpdatePersonaInput>,
        ctx: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        let client = client_stamp(&ctx);
        Ok(match self.memory.update_persona(input, &client).await {
            Ok(o) => tool_text(
                render::persona_line(&o),
                matches!(o, PersonaOutcome::Conflict { .. }),
            ),
            Err(e) => failure(&e),
        })
    }

    #[tool(description = RECALL_DESC)]
    async fn recall(
        &self,
        Parameters(input): Parameters<RecallInput>,
    ) -> Result<CallToolResult, ErrorData> {
        Ok(match self.recall.recall(input).await {
            Ok(out) => tool_text(render_recall::recall_text(&out), false),
            Err(e) => failure(&e),
        })
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for HippocampusMcp {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "hippocampus",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::types::RECALL_DEFAULT_CHARS;

    #[test]
    fn descriptions_fit_claude_code() {
        for d in [
            REMEMBER_DESC,
            READ_DESC,
            RECALL_DESC,
            BRIEF_DESC,
            UPDATE_PERSONA_DESC,
        ] {
            assert!(d.chars().count() < 4_096);
        }
    }

    #[test]
    fn recall_texts_state_the_default_budget() {
        let default = format!("default {RECALL_DEFAULT_CHARS}");
        assert!(RECALL_DESC.contains(&default));
        let schema = serde_json::to_string(&rmcp::schemars::schema_for!(RecallInput)).unwrap();
        assert!(schema.contains(&default), "{schema}");
    }
}
