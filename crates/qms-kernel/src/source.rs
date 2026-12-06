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
    /// The version the source system reports, when it versions its records.
    /// A source system without versions delivers `None` and the tenant declares
    /// how a change is identified instead; the platform never invents one.
    pub source_version: Option<String>,
    pub site_id: String,
    pub occurred_at: DateTime<Utc>,
    pub ingested_at: DateTime<Utc>,
    pub unit: String,
    /// The business quantity of the fact in `unit`, when the source system
    /// reports one. Reconciliation refuses to call a run complete while a
    /// declared quantity cannot be proven from the ingested facts.
    pub quantity: Option<i64>,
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
    /// The version the source system reports, when it versions its records.
    /// A source system without versions delivers `None` and the tenant declares
    /// how a change is identified instead; the platform never invents one.
    pub source_version: Option<String>,
    pub occurred_at: DateTime<Utc>,
    pub unit: String,
    pub quantity: Option<i64>,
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

/// A deletion marker reported by the source system.
///
/// A deletion never erases history: it appends a marker version that supersedes
/// the previous one, and every signed version stays readable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletionInput {
    pub new_version: i64,
    /// The version the source system reports, when it versions its records.
    /// A source system without versions delivers `None` and the tenant declares
    /// how a change is identified instead; the platform never invents one.
    pub source_version: Option<String>,
    pub occurred_at: DateTime<Utc>,
    pub unit: String,
    pub sync_run_id: String,
    pub reason: String,
    pub impact: ImpactAssessment,
}

/// The result of validating a deletion marker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeletionOutcome {
    pub append_version: i64,
    pub superseded_version: i64,
    pub preserved_signed_versions: Vec<i64>,
    pub requires_re_review: bool,
    pub requires_resign: bool,
}

/// Why a source fact, correction or deletion was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SourceError {
    MissingField { field: &'static str },
    NegativeQuantity { quantity: i64 },
    PayloadHashMismatch { expected: String, actual: String },
    VersionNotIncreasing { current: i64, proposed: i64 },
    EmptyCorrectionReason,
    ImpactAssessmentMissing,
    InvalidImpactAssessment { reason: String },
    EmptyDeletionReason,
    DeletionImpactMissing,
    InvalidDeletionImpact { reason: String },
    AlreadyDeleted,
    SignedEvidenceImmutable { version: i64 },
    Canonical(CanonicalError),
}

