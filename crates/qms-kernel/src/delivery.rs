//! Final plan section 3 item 12: what an FDE has to hand over.
//!
//! The connection is only worth paying for when the tenant can see the source
//! mapping, the test evidence, the reconciliation report, the operating SOP,
//! the named owners an alert has to reach and the way its data leaves the
//! platform. This module decides, from the facts the platform holds, whether
//! each of those six deliverables may be handed over at all: a package that
//! silently omitted an unexplained difference or an unnamed owner would let a
//! customer believe the connection was proven when it was not.

use chrono::{DateTime, Utc};
use serde::Serialize;

/// The six artifacts of final plan section 3 item 12.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Deliverable {
    SourceMapping,
    TestEvidence,
    ReconciliationReport,
    RunSop,
    AlertOwners,
    DataExit,
}

impl Deliverable {
    pub fn all() -> [Deliverable; 6] {
        [
            Deliverable::SourceMapping,
            Deliverable::TestEvidence,
            Deliverable::ReconciliationReport,
            Deliverable::RunSop,
            Deliverable::AlertOwners,
            Deliverable::DataExit,
        ]
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Deliverable::SourceMapping => "SOURCE_MAPPING",
            Deliverable::TestEvidence => "TEST_EVIDENCE",
            Deliverable::ReconciliationReport => "RECONCILIATION_REPORT",
            Deliverable::RunSop => "RUN_SOP",
            Deliverable::AlertOwners => "ALERT_OWNERS",
            Deliverable::DataExit => "DATA_EXIT",
        }
    }
}

/// One row of the source mapping: who answers for a dataset and which fields
/// the platform maps from it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SourceMappingEntry {
    pub source_system: String,
    pub dataset: String,
    pub master_system: String,
    pub business_owner: String,
    pub interface_owner: String,
    pub access_scope: String,
    pub quality_purpose: String,
    pub retention_requirement: String,
    pub risk_level: String,
    pub mapped_fields: Vec<String>,
    pub required_fields: Vec<String>,
    pub denominator: Option<String>,
    pub minimum_completeness_bps: Option<i64>,
    pub max_age_seconds: Option<i64>,
    pub history_from: Option<DateTime<Utc>>,
    pub history_to: Option<DateTime<Utc>>,
}

/// One recorded acceptance round: version, environment, sample and verdict.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct TestEvidenceEntry {
    pub gate: String,
    pub round_no: i64,
    pub version_text: String,
    pub environment: String,
    pub sample_ref: String,
    pub owner_name: String,
    pub passed: bool,
    pub evidence_count: i64,
}

/// One named explanation of a difference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ExplanationEntry {
    pub dimension: String,
    pub difference: i64,
    pub reason: String,
    pub named_owner: String,
}

/// One declared sync run and how it reconciled, in both dimensions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ReconciliationEntry {
    pub id: String,
    pub source_system: String,
    pub sync_run_id: String,
    pub run_kind: String,
    pub declared_record_count: i64,
    pub ingested_record_count: i64,
    pub difference: i64,
    pub declared_quantity: i64,
    pub ingested_quantity: i64,
    pub quantity_difference: i64,
    pub status: String,
    pub reconciled: bool,
    pub explanations: Vec<ExplanationEntry>,
}

/// The owners an alert about one source system has to reach.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct AlertOwnerEntry {
    pub source_system: String,
    pub risk_level: String,
    pub business_owner: String,
    pub interface_owner: String,
    pub reasons: Vec<String>,
}

/// An acceptance defect that is still open.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OpenDefect {
    pub gate: String,
    pub defect_ref: String,
    pub severity: String,
    pub owner_name: String,
    pub waived: bool,
}

/// The operating SOP the go-live sign-off approved.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RunSop {
    pub approved: bool,
    pub statement: Option<String>,
    pub approved_at: Option<DateTime<Utc>>,
}

/// How a tenant carries its records out of the platform.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DataExit {
    pub object_types: Vec<String>,
    pub human_only: bool,
    pub audited: bool,
}

/// Everything the platform holds that item 12 is decided from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryFacts {
    /// Every source system the platform holds data or declarations for.
    pub known_sources: Vec<String>,
    pub mappings: Vec<SourceMappingEntry>,
    pub evidence: Vec<TestEvidenceEntry>,
    pub open_defects: Vec<OpenDefect>,
    pub reconciliation: Vec<ReconciliationEntry>,
    /// The source systems whose feed is currently broken or unexplained.
    pub unhealthy_sources: Vec<String>,
    pub alert_owners: Vec<AlertOwnerEntry>,
    pub run_sop: RunSop,
    pub data_exit: DataExit,
}

