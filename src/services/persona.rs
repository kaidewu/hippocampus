use std::time::Instant;

use super::library::LibraryService;
use super::memory::{MemoryService, ServiceError};
use super::read::invalid;
use super::remember::Issues;
use crate::domain::change::{PAYLOAD_V, PersonaSet};
use crate::domain::validate::check_persona;
use crate::domain::{
    Change, ErrorCode, HandleKind, Hlc, Issue, PersonaSection, normalize_text, persona_id,
};
use crate::schemas::{
    BriefOutput, BriefSection, BriefSelf, BriefTerm, LivingPersona, LivingSection, PROFILE_V,
    PersonaOutcome, ProfileResponse, ProfileView, ProfileWrite, UpdatePersonaInput,
};
use crate::storage::{PersonaRow, PersonaVersion, StorageError};

const SECTION_NAMES: &str =
    "identity, ideology_values, tastes_likes, dislikes_boundaries, communication_patterns";

fn parse_section(given: &str) -> Result<PersonaSection, Issue> {
    let section = given
        .trim()
        .to_lowercase()
        .parse::<PersonaSection>()
        .map_err(|_| {
            Issue::new(
                ErrorCode::UnknownSection,
                format!("{given:?} is not a persona section; use one of {SECTION_NAMES}"),
            )
        })?;
    if section.agent_writable() {
        Ok(section)
    } else {
        Err(Issue::new(
            ErrorCode::UserOnly,
            "profile is written by the user only; tell the user instead of editing it",
        ))
    }
}

fn parse_base(given: &str) -> Result<Hlc, Issue> {
    Hlc::parse(given.trim()).map_err(|_| {
        Issue::new(
            ErrorCode::InvalidValue,
            "base_rev must be the rev shown by brief or read, such as 1765123456789.00003 \
             (0000000000000.00000 for an empty section)",
        )
    })
}

pub(crate) fn lost(versions: Vec<PersonaVersion>, winner: Hlc) -> Vec<PersonaVersion> {
    let mut chain = vec![winner];
    let mut at = winner;
    while let Some(v) = versions.iter().find(|v| v.rev == at) {
        at = v.base_rev;
        if chain.contains(&at) {
            break;
        }
        chain.push(at);
    }
    versions
        .into_iter()
        .filter(|v| !chain.contains(&v.rev))
        .collect()
}

struct Validated {
    section: PersonaSection,
    content: String,
    base: Hlc,
}

fn outcome_label(o: &PersonaOutcome) -> &'static str {
    match o {
        PersonaOutcome::Written { .. } => "written",
        PersonaOutcome::Unchanged { .. } => "unchanged",
        PersonaOutcome::Conflict { .. } => "conflict",
    }
}

impl MemoryService {
    fn validate_persona(&self, input: &UpdatePersonaInput) -> Result<Validated, ServiceError> {
        let mut issues = Issues::default();
        let section = issues.take("section", parse_section(&input.section));
        let content = normalize_text(&input.content);
        let checked =
            check_persona(&content).and_then(|()| self.english.check("content", &content));
        issues.check("content", checked);
        let base = issues.take("base_rev", parse_base(&input.base_rev));
        match (section, base, issues.0.is_empty()) {
            (Some(section), Some(base), true) => Ok(Validated {
                section,
                content,
                base,
            }),
            _ => Err(ServiceError::Invalid(issues.0)),
        }
    }
}

impl MemoryService {
    pub async fn update_persona(
        &self,
        input: UpdatePersonaInput,
        client: &str,
    ) -> Result<PersonaOutcome, ServiceError> {
        let started = Instant::now();
        let valid = match self.validate_persona(&input) {
            Ok(v) => v,
            Err(ServiceError::Invalid(issues)) => {
                let codes: Vec<&str> = issues.iter().map(|i| i.code.as_str()).collect();
                tracing::info!(
                    issues = issues.len(),
                    codes = codes.join(","),
                    "update_persona rejected"
                );
                return Err(ServiceError::Invalid(issues));
            }
            Err(e) => return Err(e),
        };
        let (section, chars) = (valid.section, valid.content.chars().count());
        let outcome = self
            .write_section(section, valid.content, valid.base, client)
            .await?;
        tracing::info!(
            section = section.as_str(),
            result = outcome_label(&outcome),
            chars,
            client,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "update_persona"
        );
        Ok(outcome)
    }

