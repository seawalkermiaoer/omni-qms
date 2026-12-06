//! Closure assessment.
//!
//! Final plan section 6: closure and release are blocked by missing or failing
//! tests, stale data, and unverified or failed containment. Releasing one hold
//! never releases other independent holds.

use crate::capa::CapaState;
use crate::containment::ContainmentState;
use crate::sync::{FreshnessStatus, SourceSyncHealth};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A containment action as seen by the closure assessment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainmentSummary {
    pub action_id: Uuid,
    pub state: ContainmentState,
    pub hold_reason: String,
}

/// Releasing one hold never releases other independent holds.
pub fn remaining_independent_holds(
    holds: &[ContainmentSummary],
    released_action_id: Uuid,
) -> Vec<ContainmentSummary> {
    holds
        .iter()
        .filter(|hold| hold.action_id != released_action_id)
        .cloned()
        .collect()
}

/// The inspection status of a required test.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum InspectionStatus {
    Normal,
    Abnormal,
    Missing,
    Unreviewed,
    Expired,
}

impl InspectionStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            InspectionStatus::Normal => "NORMAL",
            InspectionStatus::Abnormal => "ABNORMAL",
            InspectionStatus::Missing => "MISSING",
            InspectionStatus::Unreviewed => "UNREVIEWED",
            InspectionStatus::Expired => "EXPIRED",
        }
    }

    pub fn parse(value: &str) -> Option<InspectionStatus> {
        match value {
            "NORMAL" => Some(InspectionStatus::Normal),
            "ABNORMAL" => Some(InspectionStatus::Abnormal),
            "MISSING" => Some(InspectionStatus::Missing),
            "UNREVIEWED" => Some(InspectionStatus::Unreviewed),
            "EXPIRED" => Some(InspectionStatus::Expired),
            _ => None,
        }
    }
}

/// A required test and its current status.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TestRequirement {
    pub test_code: String,
    pub status: InspectionStatus,
    pub spec_version: String,
    pub sample_ref: Option<String>,
    pub reviewed_by: Option<Uuid>,
}

/// Freshness of a piece of evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EvidenceFreshness {
    pub evidence_id: Uuid,
    pub captured_at: DateTime<Utc>,
    pub max_age_seconds: i64,
    pub required: bool,
}

/// A CAPA as seen by the closure assessment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapaSummary {
    pub capa_id: Uuid,
    pub status: CapaState,
}

/// Everything the closure assessment needs.
#[derive(Clone, Debug)]
pub struct ClosureInput {
    pub tests: Vec<TestRequirement>,
    pub evidence: Vec<EvidenceFreshness>,
    pub containment: Vec<ContainmentSummary>,
    pub capa: Option<CapaSummary>,
    pub effectiveness_reviewed: bool,
    /// The sync health of every source system this event depends on.
    pub source_sync: Vec<SourceSyncHealth>,
    pub as_of: DateTime<Utc>,
}

/// A single reason closure is blocked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClosureBlocker {
    MissingTest {
        code: String,
    },
    AbnormalTest {
        code: String,
    },
    UnreviewedTest {
        code: String,
    },
    ExpiredTest {
        code: String,
    },
    StaleEvidence {
        evidence_id: Uuid,
        age_seconds: i64,
        max_age_seconds: i64,
    },
    ContainmentPending {
        action_id: Uuid,
    },
    ContainmentAcknowledgedUnverified {
        action_id: Uuid,
    },
    ContainmentFailed {
        action_id: Uuid,
    },
    CapaMissing,
    CapaNotEffective {
        capa_id: Uuid,
    },
    EffectivenessReviewMissing,
    SourceSyncUnreconciled {
        source_system: String,
        sync_run_id: String,
    },
    SourceNeverSynced {
        source_system: String,
    },
    SourceEvidenceStale {
        source_system: String,
        age_seconds: i64,
        max_age_seconds: i64,
    },
    /// A high risk dataset does not meet the contract it was agreed against.
    SourceContractNotReady {
        source_system: String,
        gaps: Vec<String>,
    },
}

