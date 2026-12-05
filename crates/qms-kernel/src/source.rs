//! Source fact envelope and correction semantics.
//!
//! Final plan sections 2 and 3: every source fact records source_system,
//! source_record_id, source_version, site_id, occurred_at, ingested_at, unit,
//! payload_hash and sync_run_id. Corrections append a version and an impact
//! assessment; signed evidence is never overwritten. QMS never writes to a
//! source system database.

use crate::canonical::{digest_value, CanonicalError};
use chrono::{DateTime, Utc};
use serde_json::Value;
use uuid::Uuid;

/// A fact as reported by an authoritative source system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceFact {
    pub source_system: String,
    pub source_record_id: String,
    pub source_version: String,
    pub site_id: String,
    pub occurred_at: DateTime<Utc>,
    pub ingested_at: DateTime<Utc>,
    pub unit: String,
    pub payload: Value,
    pub payload_hash: String,
    pub sync_run_id: String,
}

/// An object affected by a correction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AffectedObject {
    pub object_type: String,
    pub object_id: Uuid,
    pub evidence_version: i64,
    pub signed: bool,
}

/// The impact assessment attached to a correction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImpactAssessment {
    pub summary: String,
    pub affected_objects: Vec<AffectedObject>,
    pub requires_re_review: bool,
    pub requires_resign: bool,
}

/// A correction that appends a new version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorrectionInput {
    pub new_version: i64,
    pub source_version: String,
    pub occurred_at: DateTime<Utc>,
    pub unit: String,
    pub payload: Value,
    pub payload_hash: String,
    pub sync_run_id: String,
    pub reason: String,
    pub impact: ImpactAssessment,
}

/// The result of validating a correction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorrectionOutcome {
    pub append_version: i64,
    pub superseded_version: i64,
    pub preserved_signed_versions: Vec<i64>,
    pub requires_re_review: bool,
    pub requires_resign: bool,
}

/// Why a source fact or correction was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceError {
    MissingField { field: &'static str },
    PayloadHashMismatch { expected: String, actual: String },
    VersionNotIncreasing { current: i64, proposed: i64 },
    EmptyCorrectionReason,
    ImpactAssessmentMissing,
    InvalidImpactAssessment { reason: String },
    SignedEvidenceImmutable { version: i64 },
    Canonical(CanonicalError),
}

impl SourceError {
    pub fn code(&self) -> &'static str {
        match self {
            SourceError::MissingField { .. } => "VALIDATION_FAILED",
            SourceError::PayloadHashMismatch { .. } => "SOURCE_PAYLOAD_HASH_MISMATCH",
            SourceError::VersionNotIncreasing { .. } => "SOURCE_CORRECTION_VERSION_NOT_INCREASING",
            SourceError::EmptyCorrectionReason => "SOURCE_CORRECTION_REASON_REQUIRED",
            SourceError::ImpactAssessmentMissing => "SOURCE_CORRECTION_IMPACT_REQUIRED",
            SourceError::InvalidImpactAssessment { .. } => "SOURCE_CORRECTION_IMPACT_INVALID",
            SourceError::SignedEvidenceImmutable { .. } => "SOURCE_SIGNED_EVIDENCE_IMMUTABLE",
            SourceError::Canonical(_) => "PAYLOAD_NOT_CANONICALISABLE",
        }
    }

    pub fn message(&self) -> String {
        match self {
            SourceError::MissingField { field } => format!("source field `{field}` is required"),
            SourceError::PayloadHashMismatch { expected, actual } => format!(
                "payload hash mismatch: the payload digests to {actual} but {expected} was declared"
            ),
            SourceError::VersionNotIncreasing { current, proposed } => format!(
                "a correction must increase the version: current is {current}, proposed {proposed}"
            ),
            SourceError::EmptyCorrectionReason => "a correction must state a reason".to_string(),
            SourceError::ImpactAssessmentMissing => {
                "a correction must carry an impact assessment".to_string()
            }
            SourceError::InvalidImpactAssessment { reason } => {
                format!("the impact assessment is invalid: {reason}")
            }
            SourceError::SignedEvidenceImmutable { version } => format!(
                "signed evidence at version {version} is immutable and may never be overwritten"
            ),
            SourceError::Canonical(error) => error.to_string(),
        }
    }
}

/// Validates the mandatory envelope of a source fact.
pub fn validate_fact(fact: &SourceFact) -> Result<(), SourceError> {
    for (field, value) in [
        ("source_system", fact.source_system.as_str()),
        ("source_record_id", fact.source_record_id.as_str()),
        ("source_version", fact.source_version.as_str()),
        ("site_id", fact.site_id.as_str()),
        ("unit", fact.unit.as_str()),
        ("sync_run_id", fact.sync_run_id.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(SourceError::MissingField { field });
        }
    }

    let actual = digest_value(&fact.payload).map_err(SourceError::Canonical)?;
    if actual != fact.payload_hash {
        return Err(SourceError::PayloadHashMismatch {
            expected: fact.payload_hash.clone(),
            actual,
        });
    }
    Ok(())
}

/// Validates a correction that appends a version.
pub fn validate_correction(
    current_version: i64,
    signed_versions: &[i64],
    input: &CorrectionInput,
) -> Result<CorrectionOutcome, SourceError> {
    if input.new_version <= current_version {
        return Err(SourceError::VersionNotIncreasing {
            current: current_version,
            proposed: input.new_version,
        });
    }
    if input.reason.trim().is_empty() {
        return Err(SourceError::EmptyCorrectionReason);
    }
    if input.impact.summary.trim().is_empty() {
        return Err(SourceError::ImpactAssessmentMissing);
    }
    for (field, value) in [
        ("source_version", input.source_version.as_str()),
        ("unit", input.unit.as_str()),
        ("sync_run_id", input.sync_run_id.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(SourceError::MissingField { field });
        }
    }

    let actual = digest_value(&input.payload).map_err(SourceError::Canonical)?;
    if actual != input.payload_hash {
        return Err(SourceError::PayloadHashMismatch {
            expected: input.payload_hash.clone(),
            actual,
        });
    }

    let touches_signed = input
        .impact
        .affected_objects
        .iter()
        .any(|object| object.signed);
    if touches_signed && !(input.impact.requires_re_review && input.impact.requires_resign) {
        return Err(SourceError::InvalidImpactAssessment {
            reason: "a correction that touches signed evidence must require both re-review and \
re-signature"
                .to_string(),
        });
    }

    let mut preserved: Vec<i64> = signed_versions
        .iter()
        .copied()
        .filter(|version| *version <= current_version)
        .collect();
    preserved.sort_unstable();
    preserved.dedup();

    Ok(CorrectionOutcome {
        append_version: input.new_version,
        superseded_version: current_version,
        preserved_signed_versions: preserved,
        requires_re_review: input.impact.requires_re_review,
        requires_resign: input.impact.requires_resign,
    })
}
