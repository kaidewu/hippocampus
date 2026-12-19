use super::memory::{MemoryService, ServiceError};
use crate::domain::PersonaSection;
use crate::schemas::{DOCTOR_V, DoctorReport, LoserLine};

impl MemoryService {
    pub async fn doctor_report(&self) -> Result<DoctorReport, ServiceError> {
        let mut losers = Vec::new();
        for &section in PersonaSection::ALL {
            for v in self.persona_losers(section).await? {
                losers.push(LoserLine {
                    section,
                    rev: v.rev.encode(),
                    at_ms: v.rev.ms as i64,
                    device: v.device_id,
                    client: v.client,
                });
            }
        }
        Ok(DoctorReport {
            v: DOCTOR_V,
            version: env!("CARGO_PKG_VERSION").to_owned(),
            semantic: self.semantic.state(),
            quick_check: self.storage.quick_check().await?,
            purge_pending: self.storage.purge_pending().await?,
            losers,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::domain::change::{PAYLOAD_V, PersonaSet};
    use crate::domain::{Change, ChangeRecord, Hlc, persona_id};
    use crate::services::SemanticService;
    use crate::storage::sqlite::SqliteStorage;
    use uuid::Uuid;

    fn set(n: u128, device: &str, ms: u64, content: &str, client: &str) -> ChangeRecord {
        let p = PersonaSet {
            v: PAYLOAD_V,
            section: PersonaSection::Identity,
            content: content.into(),
            client: client.into(),
            base_rev: Hlc::ZERO.encode(),
        };
        ChangeRecord {
            change_id: Uuid::from_u128(n),
            device_id: device.into(),
            hlc: Hlc { ms, counter: 0 },
            change: Change::PersonaSet(persona_id(PersonaSection::Identity), p),
        }
    }

    #[tokio::test]
    async fn report_lists_losers_without_content() {
        let dir = tempfile::TempDir::new().unwrap();
        let storage = Arc::new(SqliteStorage::open(&dir.path().join("h.db")).await.unwrap());
        let svc = MemoryService::open(storage, Arc::new(SemanticService::off()))
            .await
            .unwrap();
        let older = set(
            1,
            "dev-a",
            1_000,
            "Invented identity zqloser.",
            "claude-code",
        );
        let newer = set(2, "dev-b", 2_000, "Invented identity zqwinner.", "cli");
        svc.apply(&[newer]).await.unwrap();
        svc.apply(&[older]).await.unwrap();
        let report = svc.doctor_report().await.unwrap();
        assert!(report.quick_check);
        assert_eq!(report.losers.len(), 1);
        let line = &report.losers[0];
        assert_eq!(line.section, PersonaSection::Identity);
        assert_eq!(
            (line.device.as_str(), line.client.as_str()),
            ("dev-a", "claude-code")
        );
        assert_eq!(line.at_ms, 1_000);
        let json = serde_json::to_string(&report).unwrap();
        assert!(
            !json.contains("zqloser") && !json.contains("zqwinner"),
            "{json}"
        );
    }
}