    pub(super) async fn write_section(
        &self,
        section: PersonaSection,
        content: String,
        base: Hlc,
        client: &str,
    ) -> Result<PersonaOutcome, StorageError> {
        let mut tx = self.storage.begin_write().await?;
        let cur = tx.persona_row(section).await?;
        let cur_rev = cur.as_ref().map_or(Hlc::ZERO, |r| r.rev);
        if cur.as_ref().is_some_and(|r| r.content == content) {
            return Ok(PersonaOutcome::Unchanged {
                section,
                rev: cur_rev.encode(),
            });
        }
        if cur_rev != base {
            return Ok(PersonaOutcome::Conflict {
                section,
                base_rev: base.encode(),
                rev: cur_rev.encode(),
                content: cur.map(|r| r.content),
            });
        }
        let change = Change::PersonaSet(
            persona_id(section),
            PersonaSet {
                v: PAYLOAD_V,
                section,
                content: content.clone(),
                client: client.to_owned(),
                base_rev: base.encode(),
            },
        );
        let rev = self.record(&mut *tx, change).await?;
        tx.put_persona(&PersonaRow {
            section,
            content,
            updated_by: client.to_owned(),
            rev,
        })
        .await?;
        tx.commit().await?;
        Ok(PersonaOutcome::Written {
            section,
            rev: rev.encode(),
        })
    }

    pub async fn profile(&self) -> Result<ProfileView, ServiceError> {
        let row = self
            .storage
            .persona_section(PersonaSection::Profile)
            .await?;
        Ok(ProfileView {
            v: PROFILE_V,
            rev: row.as_ref().map_or(Hlc::ZERO, |r| r.rev).encode(),
            content: row.map(|r| r.content),
        })
    }

    pub async fn write_profile(
        &self,
        input: ProfileWrite,
    ) -> Result<ProfileResponse, ServiceError> {
        let started = Instant::now();
        if input.v != PROFILE_V {
            return Err(invalid(
                "v",
                Issue::new(ErrorCode::Unsupported, "unsupported profile version"),
            ));
        }
        let mut issues = Issues::default();
        let content = normalize_text(&input.content);
        let checked =
            check_persona(&content).and_then(|()| self.english.check("content", &content));
        issues.check("content", checked);
        let base = issues.take("base_rev", parse_base(&input.base_rev));
        let Some(base) = base.filter(|_| issues.0.is_empty()) else {
            return Err(ServiceError::Invalid(issues.0));
        };
        let chars = content.chars().count();
        let outcome = self
            .write_section(PersonaSection::Profile, content, base, "cli")
            .await?;
        tracing::info!(
            section = PersonaSection::Profile.as_str(),
            result = outcome_label(&outcome),
            chars,
            elapsed_ms = started.elapsed().as_millis() as u64,
            "write_profile"
        );
        Ok(match outcome {
            PersonaOutcome::Written { rev, .. } => ProfileResponse::Written { rev },
            PersonaOutcome::Unchanged { rev, .. } => ProfileResponse::Unchanged { rev },
            PersonaOutcome::Conflict { rev, content, .. } => {
                ProfileResponse::Conflict { rev, content }
            }
        })
    }

