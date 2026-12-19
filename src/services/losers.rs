use super::memory::{MemoryService, ServiceError};
use super::persona::lost;
use super::read::invalid;
use crate::domain::{ErrorCode, Hlc, Issue, PersonaSection};
use crate::schemas::{
    DismissRequest, DismissResponse, LOSERS_V, LoserVersion, LosersView, SectionLosers,
};

const DEVICE_MAX: usize = 64;

impl MemoryService {
    pub async fn losers_view(&self) -> Result<LosersView, ServiceError> {
        let mut sections = Vec::new();
        for &section in PersonaSection::ALL {
            let losers = self.persona_losers(section).await?;
            let Some(winner) = self.storage.persona_section(section).await? else {
                continue;
            };
            if losers.is_empty() {
                continue;
            }
            sections.push(SectionLosers {
                section,
                rev: winner.rev.encode(),
                current: Some(winner.content),
                losers: losers
                    .into_iter()
                    .map(|v| LoserVersion {
                        rev: v.rev.encode(),
                        at_ms: v.rev.ms as i64,
                        device: v.device_id,
                        client: v.client,
                        content: v.content,
                    })
                    .collect(),
            });
        }
        tracing::info!(sections = sections.len(), "losers_view");
        Ok(LosersView {
            v: LOSERS_V,
            sections,
        })
    }

