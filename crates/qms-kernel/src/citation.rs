//! G1 citation applicability.
//!
//! Final plan section 5: an Agent may only create AI_DRAFTED records whose
//! citations resolve to an existing, applicable version. Citation existence is
//! necessary but is **not** proof of anything.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The kinds of object a citation can resolve to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RefType {
    QualityEvent,
    ContainmentAction,
    ProblemSolving,
    RecallCase,
    ChangeControl,
    ControlledDocument,
    TrainingRecord,
    RiskItem,
    InspectionSpec,
    AuditCase,
    ComplianceParty,
    ProductReference,
    LotGenealogy,
    EvidenceSnapshot,
    SourceRecordVersion,
}

impl RefType {
    pub fn as_str(self) -> &'static str {
        match self {
            RefType::QualityEvent => "QUALITY_EVENT",
            RefType::ContainmentAction => "CONTAINMENT_ACTION",
            RefType::ProblemSolving => "PROBLEM_SOLVING",
            RefType::RecallCase => "RECALL_CASE",
            RefType::ChangeControl => "CHANGE_CONTROL",
            RefType::ControlledDocument => "CONTROLLED_DOCUMENT",
            RefType::TrainingRecord => "TRAINING_RECORD",
            RefType::RiskItem => "RISK_ITEM",
            RefType::InspectionSpec => "INSPECTION_SPEC",
            RefType::AuditCase => "AUDIT_CASE",
            RefType::ComplianceParty => "COMPLIANCE_PARTY",
            RefType::ProductReference => "PRODUCT_REFERENCE",
            RefType::LotGenealogy => "LOT_GENEALOGY",
            RefType::EvidenceSnapshot => "EVIDENCE_SNAPSHOT",
            RefType::SourceRecordVersion => "SOURCE_RECORD_VERSION",
        }
    }

    pub fn parse(value: &str) -> Option<RefType> {
        const ALL: [RefType; 15] = [
            RefType::QualityEvent,
            RefType::ContainmentAction,
            RefType::ProblemSolving,
            RefType::RecallCase,
            RefType::ChangeControl,
            RefType::ControlledDocument,
            RefType::TrainingRecord,
            RefType::RiskItem,
            RefType::InspectionSpec,
            RefType::AuditCase,
            RefType::ComplianceParty,
            RefType::ProductReference,
            RefType::LotGenealogy,
            RefType::EvidenceSnapshot,
            RefType::SourceRecordVersion,
        ];
        ALL.into_iter()
            .find(|candidate| candidate.as_str() == value)
    }
}

/// A citation supplied by an agent draft.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    pub ref_type: RefType,
    pub ref_id: Uuid,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

/// A reference the server can actually resolve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvableRef {
    pub ref_type: RefType,
    pub ref_id: Uuid,
    pub version: String,
    pub applicable: bool,
    pub applicable_from: Option<DateTime<Utc>>,
    pub applicable_until: Option<DateTime<Utc>>,
    pub tenant_id: Uuid,
}

/// The set of references the server can resolve for the acting tenant.
#[derive(Clone, Debug, Default)]
pub struct CitationIndex {
    refs: Vec<ResolvableRef>,
}

impl CitationIndex {
    pub fn new(refs: Vec<ResolvableRef>) -> Self {
        Self { refs }
    }

    pub fn is_empty(&self) -> bool {
        self.refs.is_empty()
    }

    fn find(&self, tenant: Uuid, citation: &Citation) -> Option<&ResolvableRef> {
        self.refs.iter().find(|candidate| {
            candidate.tenant_id == tenant
                && candidate.ref_type == citation.ref_type
                && candidate.ref_id == citation.ref_id
                && candidate.version == citation.version
        })
    }
}

/// Why a citation set was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CitationError {
    NoCitations,
    NotFound {
        ref_type: RefType,
        ref_id: Uuid,
        version: String,
    },
    VersionNotApplicable {
        ref_type: RefType,
        ref_id: Uuid,
        version: String,
        reason: String,
    },
    OutOfScope {
        ref_type: RefType,
        ref_id: Uuid,
        version: String,
    },
}

impl CitationError {
    pub fn code(&self) -> &'static str {
        match self {
            CitationError::NoCitations => "CITATION_REQUIRED",
            CitationError::NotFound { .. } => "CITATION_NOT_FOUND",
            CitationError::VersionNotApplicable { .. } => "CITATION_VERSION_NOT_APPLICABLE",
            CitationError::OutOfScope { .. } => "CITATION_OUT_OF_SCOPE",
        }
    }

    pub fn message(&self) -> String {
        match self {
            CitationError::NoCitations => {
                "at least one resolvable, applicable citation is required".to_string()
            }
            CitationError::NotFound {
                ref_type,
                ref_id,
                version,
            } => format!(
                "citation {} {ref_id} version {version} could not be resolved for this tenant",
                ref_type.as_str()
            ),
            CitationError::VersionNotApplicable {
                ref_type,
                ref_id,
                version,
                reason,
            } => format!(
                "citation {} {ref_id} version {version} is not applicable: {reason}",
                ref_type.as_str()
            ),
            CitationError::OutOfScope {
                ref_type,
                ref_id,
                version,
            } => format!(
                "citation {} {ref_id} version {version} is outside the applicable scope",
                ref_type.as_str()
            ),
        }
    }
}

/// The result of a successful citation check.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CitationCheck {
    pub count: usize,
    pub resolved: usize,
    pub note: &'static str,
}

/// A citation being resolvable and applicable is necessary but never proof.
pub const CITATION_NOT_PROOF_NOTE: &str = "A resolvable, applicable citation is necessary but is \
not proof: citation existence does not establish that the cited text supports the drafted \
conclusion. A human reviewer remains accountable for the content of any AI_DRAFTED record.";

/// Validates that every citation resolves to an existing, applicable version
/// inside the acting tenant.
pub fn validate_citations(
    actor_tenant: Uuid,
    citations: &[Citation],
    index: &CitationIndex,
    as_of: DateTime<Utc>,
) -> Result<CitationCheck, CitationError> {
    if citations.is_empty() {
        return Err(CitationError::NoCitations);
    }

    let mut resolved = 0usize;
    for citation in citations {
        let found = index
            .find(actor_tenant, citation)
            .ok_or_else(|| CitationError::NotFound {
                ref_type: citation.ref_type,
                ref_id: citation.ref_id,
                version: citation.version.clone(),
            })?;

        if !found.applicable {
            return Err(CitationError::VersionNotApplicable {
                ref_type: citation.ref_type,
                ref_id: citation.ref_id,
                version: citation.version.clone(),
                reason: "the version is not marked applicable".to_string(),
            });
        }
        if let Some(from) = found.applicable_from {
            if as_of < from {
                return Err(CitationError::VersionNotApplicable {
                    ref_type: citation.ref_type,
                    ref_id: citation.ref_id,
                    version: citation.version.clone(),
                    reason: format!("the applicability window starts at {from}"),
                });
            }
        }
        if let Some(until) = found.applicable_until {
            if as_of > until {
                return Err(CitationError::VersionNotApplicable {
                    ref_type: citation.ref_type,
                    ref_id: citation.ref_id,
                    version: citation.version.clone(),
                    reason: format!("the applicability window ended at {until}"),
                });
            }
        }
        resolved += 1;
    }

    Ok(CitationCheck {
        count: citations.len(),
        resolved,
        note: CITATION_NOT_PROOF_NOTE,
    })
}