impl SourceError {
    pub fn code(&self) -> &'static str {
        match self {
            SourceError::MissingField { .. } => "VALIDATION_FAILED",
            SourceError::NegativeQuantity { .. } => "SOURCE_QUANTITY_INVALID",
            SourceError::PayloadHashMismatch { .. } => "SOURCE_PAYLOAD_HASH_MISMATCH",
            SourceError::VersionNotIncreasing { .. } => "SOURCE_CORRECTION_VERSION_NOT_INCREASING",
            SourceError::EmptyCorrectionReason => "SOURCE_CORRECTION_REASON_REQUIRED",
            SourceError::ImpactAssessmentMissing => "SOURCE_CORRECTION_IMPACT_REQUIRED",
            SourceError::InvalidImpactAssessment { .. } => "SOURCE_CORRECTION_IMPACT_INVALID",
            SourceError::EmptyDeletionReason => "SOURCE_DELETION_REASON_REQUIRED",
            SourceError::DeletionImpactMissing => "SOURCE_DELETION_IMPACT_REQUIRED",
            SourceError::InvalidDeletionImpact { .. } => "SOURCE_DELETION_IMPACT_INVALID",
            SourceError::AlreadyDeleted => "SOURCE_RECORD_ALREADY_DELETED",
            SourceError::SignedEvidenceImmutable { .. } => "SOURCE_SIGNED_EVIDENCE_IMMUTABLE",
            SourceError::Canonical(_) => "PAYLOAD_NOT_CANONICALISABLE",
        }
    }

    pub fn message(&self) -> String {
        match self {
            SourceError::MissingField { field } => format!("source field `{field}` is required"),
            SourceError::NegativeQuantity { quantity } => {
                format!("the business quantity may not be negative, got {quantity}")
            }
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
            SourceError::EmptyDeletionReason => "a deletion must state a reason".to_string(),
            SourceError::DeletionImpactMissing => {
                "a deletion must carry an impact assessment".to_string()
            }
            SourceError::InvalidDeletionImpact { reason } => {
                format!("the deletion impact assessment is invalid: {reason}")
            }
            SourceError::AlreadyDeleted => {
                "this source record is already deleted; history may not be rewritten".to_string()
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
        ("site_id", fact.site_id.as_str()),
        ("unit", fact.unit.as_str()),
        ("sync_run_id", fact.sync_run_id.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(SourceError::MissingField { field });
        }
    }
    if let Some(version) = fact.source_version.as_deref() {
        if version.trim().is_empty() {
            return Err(SourceError::MissingField {
                field: "source_version",
            });
        }
    }
    if let Some(quantity) = fact.quantity {
        if quantity < 0 {
            return Err(SourceError::NegativeQuantity { quantity });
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
        ("unit", input.unit.as_str()),
        ("sync_run_id", input.sync_run_id.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(SourceError::MissingField { field });
        }
    }
    if let Some(version) = input.source_version.as_deref() {
        if version.trim().is_empty() {
            return Err(SourceError::MissingField {
                field: "source_version",
            });
        }
    }
    if let Some(quantity) = input.quantity {
        if quantity < 0 {
            return Err(SourceError::NegativeQuantity { quantity });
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

/// Validates a deletion marker that appends a version.
///
/// A record that is already deleted may not be deleted again, and a deletion
/// that touches signed evidence has to require both re-review and re-signature.
pub fn validate_deletion(
    current_version: i64,
    signed_versions: &[i64],
    already_deleted: bool,
    input: &DeletionInput,
) -> Result<DeletionOutcome, SourceError> {
    if already_deleted {
        return Err(SourceError::AlreadyDeleted);
    }
    if input.new_version <= current_version {
        return Err(SourceError::VersionNotIncreasing {
            current: current_version,
            proposed: input.new_version,
        });
    }
    if input.reason.trim().is_empty() {
        return Err(SourceError::EmptyDeletionReason);
    }
    if input.impact.summary.trim().is_empty() {
        return Err(SourceError::DeletionImpactMissing);
    }
    for (field, value) in [
        ("unit", input.unit.as_str()),
        ("sync_run_id", input.sync_run_id.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(SourceError::MissingField { field });
        }
    }
    if let Some(version) = input.source_version.as_deref() {
        if version.trim().is_empty() {
            return Err(SourceError::MissingField {
                field: "source_version",
            });
        }
    }

    let touches_signed = input
        .impact
        .affected_objects
        .iter()
        .any(|object| object.signed);
    if touches_signed && !(input.impact.requires_re_review && input.impact.requires_resign) {
        return Err(SourceError::InvalidDeletionImpact {
            reason: "a deletion that touches signed evidence must require both re-review and \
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

    Ok(DeletionOutcome {
        append_version: input.new_version,
        superseded_version: current_version,
        preserved_signed_versions: preserved,
        requires_re_review: input.impact.requires_re_review,
        requires_resign: input.impact.requires_resign,
    })
}

/// How many times an ingest of the same source record may fail before the
/// platform stops accepting automatic retries.
pub const MAX_INGEST_ATTEMPTS: i64 = 3;

/// The lifecycle of an ingest that the platform refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IngestFailureStatus {
    /// Still within the attempt budget; the source may try again.
    Open,
    /// The attempt budget is exhausted; only a human may replay it.
    DeadLetter,
    /// The payload was ingested after all, by a manual replay or by a later
    /// attempt that stayed inside the budget.
    Replayed,
}

impl IngestFailureStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            IngestFailureStatus::Open => "OPEN",
            IngestFailureStatus::DeadLetter => "DEAD_LETTER",
            IngestFailureStatus::Replayed => "REPLAYED",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "OPEN" => Some(IngestFailureStatus::Open),
            "DEAD_LETTER" => Some(IngestFailureStatus::DeadLetter),
            "REPLAYED" => Some(IngestFailureStatus::Replayed),
            _ => None,
        }
    }
}

/// The status an ingest failure has after `attempts` refused attempts.
///
/// The budget is finite on purpose: an ingest that keeps failing becomes a dead
/// letter instead of being retried forever.
pub fn ingest_failure_status(attempts: i64, max_attempts: i64) -> IngestFailureStatus {
    if attempts >= max_attempts {
        IngestFailureStatus::DeadLetter
    } else {
        IngestFailureStatus::Open
    }
}