impl ClosureBlocker {
    /// The stable machine readable code used by the HTTP layer.
    pub fn code(&self) -> &'static str {
        match self {
            ClosureBlocker::MissingTest { .. } => "MISSING_TEST",
            ClosureBlocker::AbnormalTest { .. } => "ABNORMAL_TEST",
            ClosureBlocker::UnreviewedTest { .. } => "UNREVIEWED_TEST",
            ClosureBlocker::ExpiredTest { .. } => "EXPIRED_TEST",
            ClosureBlocker::StaleEvidence { .. } => "STALE_EVIDENCE",
            ClosureBlocker::ContainmentPending { .. } => "CONTAINMENT_PENDING",
            ClosureBlocker::ContainmentAcknowledgedUnverified { .. } => {
                "CONTAINMENT_ACKNOWLEDGED_UNVERIFIED"
            }
            ClosureBlocker::ContainmentFailed { .. } => "CONTAINMENT_FAILED",
            ClosureBlocker::CapaMissing => "CAPA_MISSING",
            ClosureBlocker::CapaNotEffective { .. } => "CAPA_NOT_EFFECTIVE",
            ClosureBlocker::EffectivenessReviewMissing => "EFFECTIVENESS_REVIEW_MISSING",
            ClosureBlocker::SourceSyncUnreconciled { .. } => "SOURCE_SYNC_UNRECONCILED",
            ClosureBlocker::SourceNeverSynced { .. } => "SOURCE_NEVER_SYNCED",
            ClosureBlocker::SourceEvidenceStale { .. } => "SOURCE_EVIDENCE_STALE",
            ClosureBlocker::SourceContractNotReady { .. } => "SOURCE_CONTRACT_NOT_READY",
        }
    }

    pub fn message(&self) -> String {
        match self {
            ClosureBlocker::MissingTest { code } => format!("required test {code} is missing"),
            ClosureBlocker::AbnormalTest { code } => format!("required test {code} is abnormal"),
            ClosureBlocker::UnreviewedTest { code } => {
                format!("required test {code} has not been reviewed")
            }
            ClosureBlocker::ExpiredTest { code } => format!("required test {code} has expired"),
            ClosureBlocker::StaleEvidence {
                evidence_id,
                age_seconds,
                max_age_seconds,
            } => format!(
                "evidence {evidence_id} is {age_seconds}s old and exceeds the {max_age_seconds}s limit"
            ),
            ClosureBlocker::ContainmentPending { action_id } => {
                format!("containment action {action_id} is still pending")
            }
            ClosureBlocker::ContainmentAcknowledgedUnverified { action_id } => format!(
                "containment action {action_id} was acknowledged but its actual state is unverified"
            ),
            ClosureBlocker::ContainmentFailed { action_id } => {
                format!("containment action {action_id} failed")
            }
            ClosureBlocker::CapaMissing => "no CAPA is linked to this event".to_string(),
            ClosureBlocker::CapaNotEffective { capa_id } => {
                format!("CAPA {capa_id} is not effective")
            }
            ClosureBlocker::EffectivenessReviewMissing => {
                "the CAPA effectiveness review has not been recorded".to_string()
            }
            ClosureBlocker::SourceSyncUnreconciled {
                source_system,
                sync_run_id,
            } => format!(
                "sync run {sync_run_id} of {source_system} is not reconciled, so its records may be incomplete"
            ),
            ClosureBlocker::SourceNeverSynced { source_system } => {
                format!("{source_system} has never delivered a record to this platform")
            }
            ClosureBlocker::SourceEvidenceStale {
                source_system,
                age_seconds,
                max_age_seconds,
            } => format!(
                "the newest record of {source_system} is {age_seconds}s old and exceeds the {max_age_seconds}s limit"
            ),
            ClosureBlocker::SourceContractNotReady {
                source_system,
                gaps,
            } => format!(
                "{source_system} does not meet its agreed data contract: {}",
                gaps.join(", ")
            ),
        }
    }
}