    pub async fn persona_losers(
        &self,
        section: PersonaSection,
    ) -> Result<Vec<PersonaVersion>, ServiceError> {
        let Some(winner) = self.storage.persona_section(section).await? else {
            return Ok(Vec::new());
        };
        let versions = self.storage.persona_versions(section).await?;
        let dismissed = self.storage.dismissed_losers(section).await?;
        Ok(lost(versions, winner.rev)
            .into_iter()
            .filter(|v| !dismissed.contains(&(v.rev, v.device_id.clone())))
            .collect())
    }

    pub async fn brief(&self) -> Result<BriefOutput, ServiceError> {
        let started = Instant::now();
        let rows = self.storage.brief_rows().await?;
        let self_node = match rows.self_node {
            Some(s) => {
                let handle = self
                    .storage
                    .shortest_handles(HandleKind::Node, std::slice::from_ref(&s.node.handle_key))
                    .await?
                    .pop()
                    .ok_or(StorageError::Corrupt("missing handle"))?;
                Some(BriefSelf {
                    handle,
                    name: s.node.name,
                    summary: s.summary,
                })
            }
            None => None,
        };
        let row = |s: PersonaSection| rows.persona.iter().find(|r| r.section == s);
        let sections: Vec<BriefSection> = PersonaSection::ALL
            .iter()
            .copied()
            .filter(|s| s.agent_writable())
            .map(|section| BriefSection {
                section,
                rev: row(section).map_or(Hlc::ZERO, |r| r.rev).encode(),
                content: row(section).map(|r| r.content.clone()),
            })
            .collect();
        let profile = row(PersonaSection::Profile).map(|r| r.content.clone());
        let terms: Vec<BriefTerm> = rows
            .terms
            .into_iter()
            .map(|t| BriefTerm {
                name: t.name,
                aliases: t.aliases,
                summary: t.summary,
            })
            .collect();
        tracing::info!(
            sections_set = sections.iter().filter(|s| s.content.is_some()).count(),
            terms = terms.len(),
            profile = profile.is_some(),
            elapsed_ms = started.elapsed().as_millis() as u64,
            "brief"
        );
        Ok(BriefOutput {
            profile,
            self_node,
            sections,
            terms,
            nodes: rows.nodes,
            docs: rows.docs,
        })
    }
}

impl LibraryService {
    pub async fn persona(&self) -> Result<LivingPersona, ServiceError> {
        let mut sections = Vec::with_capacity(PersonaSection::ALL.len());
        for section in PersonaSection::ALL.iter().copied() {
            let row = self.storage.persona_section(section).await?;
            sections.push(living(section, row));
        }
        Ok(LivingPersona { sections })
    }
}

fn living(section: PersonaSection, row: Option<PersonaRow>) -> LivingSection {
    let Some(row) = row else {
        return LivingSection {
            section,
            content: None,
            updated_by: None,
            updated_at: None,
        };
    };
    LivingSection {
        section,
        content: Some(row.content).filter(|c| !c.trim().is_empty()),
        updated_by: Some(row.updated_by).filter(|by| !by.trim().is_empty() && by != "unknown"),
        updated_at: i64::try_from(row.rev.ms).ok().filter(|ms| *ms != 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(ms: u64, base: u64) -> PersonaVersion {
        PersonaVersion {
            rev: Hlc { ms, counter: 0 },
            device_id: "d".to_owned(),
            client: "c".to_owned(),
            base_rev: Hlc {
                ms: base,
                counter: 0,
            },
            content: format!("v{ms}"),
        }
    }

    #[test]
    fn lost_excludes_winner_and_its_ancestors() {
        let versions = vec![v(40, 20), v(30, 0), v(20, 10), v(10, 0)];
        let out = lost(versions, Hlc { ms: 40, counter: 0 });
        let revs: Vec<u64> = out.iter().map(|x| x.rev.ms).collect();
        assert_eq!(revs, vec![30]);
    }

    #[test]
    fn lost_is_empty_for_a_linear_history() {
        let versions = vec![v(30, 20), v(20, 10), v(10, 0)];
        assert!(lost(versions, Hlc { ms: 30, counter: 0 }).is_empty());
    }
}