/// Why a deliverable may not be handed over.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "code", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeliveryBlocker {
    SourceMappingMissing {
        source_system: String,
    },
    SourceMappingIncomplete {
        source_system: String,
        missing: Vec<String>,
    },
    TestEvidenceMissing {
        gate: String,
    },
    HighRiskDefectOpen {
        gate: String,
        defect_ref: String,
    },
    ReconciliationMissing {
        source_system: String,
    },
    ReconciliationUnexplained {
        source_system: String,
        sync_run_id: String,
        status: String,
    },
    RunSopNotApproved,
    AlertOwnerMissing {
        source_system: String,
    },
    DataExitIncomplete {
        missing: Vec<String>,
    },
}

impl DeliveryBlocker {
    pub fn code(&self) -> &'static str {
        match self {
            DeliveryBlocker::SourceMappingMissing { .. } => "DELIVERY_SOURCE_MAPPING_MISSING",
            DeliveryBlocker::SourceMappingIncomplete { .. } => "DELIVERY_SOURCE_MAPPING_INCOMPLETE",
            DeliveryBlocker::TestEvidenceMissing { .. } => "DELIVERY_TEST_EVIDENCE_MISSING",
            DeliveryBlocker::HighRiskDefectOpen { .. } => "DELIVERY_HIGH_RISK_DEFECT_OPEN",
            DeliveryBlocker::ReconciliationMissing { .. } => "DELIVERY_RECONCILIATION_MISSING",
            DeliveryBlocker::ReconciliationUnexplained { .. } => {
                "DELIVERY_RECONCILIATION_UNEXPLAINED"
            }
            DeliveryBlocker::RunSopNotApproved => "DELIVERY_RUN_SOP_NOT_APPROVED",
            DeliveryBlocker::AlertOwnerMissing { .. } => "DELIVERY_ALERT_OWNER_MISSING",
            DeliveryBlocker::DataExitIncomplete { .. } => "DELIVERY_DATA_EXIT_INCOMPLETE",
        }
    }

    /// The deliverable this blocker belongs to.
    pub fn deliverable(&self) -> Deliverable {
        match self {
            DeliveryBlocker::SourceMappingMissing { .. }
            | DeliveryBlocker::SourceMappingIncomplete { .. } => Deliverable::SourceMapping,
            DeliveryBlocker::TestEvidenceMissing { .. }
            | DeliveryBlocker::HighRiskDefectOpen { .. } => Deliverable::TestEvidence,
            DeliveryBlocker::ReconciliationMissing { .. }
            | DeliveryBlocker::ReconciliationUnexplained { .. } => {
                Deliverable::ReconciliationReport
            }
            DeliveryBlocker::RunSopNotApproved => Deliverable::RunSop,
            DeliveryBlocker::AlertOwnerMissing { .. } => Deliverable::AlertOwners,
            DeliveryBlocker::DataExitIncomplete { .. } => Deliverable::DataExit,
        }
    }

    pub fn message(&self) -> String {
        match self {
            DeliveryBlocker::SourceMappingMissing { source_system } => format!(
                "`{source_system}` delivers data but nobody is named for it in the source mapping"
            ),
            DeliveryBlocker::SourceMappingIncomplete {
                source_system,
                missing,
            } => format!(
                "the mapping of `{source_system}` is missing {}",
                missing.join(", ")
            ),
            DeliveryBlocker::TestEvidenceMissing { gate } => {
                format!("gate {gate} has no recorded test evidence")
            }
            DeliveryBlocker::HighRiskDefectOpen {
                gate,
                defect_ref,
            } => format!("high risk defect {defect_ref} of gate {gate} is still open"),
            DeliveryBlocker::ReconciliationMissing { source_system } => format!(
                "`{source_system}` has no declared sync run, so nothing was reconciled"
            ),
            DeliveryBlocker::ReconciliationUnexplained {
                source_system,
                sync_run_id,
                status,
            } => format!("run {sync_run_id} of `{source_system}` is {status}"),
            DeliveryBlocker::RunSopNotApproved => {
                "the operating SOP has not been approved at the go-live sign-off".to_string()
            }
            DeliveryBlocker::AlertOwnerMissing { source_system } => format!(
                "`{source_system}` needs an alert, but the platform cannot name who has to receive it"
            ),
            DeliveryBlocker::DataExitIncomplete { missing } => {
                format!("the data exit is missing {}", missing.join(", "))
            }
        }
    }
}

