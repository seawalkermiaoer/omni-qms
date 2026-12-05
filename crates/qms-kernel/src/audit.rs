//! The per-tenant SM3 audit chain.
//!
//! Final plan section 5: each tenant has an independent continuous chain where
//! every normalized record is linked to the previous digest with SM3. SM3
//! detects unsynchronized changes. It does **not** prove source truth and it
//! does **not** resist a privileged whole-chain rewrite without external
//! anchoring.

use crate::canonical::{canonicalize, sm3_hex, CanonicalError};
use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};
use uuid::Uuid;

/// What the SM3 chain does and does not establish.
pub const AUDIT_LIMITATION_NOTE: &str = "The SM3 chain detects unsynchronized changes to already \
recorded audit entries. It does not prove source truth: an audit record only states that the \
platform recorded a source fact or an action, not that the source fact was correct. It also does \
not resist a privileged attacker who rewrites or recomputes the whole chain, unless the chain is \
additionally anchored outside this database.";

/// The genesis digest for a tenant chain.
pub fn genesis_hash(tenant_id: Uuid) -> String {
    sm3_hex(format!("OMNI-QMS-AUDIT-GENESIS-V1{tenant_id}").as_bytes())
}

/// One normalized audit record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditRecord {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub seq: i64,
    pub occurred_at: DateTime<Utc>,
    pub actor_kind: String,
    pub actor_id: Uuid,
    pub action: String,
    pub category: String,
    pub object_type: Option<String>,
    pub object_id: Option<Uuid>,
    pub request_id: Option<Uuid>,
    pub correlation_id: Option<Uuid>,
    pub payload: Value,
    pub prev_hash: String,
    pub record_hash: String,
}

/// Truncates a timestamp to microseconds so it survives a `timestamptz`
/// round-trip without changing its digest.
pub fn truncate_to_micros(value: DateTime<Utc>) -> DateTime<Utc> {
    DateTime::from_timestamp_micros(value.timestamp_micros()).unwrap_or(value)
}

impl AuditRecord {
    /// Builds a record and links it to `prev_hash`.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        tenant_id: Uuid,
        seq: i64,
        occurred_at: DateTime<Utc>,
        actor_kind: String,
        actor_id: Uuid,
        action: String,
        category: String,
        object_type: Option<String>,
        object_id: Option<Uuid>,
        request_id: Option<Uuid>,
        correlation_id: Option<Uuid>,
        payload: Value,
        prev_hash: String,
    ) -> Result<Self, CanonicalError> {
        let mut record = AuditRecord {
            id: Uuid::new_v4(),
            tenant_id,
            seq,
            occurred_at: truncate_to_micros(occurred_at),
            actor_kind,
            actor_id,
            action,
            category,
            object_type,
            object_id,
            request_id,
            correlation_id,
            payload,
            prev_hash,
            record_hash: String::new(),
        };
        record.record_hash = record.recompute_hash()?;
        Ok(record)
    }

    /// The normalized, canonical form that is hashed.
    pub fn canonical_form(&self) -> Result<String, CanonicalError> {
        canonicalize(&json!({
            "tenant_id": self.tenant_id,
            "seq": self.seq,
            "occurred_at": self.occurred_at.to_rfc3339_opts(SecondsFormat::Micros, true),
            "actor_kind": self.actor_kind,
            "actor_id": self.actor_id,
            "action": self.action,
            "category": self.category,
            "object_type": self.object_type,
            "object_id": self.object_id,
            "request_id": self.request_id,
            "correlation_id": self.correlation_id,
            "payload": self.payload,
            "prev_hash": self.prev_hash,
        }))
    }

    /// Recomputes this record's own digest from its fields and `prev_hash`.
    pub fn recompute_hash(&self) -> Result<String, CanonicalError> {
        let canonical = self.canonical_form()?;
        Ok(sm3_hex(
            format!("{}{}", self.prev_hash, canonical).as_bytes(),
        ))
    }
}

/// The result of verifying a tenant chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChainVerification {
    pub valid: bool,
    pub checked: u64,
    pub broken_at_seq: Option<i64>,
    pub reason: Option<String>,
}

/// Verifies a tenant chain. Records must be supplied in ascending `seq` order.
pub fn verify_chain(tenant_id: Uuid, records: &[AuditRecord]) -> ChainVerification {
    let mut expected_prev = genesis_hash(tenant_id);
    let mut checked: u64 = 0;

    for (expected_seq, record) in (1_i64..).zip(records.iter()) {
        if record.seq != expected_seq {
            return ChainVerification {
                valid: false,
                checked,
                broken_at_seq: Some(record.seq),
                reason: Some(format!(
                    "expected sequence {expected_seq} but found {}",
                    record.seq
                )),
            };
        }
        if record.prev_hash != expected_prev {
            return ChainVerification {
                valid: false,
                checked,
                broken_at_seq: Some(record.seq),
                reason: Some("prev_hash does not match the preceding record".to_string()),
            };
        }
        match record.recompute_hash() {
            Ok(hash) if hash == record.record_hash => {}
            Ok(_) => {
                return ChainVerification {
                    valid: false,
                    checked,
                    broken_at_seq: Some(record.seq),
                    reason: Some("record_hash does not match the record content".to_string()),
                }
            }
            Err(error) => {
                return ChainVerification {
                    valid: false,
                    checked,
                    broken_at_seq: Some(record.seq),
                    reason: Some(format!("record could not be canonicalised: {error}")),
                }
            }
        }
        expected_prev = record.record_hash.clone();
        checked += 1;
    }

    ChainVerification {
        valid: true,
        checked,
        broken_at_seq: None,
        reason: None,
    }
}