    pub async fn dismiss_loser(
        &self,
        request: DismissRequest,
    ) -> Result<DismissResponse, ServiceError> {
        if request.v != LOSERS_V {
            return Err(invalid(
                "v",
                Issue::new(ErrorCode::Unsupported, "unsupported dismiss version"),
            ));
        }
        let rev = Hlc::parse(&request.rev).map_err(|_| {
            invalid(
                "rev",
                Issue::new(ErrorCode::InvalidValue, "rev is not a valid revision"),
            )
        })?;
        let device = request.device;
        if device.is_empty()
            || device.len() > DEVICE_MAX
            || !device.chars().all(|c| c.is_ascii_graphic())
        {
            return Err(invalid(
                "device",
                Issue::new(ErrorCode::InvalidValue, "device is not a valid device id"),
            ));
        }
        let section = request.section;
        let winner = self.storage.persona_section(section).await?;
        let versions = self.storage.persona_versions(section).await?;
        let known = winner.is_some_and(|w| {
            lost(versions, w.rev)
                .iter()
                .any(|v| v.rev == rev && v.device_id == device)
        });
        if !known {
            tracing::info!(
                section = section.as_str(),
                result = "unknown",
                "dismiss_loser"
            );
            return Err(invalid(
                "rev",
                Issue::new(ErrorCode::UnknownHandle, "no such losing version"),
            ));
        }
        self.storage.dismiss_loser(section, rev, &device).await?;
        let remaining = self.persona_losers(section).await?.len() as u32;
        tracing::info!(
            section = section.as_str(),
            result = "dismissed",
            remaining,
            "dismiss_loser"
        );
        Ok(DismissResponse {
            v: LOSERS_V,
            remaining,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::domain::change::{PAYLOAD_V, PersonaSet};
    use crate::domain::{Change, ChangeRecord, persona_id};
    use crate::services::SemanticService;
    use crate::storage::sqlite::SqliteStorage;
    use uuid::Uuid;

    const S: PersonaSection = PersonaSection::Identity;

    fn set(n: u128, device: &str, ms: u64, content: &str) -> ChangeRecord {
        let p = PersonaSet {
            v: PAYLOAD_V,
            section: S,
            content: content.into(),
            client: "claude-code".into(),
            base_rev: Hlc::ZERO.encode(),
        };
        ChangeRecord {
            change_id: Uuid::from_u128(n),
            device_id: device.into(),
            hlc: Hlc { ms, counter: 0 },
            change: Change::PersonaSet(persona_id(S), p),
        }
    }

    async fn svc() -> (tempfile::TempDir, MemoryService) {
        let dir = tempfile::TempDir::new().unwrap();
        let storage = Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
        let svc = MemoryService::open(storage, Arc::new(SemanticService::off()))
            .await
            .unwrap();
        svc.apply(&[set(2, "dev-b", 2_000, "Invented identity zqwinner.")])
            .await
            .unwrap();
        svc.apply(&[set(1, "dev-a", 1_000, "Invented identity zqloser.")])
            .await
            .unwrap();
        (dir, svc)
    }

    fn req(rev: u64, device: &str) -> DismissRequest {
        DismissRequest {
            v: LOSERS_V,
            section: S,
            rev: Hlc {
                ms: rev,
                counter: 0,
            }
            .encode(),
            device: device.into(),
        }
    }

    fn code(e: ServiceError) -> ErrorCode {
        match e {
            ServiceError::Invalid(issues) => issues[0].code,
            other => panic!("{other:?}"),
        }
    }

    #[tokio::test]
    async fn view_lists_loser_with_content_and_current() {
        let (_dir, svc) = svc().await;
        let view = svc.losers_view().await.unwrap();
        assert_eq!(view.sections.len(), 1);
        let s = &view.sections[0];
        assert_eq!(s.current.as_deref(), Some("Invented identity zqwinner."));
        assert_eq!(
            s.rev,
            Hlc {
                ms: 2_000,
                counter: 0
            }
            .encode()
        );
        assert_eq!(s.losers.len(), 1);
        assert_eq!(s.losers[0].content, "Invented identity zqloser.");
        assert_eq!(s.losers[0].device, "dev-a");
    }

    #[tokio::test]
    async fn dismiss_hides_from_view_and_doctor() {
        let (_dir, svc) = svc().await;
        assert_eq!(svc.doctor_report().await.unwrap().losers.len(), 1);
        let done = svc.dismiss_loser(req(1_000, "dev-a")).await.unwrap();
        assert_eq!(done.remaining, 0);
        assert!(svc.losers_view().await.unwrap().sections.is_empty());
        assert!(svc.doctor_report().await.unwrap().losers.is_empty());
    }

    #[tokio::test]
    async fn dismiss_unknown_is_404_code() {
        let (_dir, svc) = svc().await;
        for r in [
            req(2_000, "dev-b"),
            req(5_000, "dev-a"),
            req(1_000, "dev-z"),
        ] {
            assert_eq!(
                code(svc.dismiss_loser(r).await.unwrap_err()),
                ErrorCode::UnknownHandle
            );
        }
        assert_eq!(svc.losers_view().await.unwrap().sections.len(), 1);
    }

    #[tokio::test]
    async fn dismiss_twice_ok() {
        let (_dir, svc) = svc().await;
        svc.dismiss_loser(req(1_000, "dev-a")).await.unwrap();
        let again = svc.dismiss_loser(req(1_000, "dev-a")).await.unwrap();
        assert_eq!(again.remaining, 0);
    }

    #[tokio::test]
    async fn new_loser_after_dismiss_reappears() {
        let (_dir, svc) = svc().await;
        svc.dismiss_loser(req(1_000, "dev-a")).await.unwrap();
        svc.apply(&[set(3, "dev-c", 1_500, "Invented identity zqlater.")])
            .await
            .unwrap();
        let view = svc.losers_view().await.unwrap();
        assert_eq!(view.sections[0].losers.len(), 1);
        assert_eq!(view.sections[0].losers[0].device, "dev-c");
    }

    #[tokio::test]
    async fn bad_v_unsupported() {
        let (_dir, svc) = svc().await;
        let mut r = req(1_000, "dev-a");
        r.v = 9;
        assert_eq!(
            code(svc.dismiss_loser(r).await.unwrap_err()),
            ErrorCode::Unsupported
        );
        let mut r = req(1_000, "");
        r.device = String::new();
        assert_eq!(
            code(svc.dismiss_loser(r).await.unwrap_err()),
            ErrorCode::InvalidValue
        );
    }
}
