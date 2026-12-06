//! Final plan section 9: the five real-data acceptance gates.
//!
//! A gate may only be declared passed when its version, environment, sample,
//! expected and actual result, defects and responsible owner are all recorded.
//! A failure may never be silently marked green, a gate that failed once may
//! only close after a later verification round, a high-risk gap may never
//! disappear through a commercial waiver, and the go-live sign-off approves the
//! intended use, the applicable regulations, the validation scope, the operating
//! SOP, the failure escalation, the retention policy and the acceptance report.
//! Technical evidence never substitutes for that sign-off.

use serde::{Deserialize, Serialize};

/// The five gates of final plan section 9.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GateId {
    DataIngestion,
    QualityExecution,
    BusinessClosure,
    SecurityContinuity,
    GoLiveSignOff,
}

impl GateId {
    pub fn all() -> [GateId; 5] {
        [
            GateId::DataIngestion,
            GateId::QualityExecution,
            GateId::BusinessClosure,
            GateId::SecurityContinuity,
            GateId::GoLiveSignOff,
        ]
    }

    pub fn as_str(self) -> &'static str {
        match self {
            GateId::DataIngestion => "DATA_INGESTION",
            GateId::QualityExecution => "QUALITY_EXECUTION",
            GateId::BusinessClosure => "BUSINESS_CLOSURE",
            GateId::SecurityContinuity => "SECURITY_CONTINUITY",
            GateId::GoLiveSignOff => "GO_LIVE_SIGNOFF",
        }
    }

    pub fn parse(value: &str) -> Option<GateId> {
        match value {
            "DATA_INGESTION" => Some(GateId::DataIngestion),
            "QUALITY_EXECUTION" => Some(GateId::QualityExecution),
            "BUSINESS_CLOSURE" => Some(GateId::BusinessClosure),
            "SECURITY_CONTINUITY" => Some(GateId::SecurityContinuity),
            "GO_LIVE_SIGNOFF" => Some(GateId::GoLiveSignOff),
            _ => None,
        }
    }

    /// The gate number as the customer reads it.
    pub fn number(self) -> u8 {
        match self {
            GateId::DataIngestion => 1,
            GateId::QualityExecution => 2,
            GateId::BusinessClosure => 3,
            GateId::SecurityContinuity => 4,
            GateId::GoLiveSignOff => 5,
        }
    }

    /// What the customer authorized representative must approve in person.
    /// Only the go-live gate carries sign-off items.
    pub fn required_sign_off(self) -> &'static [SignOffItem] {
        match self {
            GateId::GoLiveSignOff => SignOffItem::all(),
            _ => &[],
        }
    }
}

/// One approval of the go-live sign-off.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SignOffItem {
    IntendedUse,
    ApplicableRegulations,
    ValidationScope,
    OperatingSop,
    FailureEscalation,
    RetentionPolicy,
    AcceptanceReport,
}

impl SignOffItem {
    pub fn all() -> &'static [SignOffItem] {
        &[
            SignOffItem::IntendedUse,
            SignOffItem::ApplicableRegulations,
            SignOffItem::ValidationScope,
            SignOffItem::OperatingSop,
            SignOffItem::FailureEscalation,
            SignOffItem::RetentionPolicy,
            SignOffItem::AcceptanceReport,
        ]
    }

    pub fn as_str(self) -> &'static str {
        match self {
            SignOffItem::IntendedUse => "INTENDED_USE",
            SignOffItem::ApplicableRegulations => "APPLICABLE_REGULATIONS",
            SignOffItem::ValidationScope => "VALIDATION_SCOPE",
            SignOffItem::OperatingSop => "OPERATING_SOP",
            SignOffItem::FailureEscalation => "FAILURE_ESCALATION",
            SignOffItem::RetentionPolicy => "RETENTION_POLICY",
            SignOffItem::AcceptanceReport => "ACCEPTANCE_REPORT",
        }
    }

    pub fn parse(value: &str) -> Option<SignOffItem> {
        match value {
            "INTENDED_USE" => Some(SignOffItem::IntendedUse),
            "APPLICABLE_REGULATIONS" => Some(SignOffItem::ApplicableRegulations),
            "VALIDATION_SCOPE" => Some(SignOffItem::ValidationScope),
            "OPERATING_SOP" => Some(SignOffItem::OperatingSop),
            "FAILURE_ESCALATION" => Some(SignOffItem::FailureEscalation),
            "RETENTION_POLICY" => Some(SignOffItem::RetentionPolicy),
            "ACCEPTANCE_REPORT" => Some(SignOffItem::AcceptanceReport),
            _ => None,
        }
    }
}