/// The result of a closure assessment.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ClosureAssessment {
    pub blockers: Vec<ClosureBlocker>,
}

impl ClosureAssessment {
    pub fn is_clear(&self) -> bool {
        self.blockers.is_empty()
    }
}

/// Assesses whether an event may be closed.
pub fn assess_closure(input: &ClosureInput) -> ClosureAssessment {
    let mut blockers = Vec::new();

    for test in &input.tests {
        match test.status {
            InspectionStatus::Normal => {}
            InspectionStatus::Missing => blockers.push(ClosureBlocker::MissingTest {
                code: test.test_code.clone(),
            }),
            InspectionStatus::Abnormal => blockers.push(ClosureBlocker::AbnormalTest {
                code: test.test_code.clone(),
            }),
            InspectionStatus::Unreviewed => blockers.push(ClosureBlocker::UnreviewedTest {
                code: test.test_code.clone(),
            }),
            InspectionStatus::Expired => blockers.push(ClosureBlocker::ExpiredTest {
                code: test.test_code.clone(),
            }),
        }
    }

    for evidence in &input.evidence {
        if !evidence.required {
            continue;
        }
        let age = (input.as_of - evidence.captured_at).num_seconds();
        if age > evidence.max_age_seconds {
            blockers.push(ClosureBlocker::StaleEvidence {
                evidence_id: evidence.evidence_id,
                age_seconds: age,
                max_age_seconds: evidence.max_age_seconds,
            });
        }
    }

    for hold in &input.containment {
        match hold.state {
            ContainmentState::Verified => {}
            ContainmentState::Pending => blockers.push(ClosureBlocker::ContainmentPending {
                action_id: hold.action_id,
            }),
            ContainmentState::Acknowledged => {
                blockers.push(ClosureBlocker::ContainmentAcknowledgedUnverified {
                    action_id: hold.action_id,
                })
            }
            ContainmentState::Failed => blockers.push(ClosureBlocker::ContainmentFailed {
                action_id: hold.action_id,
            }),
        }
    }

    match &input.capa {
        None => blockers.push(ClosureBlocker::CapaMissing),
        Some(capa) => {
            if capa.status != CapaState::Effective {
                blockers.push(ClosureBlocker::CapaNotEffective {
                    capa_id: capa.capa_id,
                });
            }
        }
    }

    if !input.effectiveness_reviewed {
        blockers.push(ClosureBlocker::EffectivenessReviewMissing);
    }

    // A high risk decision may not rest on a feed that is unreconciled, stale
    // or has never delivered anything: the platform would be certifying facts
    // it cannot show it holds.
    for health in &input.source_sync {
        for sync_run_id in &health.unreconciled_runs {
            blockers.push(ClosureBlocker::SourceSyncUnreconciled {
                source_system: health.source_system.clone(),
                sync_run_id: sync_run_id.clone(),
            });
        }
        match health.freshness {
            FreshnessStatus::Fresh => {}
            FreshnessStatus::Never => blockers.push(ClosureBlocker::SourceNeverSynced {
                source_system: health.source_system.clone(),
            }),
            FreshnessStatus::Stale {
                age_seconds,
                max_age_seconds,
            } => blockers.push(ClosureBlocker::SourceEvidenceStale {
                source_system: health.source_system.clone(),
                age_seconds,
                max_age_seconds,
            }),
        }

        // A high risk dataset that does not meet its agreed contract cannot
        // support a decision: the platform would be certifying facts it cannot
        // show it holds. A lower risk dataset is escalated to its owners
        // instead of blocking every judgment that touches it.
        if !health.contract_gaps.is_empty()
            && health.contract_risk.is_some_and(|risk| risk.is_high_risk())
        {
            blockers.push(ClosureBlocker::SourceContractNotReady {
                source_system: health.source_system.clone(),
                gaps: health.contract_gaps.clone(),
            });
        }
    }

    ClosureAssessment { blockers }
}
