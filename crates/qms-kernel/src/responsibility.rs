//! Final plan section 3 item 1 and section 9 gate 1: the data source
//! responsibility matrix, and who has to be told when a feed stops or a
//! declared run stays unreconciled.
//!
//! A dataset may only be used for a quality decision when the platform can
//! name the business owner and the interface owner who answer for it. A silent
//! feed or an unexplained difference is escalated to those named owners instead
//! of ageing quietly in a dashboard.

use std::fmt;

use crate::sync::{FreshnessStatus, SourceSyncHealth};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

impl RiskLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            RiskLevel::Low => "LOW",
            RiskLevel::Medium => "MEDIUM",
            RiskLevel::High => "HIGH",
            RiskLevel::Critical => "CRITICAL",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "LOW" => Some(RiskLevel::Low),
            "MEDIUM" => Some(RiskLevel::Medium),
            "HIGH" => Some(RiskLevel::High),
            "CRITICAL" => Some(RiskLevel::Critical),
            _ => None,
        }
    }

    /// A high risk dataset may not run on a default freshness limit: its
    /// synchronisation timeliness has to be measured and agreed.
    pub fn is_high_risk(self) -> bool {
        matches!(self, RiskLevel::High | RiskLevel::Critical)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceResponsibility {
    pub source_system: String,
    pub dataset: String,
    pub master_system: String,
    pub business_owner: String,
    pub interface_owner: String,
    pub access_scope: String,
    pub quality_purpose: String,
    pub retention_requirement: String,
    pub risk_level: RiskLevel,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ResponsibilityError {
    SourceSystemRequired,
    DatasetRequired,
    MasterSystemRequired,
    BusinessOwnerRequired,
    InterfaceOwnerRequired,
    AccessScopeRequired,
    QualityPurposeRequired,
    RetentionRequirementRequired,
    RiskLevelInvalid(String),
}

impl ResponsibilityError {
    pub fn code(&self) -> &'static str {
        match self {
            ResponsibilityError::SourceSystemRequired => "RESPONSIBILITY_SOURCE_SYSTEM_REQUIRED",
            ResponsibilityError::DatasetRequired => "RESPONSIBILITY_DATASET_REQUIRED",
            ResponsibilityError::MasterSystemRequired => "RESPONSIBILITY_MASTER_SYSTEM_REQUIRED",
            ResponsibilityError::BusinessOwnerRequired => "RESPONSIBILITY_BUSINESS_OWNER_REQUIRED",
            ResponsibilityError::InterfaceOwnerRequired => {
                "RESPONSIBILITY_INTERFACE_OWNER_REQUIRED"
            }
            ResponsibilityError::AccessScopeRequired => "RESPONSIBILITY_ACCESS_SCOPE_REQUIRED",
            ResponsibilityError::QualityPurposeRequired => {
                "RESPONSIBILITY_QUALITY_PURPOSE_REQUIRED"
            }
            ResponsibilityError::RetentionRequirementRequired => {
                "RESPONSIBILITY_RETENTION_REQUIREMENT_REQUIRED"
            }
            ResponsibilityError::RiskLevelInvalid(_) => "RESPONSIBILITY_RISK_LEVEL_INVALID",
        }
    }

    pub fn message(&self) -> String {
        match self {
            ResponsibilityError::SourceSystemRequired => {
                "the source system of a responsibility entry is required".to_string()
            }
            ResponsibilityError::DatasetRequired => "the dataset is required".to_string(),
            ResponsibilityError::MasterSystemRequired => {
                "the master system that owns the dataset is required".to_string()
            }
            ResponsibilityError::BusinessOwnerRequired => {
                "a named business owner is required".to_string()
            }
            ResponsibilityError::InterfaceOwnerRequired => {
                "a named interface owner is required".to_string()
            }
            ResponsibilityError::AccessScopeRequired => "the access scope is required".to_string(),
            ResponsibilityError::QualityPurposeRequired => {
                "the quality purpose is required".to_string()
            }
            ResponsibilityError::RetentionRequirementRequired => {
                "the retention requirement is required".to_string()
            }
            ResponsibilityError::RiskLevelInvalid(value) => {
                format!("`{value}` is not a risk level (LOW, MEDIUM, HIGH, CRITICAL)")
            }
        }
    }
}

impl fmt::Display for ResponsibilityError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for ResponsibilityError {}

/// Every field of the matrix is mandatory: an entry without a named owner or
/// without a retention requirement cannot be used to justify a quality decision.
pub fn validate_responsibility(entry: &SourceResponsibility) -> Result<(), ResponsibilityError> {
    let required = [
        (
            &entry.source_system,
            ResponsibilityError::SourceSystemRequired,
        ),
        (&entry.dataset, ResponsibilityError::DatasetRequired),
        (
            &entry.master_system,
            ResponsibilityError::MasterSystemRequired,
        ),
        (
            &entry.business_owner,
            ResponsibilityError::BusinessOwnerRequired,
        ),
        (
            &entry.interface_owner,
            ResponsibilityError::InterfaceOwnerRequired,
        ),
        (
            &entry.access_scope,
            ResponsibilityError::AccessScopeRequired,
        ),
        (
            &entry.quality_purpose,
            ResponsibilityError::QualityPurposeRequired,
        ),
        (
            &entry.retention_requirement,
            ResponsibilityError::RetentionRequirementRequired,
        ),
    ];

    for (value, error) in required {
        if value.trim().is_empty() {
            return Err(error);
        }
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EscalationReason {
    UnreconciledRun {
        sync_run_id: String,
    },
    NeverSynced,
    EvidenceStale {
        age_seconds: i64,
        max_age_seconds: i64,
    },
    /// The agreed data contract is not met by what was ingested.
    ContractNotReady {
        gaps: Vec<String>,
    },
}

impl EscalationReason {
    pub fn as_str(&self) -> &'static str {
        match self {
            EscalationReason::UnreconciledRun { .. } => "UNRECONCILED_RUN",
            EscalationReason::NeverSynced => "NEVER_SYNCED",
            EscalationReason::EvidenceStale { .. } => "EVIDENCE_STALE",
            EscalationReason::ContractNotReady { .. } => "CONTRACT_NOT_READY",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Escalation {
    pub source_system: String,
    pub risk_level: RiskLevel,
    pub business_owner: String,
    pub interface_owner: String,
    pub reasons: Vec<EscalationReason>,
}

/// The named owners a broken feed has to reach.
///
/// Without a responsibility entry the platform cannot name anybody, so there is
/// nothing to escalate to and the caller has to report the gap itself.
pub fn escalation_for(
    health: &SourceSyncHealth,
    entry: Option<&SourceResponsibility>,
) -> Option<Escalation> {
    let entry = entry?;

    let mut reasons = Vec::new();
    for sync_run_id in &health.unreconciled_runs {
        reasons.push(EscalationReason::UnreconciledRun {
            sync_run_id: sync_run_id.clone(),
        });
    }
    match health.freshness {
        FreshnessStatus::Never => reasons.push(EscalationReason::NeverSynced),
        FreshnessStatus::Stale {
            age_seconds,
            max_age_seconds,
        } => reasons.push(EscalationReason::EvidenceStale {
            age_seconds,
            max_age_seconds,
        }),
        FreshnessStatus::Fresh => {}
    }

    if !health.contract_gaps.is_empty() {
        reasons.push(EscalationReason::ContractNotReady {
            gaps: health.contract_gaps.clone(),
        });
    }

    if reasons.is_empty() {
        return None;
    }

    Some(Escalation {
        source_system: entry.source_system.clone(),
        risk_level: entry.risk_level,
        business_owner: entry.business_owner.clone(),
        interface_owner: entry.interface_owner.clone(),
        reasons,
    })
}