/// How serious a recorded gap is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DefectSeverity {
    Low,
    Medium,
    High,
}

impl DefectSeverity {
    pub fn as_str(self) -> &'static str {
        match self {
            DefectSeverity::Low => "LOW",
            DefectSeverity::Medium => "MEDIUM",
            DefectSeverity::High => "HIGH",
        }
    }

    pub fn parse(value: &str) -> Option<DefectSeverity> {
        match value {
            "LOW" => Some(DefectSeverity::Low),
            "MEDIUM" => Some(DefectSeverity::Medium),
            "HIGH" => Some(DefectSeverity::High),
            _ => None,
        }
    }
}

/// One measured item of a verification round.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub item: String,
    pub expected: String,
    pub actual: String,
    /// Required whenever the actual result differs from the expected one.
    #[serde(default)]
    pub explanation: Option<String>,
    /// Who owns the explanation of that difference.
    #[serde(default)]
    pub owner: Option<String>,
}

/// One gap found while verifying a gate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Defect {
    pub id: String,
    pub severity: DefectSeverity,
    pub description: String,
    pub owner: String,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default)]
    pub waived: bool,
}

/// One verification round of one gate.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateRecord {
    pub gate: GateId,
    pub version: String,
    pub environment: String,
    pub sample: String,
    pub owner: String,
    pub round: i64,
    pub evidence: Vec<Evidence>,
    #[serde(default)]
    pub defects: Vec<Defect>,
    #[serde(default)]
    pub sign_off: Vec<SignOffItem>,
}

/// Why a gate may not be declared passed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum GateBlocker {
    VersionMissing,
    EnvironmentMissing,
    SampleMissing,
    OwnerMissing,
    NoEvidence,
    ExpectedMissing { item: String },
    ActualMissing { item: String },
    DifferenceUnexplained { item: String },
    DefectOpen { id: String },
    HighRiskDefectOpen { id: String },
    SignOffMissing { item: SignOffItem },
    ReVerificationRequired { failed_round: i64 },
}

impl GateBlocker {
    pub fn code(&self) -> &'static str {
        match self {
            GateBlocker::VersionMissing => "ACCEPTANCE_VERSION_MISSING",
            GateBlocker::EnvironmentMissing => "ACCEPTANCE_ENVIRONMENT_MISSING",
            GateBlocker::SampleMissing => "ACCEPTANCE_SAMPLE_MISSING",
            GateBlocker::OwnerMissing => "ACCEPTANCE_OWNER_MISSING",
            GateBlocker::NoEvidence => "ACCEPTANCE_NO_EVIDENCE",
            GateBlocker::ExpectedMissing { .. } => "ACCEPTANCE_EXPECTED_MISSING",
            GateBlocker::ActualMissing { .. } => "ACCEPTANCE_ACTUAL_MISSING",
            GateBlocker::DifferenceUnexplained { .. } => "ACCEPTANCE_DIFFERENCE_UNEXPLAINED",
            GateBlocker::DefectOpen { .. } => "ACCEPTANCE_DEFECT_OPEN",
            GateBlocker::HighRiskDefectOpen { .. } => "ACCEPTANCE_HIGH_RISK_DEFECT_OPEN",
            GateBlocker::SignOffMissing { .. } => "ACCEPTANCE_SIGNOFF_MISSING",
            GateBlocker::ReVerificationRequired { .. } => "ACCEPTANCE_REVERIFICATION_REQUIRED",
        }
    }
}

/// The verdict of one gate round. `passed` is derived from the blockers, so a
/// failure can never be marked green from the outside.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GateVerdict {
    pub gate: GateId,
    pub round: i64,
    pub passed: bool,
    pub blockers: Vec<GateBlocker>,
}

/// Why a waiver was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WaiverError {
    HighRiskNotWaivable,
    ReasonRequired,
    ApproverRequired,
}

/// A commercial waiver may close a low risk gap, never a high risk one.
pub fn waive_defect(defect: &Defect, reason: &str, approver: &str) -> Result<Defect, WaiverError> {
    if defect.severity == DefectSeverity::High {
        return Err(WaiverError::HighRiskNotWaivable);
    }
    if reason.trim().is_empty() {
        return Err(WaiverError::ReasonRequired);
    }
    if approver.trim().is_empty() {
        return Err(WaiverError::ApproverRequired);
    }
    Ok(Defect {
        waived: true,
        ..defect.clone()
    })
}

