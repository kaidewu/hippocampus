use crate::domain::{Change, ChangeRecord, Hlc};
use crate::schemas::WireChange;
use crate::sync::ApplyError;

pub fn encode(rec: &ChangeRecord) -> serde_json::Result<WireChange> {
    Ok(WireChange {
        change_id: rec.change_id,
        device_id: rec.device_id.clone(),
        hlc: rec.hlc.encode(),
        entity: rec.change.entity().to_owned(),
        entity_id: rec.change.entity_id(),
        op: rec.change.op().to_owned(),
        payload: rec.change.payload_json()?,
    })
}

pub fn decode(w: WireChange) -> Result<ChangeRecord, ApplyError> {
    let hlc = Hlc::parse(&w.hlc).map_err(|_| ApplyError::Invalid {
        change_id: w.change_id,
        reason: "bad hlc",
    })?;
    let change = Change::from_parts(&w.entity, &w.op, w.entity_id, &w.payload)
        .map_err(|e| ApplyError::from_change(w.change_id, e))?;
    Ok(ChangeRecord {
        change_id: w.change_id,
        device_id: w.device_id,
        hlc,
        change,
    })
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;
    use crate::domain::NodeType;
    use crate::domain::change::{NodeAddAlias, NodeCreate, PAYLOAD_V, Scrubbed};

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn rec(n: u128, change: Change) -> ChangeRecord {
        ChangeRecord {
            change_id: id(n),
            device_id: "dev-a".to_owned(),
            hlc: Hlc {
                ms: 1_000,
                counter: 2,
            },
            change,
        }
    }

    fn create() -> Change {
        Change::NodeCreate(
            id(9),
            NodeCreate {
                v: PAYLOAD_V,
                node_type: NodeType::Person,
                name: "Ona Reed".to_owned(),
                summary: None,
                created_at: 5,
            },
        )
    }

    #[test]
    fn round_trip_every_variant() {
        let alias = Change::NodeAddAlias(
            id(9),
            NodeAddAlias {
                v: PAYLOAD_V,
                alias: "Teo Brandt".to_owned(),
            },
        );
        for (n, change) in [create(), alias].into_iter().enumerate() {
            let r = rec(n as u128 + 1, change);
            assert_eq!(decode(encode(&r).unwrap()).unwrap(), r);
        }
    }

    #[test]
    fn scrubbed_travels_as_null() {
        let r = rec(
            1,
            Change::Scrubbed(
                id(9),
                Scrubbed {
                    entity: "node",
                    op: "create",
                },
            ),
        );
        let w = encode(&r).unwrap();
        assert_eq!(w.payload, "null");
        assert_eq!(decode(w).unwrap(), r);
    }

    #[test]
    fn bad_hlc_is_invalid() {
        let mut w = encode(&rec(1, create())).unwrap();
        w.hlc = "nope".to_owned();
        assert!(matches!(
            decode(w),
            Err(ApplyError::Invalid {
                reason: "bad hlc",
                ..
            })
        ));
    }

    #[test]
    fn unknown_kind_is_unsupported() {
        let mut w = encode(&rec(1, create())).unwrap();
        w.op = "rename".to_owned();
        assert!(matches!(decode(w), Err(ApplyError::Unsupported { .. })));
    }
}