/// Whether one deliverable may be handed over.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliverableStatus {
    pub deliverable: Deliverable,
    pub present: bool,
}

/// The verdict on the whole package.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DeliveryAssessment {
    pub deliverables: Vec<DeliverableStatus>,
    pub blockers: Vec<DeliveryBlocker>,
    pub complete: bool,
}

fn normalized(values: &[String]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    for value in values {
        let trimmed = value.trim();
        if trimmed.is_empty() || seen.iter().any(|item| item == trimmed) {
            continue;
        }
        seen.push(trimmed.to_string());
    }
    seen
}

/// Decides what may be handed over.
///
/// A source that delivers data without a mapping row, a run whose difference
/// nobody explained, a gate without evidence, a high risk defect that is still
/// open — waived or not — an unapproved SOP, a broken feed nobody is named for
/// and a data exit that is not human-only and audited all block the package.
pub fn assess(facts: &DeliveryFacts) -> DeliveryAssessment {
    let mut blockers: Vec<DeliveryBlocker> = Vec::new();
    let known = normalized(&facts.known_sources);

    for source_system in &known {
        match facts
            .mappings
            .iter()
            .find(|entry| entry.source_system == *source_system)
        {
            None => blockers.push(DeliveryBlocker::SourceMappingMissing {
                source_system: source_system.clone(),
            }),
            Some(entry) => {
                let mut missing = Vec::new();
                if entry.business_owner.trim().is_empty() {
                    missing.push("BUSINESS_OWNER".to_string());
                }
                if entry.interface_owner.trim().is_empty() {
                    missing.push("INTERFACE_OWNER".to_string());
                }
                if entry.mapped_fields.is_empty() {
                    missing.push("MAPPED_FIELDS".to_string());
                }
                if !missing.is_empty() {
                    blockers.push(DeliveryBlocker::SourceMappingIncomplete {
                        source_system: source_system.clone(),
                        missing,
                    });
                }
            }
        }

        if !facts
            .reconciliation
            .iter()
            .any(|run| run.source_system == *source_system)
        {
            blockers.push(DeliveryBlocker::ReconciliationMissing {
                source_system: source_system.clone(),
            });
        }
    }

    for run in &facts.reconciliation {
        if !run.reconciled {
            blockers.push(DeliveryBlocker::ReconciliationUnexplained {
                source_system: run.source_system.clone(),
                sync_run_id: run.sync_run_id.clone(),
                status: run.status.clone(),
            });
        }
    }

    for gate in crate::acceptance::GateId::all() {
        let gate = gate.as_str();
        if !facts.evidence.iter().any(|round| round.gate == gate) {
            blockers.push(DeliveryBlocker::TestEvidenceMissing {
                gate: gate.to_string(),
            });
        }
    }

    // A high risk gap may never disappear through a commercial waiver, so a
    // waived high risk defect is reported exactly like an open one.
    for defect in &facts.open_defects {
        if defect.severity == "HIGH" {
            blockers.push(DeliveryBlocker::HighRiskDefectOpen {
                gate: defect.gate.clone(),
                defect_ref: defect.defect_ref.clone(),
            });
        }
    }

    if !facts.run_sop.approved {
        blockers.push(DeliveryBlocker::RunSopNotApproved);
    }

    for source_system in normalized(&facts.unhealthy_sources) {
        let named = facts.alert_owners.iter().any(|entry| {
            entry.source_system == source_system
                && !entry.business_owner.trim().is_empty()
                && !entry.interface_owner.trim().is_empty()
        });
        if !named {
            blockers.push(DeliveryBlocker::AlertOwnerMissing { source_system });
        }
    }

    let mut missing = Vec::new();
    if facts.data_exit.object_types.is_empty() {
        missing.push("OBJECT_TYPES".to_string());
    }
    if !facts.data_exit.human_only {
        missing.push("HUMAN_ONLY".to_string());
    }
    if !facts.data_exit.audited {
        missing.push("AUDITED".to_string());
    }
    if !missing.is_empty() {
        blockers.push(DeliveryBlocker::DataExitIncomplete { missing });
    }

    let deliverables = Deliverable::all()
        .into_iter()
        .map(|deliverable| DeliverableStatus {
            deliverable,
            present: !blockers
                .iter()
                .any(|blocker| blocker.deliverable() == deliverable),
        })
        .collect::<Vec<_>>();

    DeliveryAssessment {
        complete: blockers.is_empty(),
        deliverables,
        blockers,
    }
}