/// The sign-off items a gate still needs. Only the go-live gate has any.
pub fn sign_off_blockers(record: &GateRecord) -> Vec<GateBlocker> {
    record
        .gate
        .required_sign_off()
        .iter()
        .filter(|item| !record.sign_off.contains(item))
        .map(|item| GateBlocker::SignOffMissing { item: *item })
        .collect()
}

/// Decide whether a gate round may be declared passed.
///
/// `last_failed_round` is the most recent round of this gate that failed; a
/// gate that failed once may only close in a strictly later round.
pub fn evaluate_gate(record: &GateRecord, last_failed_round: Option<i64>) -> GateVerdict {
    let mut blockers = Vec::new();

    if record.version.trim().is_empty() {
        blockers.push(GateBlocker::VersionMissing);
    }
    if record.environment.trim().is_empty() {
        blockers.push(GateBlocker::EnvironmentMissing);
    }
    if record.sample.trim().is_empty() {
        blockers.push(GateBlocker::SampleMissing);
    }
    if record.owner.trim().is_empty() {
        blockers.push(GateBlocker::OwnerMissing);
    }

    if record.evidence.is_empty() {
        blockers.push(GateBlocker::NoEvidence);
    }
    for evidence in &record.evidence {
        if evidence.expected.trim().is_empty() {
            blockers.push(GateBlocker::ExpectedMissing {
                item: evidence.item.clone(),
            });
        }
        if evidence.actual.trim().is_empty() {
            blockers.push(GateBlocker::ActualMissing {
                item: evidence.item.clone(),
            });
        }
        // A difference between the expected and the actual result must be
        // explained item by item, by a named owner.
        if !evidence.expected.trim().is_empty()
            && !evidence.actual.trim().is_empty()
            && evidence.expected != evidence.actual
            && (blank(&evidence.explanation) || blank(&evidence.owner))
        {
            blockers.push(GateBlocker::DifferenceUnexplained {
                item: evidence.item.clone(),
            });
        }
    }

    for defect in &record.defects {
        if defect.resolved {
            continue;
        }
        // A high risk gap blocks whatever a caller may have written into the
        // record, so a waiver can never be smuggled in through stored data.
        if defect.severity == DefectSeverity::High {
            blockers.push(GateBlocker::HighRiskDefectOpen {
                id: defect.id.clone(),
            });
        } else if !defect.waived {
            blockers.push(GateBlocker::DefectOpen {
                id: defect.id.clone(),
            });
        }
    }

    blockers.extend(sign_off_blockers(record));

    if let Some(failed_round) = last_failed_round {
        if record.round <= failed_round {
            blockers.push(GateBlocker::ReVerificationRequired { failed_round });
        }
    }

    GateVerdict {
        gate: record.gate,
        round: record.round,
        passed: blockers.is_empty(),
        blockers,
    }
}

fn blank(value: &Option<String>) -> bool {
    value
        .as_deref()
        .map(str::trim)
        .unwrap_or_default()
        .is_empty()
}

/// One value-baseline metric of final plan section 9.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BaselineMetric {
    pub name: String,
    #[serde(default)]
    pub numerator: Option<f64>,
    #[serde(default)]
    pub denominator: Option<f64>,
    #[serde(default)]
    pub observation_days: Option<i64>,
    #[serde(default)]
    pub baseline_rate: Option<f64>,
}

/// Why an improvement ratio may not be claimed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ClaimBlocker {
    DenominatorMissing,
    ObservationPeriodMissing,
    BaselineMissing,
}

/// The measured rate and its distance from the previously measured baseline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ImprovementClaim {
    pub current_rate: f64,
    pub baseline_rate: f64,
    pub delta: f64,
}

/// An improvement ratio may only be claimed with a denominator, an observation
/// period and a previously measured baseline.
pub fn claim_improvement(metric: &BaselineMetric) -> Result<ImprovementClaim, ClaimBlocker> {
    let denominator = metric.denominator.unwrap_or_default();
    if !denominator.is_finite() || denominator <= 0.0 {
        return Err(ClaimBlocker::DenominatorMissing);
    }
    match metric.observation_days {
        Some(days) if days > 0 => {}
        _ => return Err(ClaimBlocker::ObservationPeriodMissing),
    }
    let baseline_rate = match metric.baseline_rate {
        Some(rate) if rate.is_finite() => rate,
        _ => return Err(ClaimBlocker::BaselineMissing),
    };
    let current_rate = metric.numerator.unwrap_or_default() / denominator;
    Ok(ImprovementClaim {
        current_rate,
        baseline_rate,
        delta: current_rate - baseline_rate,
    })
}
