//! Source sync reconciliation and evidence freshness.
//!
//! Final plan section 3 items 7 and 8 and section 9 gate 1: "the interface
//! returned 200" is not completeness. A source system declares what a sync run
//! was supposed to deliver, the platform counts what it actually ingested, and
//! every difference has to be explained item by item by a named owner. Freshness
//! is measured against a per-system maximum age, so a broken feed is visible
//! instead of silently ageing.

use chrono::{DateTime, Utc};

use crate::responsibility::RiskLevel;

/// Which of the two reconciled dimensions an explanation covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExplanationDimension {
    RecordCount,
    Quantity,
}

impl ExplanationDimension {
    pub fn as_str(self) -> &'static str {
        match self {
            ExplanationDimension::RecordCount => "RECORD_COUNT",
            ExplanationDimension::Quantity => "QUANTITY",
        }
    }
}

pub fn parse_dimension(raw: &str) -> Result<ExplanationDimension, SyncError> {
    match raw.trim() {
        "RECORD_COUNT" => Ok(ExplanationDimension::RecordCount),
        "QUANTITY" => Ok(ExplanationDimension::Quantity),
        other => Err(SyncError::ExplanationDimensionInvalid(other.to_string())),
    }
}

/// A named explanation for one difference, in the same shape the recall
/// quantity reconciliation uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncExplanation {
    pub dimension: ExplanationDimension,
    pub difference: i64,
    pub reason: String,
    pub named_owner: String,
}

/// Whether a run is the one-off historical import or an incremental feed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunKind {
    Incremental,
    HistoricalImport,
}

impl RunKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RunKind::Incremental => "INCREMENTAL",
            RunKind::HistoricalImport => "HISTORICAL_IMPORT",
        }
    }
}

pub fn parse_run_kind(raw: &str) -> Result<RunKind, SyncError> {
    match raw.trim() {
        "INCREMENTAL" => Ok(RunKind::Incremental),
        "HISTORICAL_IMPORT" => Ok(RunKind::HistoricalImport),
        other => Err(SyncError::RunKindInvalid(other.to_string())),
    }
}

/// What the source system says a run delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncDeclaration {
    pub source_system: String,
    pub sync_run_id: String,
    pub declared_record_count: i64,
    /// The business quantity the run was supposed to deliver, in `unit`.
    pub declared_quantity: i64,
    pub unit: String,
    pub window_start: DateTime<Utc>,
    pub window_end: DateTime<Utc>,
    pub run_kind: RunKind,
    /// Where the snapshot of a historical import ends; required for an import.
    pub snapshot_boundary: Option<DateTime<Utc>>,
    /// The checkpoint in force when the run was declared: everything at or
    /// before it was already counted by an earlier reconciled run.
    pub covered_through: Option<DateTime<Utc>>,
}

impl SyncDeclaration {
    /// The window the run is actually counted against.
    ///
    /// Nothing at or before the checkpoint was already counted, so a run that
    /// crosses the import window neither loses a record nor counts one twice.
    pub fn effective_window(&self) -> (DateTime<Utc>, DateTime<Utc>) {
        let start = self
            .covered_through
            .map_or(self.window_start, |covered| covered.max(self.window_start));
        let end = match self.run_kind {
            RunKind::HistoricalImport => self.snapshot_boundary.unwrap_or(self.window_end),
            RunKind::Incremental => self.window_end,
        };
        (start, end)
    }

    /// The instant a reconciled run advances the source checkpoint to.
    pub fn checkpoint_boundary(&self) -> DateTime<Utc> {
        self.effective_window().1
    }
}

/// What the platform actually ingested for that run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IngestedRun {
    pub record_count: i64,
    pub units: Vec<String>,
    pub out_of_window_records: i64,
    /// Records of the run that fall in a range an earlier reconciled run already
    /// covered: they are kept as evidence and never counted a second time.
    pub already_covered_records: i64,
    pub last_ingested_at: Option<DateTime<Utc>>,
    /// The business quantity of the ingested facts, in the declared unit.
    pub quantity_total: i64,
    /// Records of the run that carry no business quantity at all.
    pub quantity_missing_records: i64,
}

/// Why a declaration or an explanation was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncError {
    SourceSystemRequired,
    SyncRunIdRequired,
    NegativeDeclaredCount,
    NegativeDeclaredQuantity,
    UnitRequired,
    WindowInverted,
    WindowGap,
    RunKindInvalid(String),
    ImportBoundaryRequired,
    ImportBoundaryOutsideWindow,
    ImportBoundaryNotAdvancing,
    ExplanationWithoutDifference,
    ExplanationReasonRequired,
    ExplanationOwnerRequired,
    ExplanationDimensionInvalid(String),
}

impl SyncError {
    pub fn code(&self) -> &'static str {
        match self {
            SyncError::SourceSystemRequired => "SYNC_RUN_SOURCE_SYSTEM_REQUIRED",
            SyncError::SyncRunIdRequired => "SYNC_RUN_ID_REQUIRED",
            SyncError::NegativeDeclaredCount => "SYNC_RUN_DECLARED_COUNT_INVALID",
            SyncError::NegativeDeclaredQuantity => "SYNC_RUN_DECLARED_QUANTITY_INVALID",
            SyncError::UnitRequired => "SYNC_RUN_UNIT_REQUIRED",
            SyncError::WindowInverted => "SYNC_RUN_WINDOW_INVERTED",
            SyncError::WindowGap => "SYNC_RUN_WINDOW_GAP",
            SyncError::RunKindInvalid(_) => "SYNC_RUN_KIND_INVALID",
            SyncError::ImportBoundaryRequired => "SYNC_IMPORT_BOUNDARY_REQUIRED",
            SyncError::ImportBoundaryOutsideWindow => "SYNC_IMPORT_BOUNDARY_OUTSIDE_WINDOW",
            SyncError::ImportBoundaryNotAdvancing => "SYNC_IMPORT_BOUNDARY_NOT_ADVANCING",
            SyncError::ExplanationWithoutDifference => "SYNC_EXPLANATION_WITHOUT_DIFFERENCE",
            SyncError::ExplanationReasonRequired => "SYNC_EXPLANATION_REASON_REQUIRED",
            SyncError::ExplanationOwnerRequired => "SYNC_EXPLANATION_OWNER_REQUIRED",
            SyncError::ExplanationDimensionInvalid(_) => "SYNC_EXPLANATION_DIMENSION_INVALID",
        }
    }

    pub fn message(&self) -> String {
        match self {
            SyncError::SourceSystemRequired => "a sync run needs a source system".to_string(),
            SyncError::SyncRunIdRequired => "a sync run needs a sync run id".to_string(),
            SyncError::NegativeDeclaredCount => {
                "the declared record count may not be negative".to_string()
            }
            SyncError::NegativeDeclaredQuantity => {
                "the declared business quantity may not be negative".to_string()
            }
            SyncError::UnitRequired => "a sync run needs the unit its records carry".to_string(),
            SyncError::WindowInverted => "the sync window ends before it starts".to_string(),
            SyncError::WindowGap => {
                "the sync window starts after the checkpoint, so records in between would be lost"
                    .to_string()
            }
            SyncError::RunKindInvalid(raw) => {
                format!("`{raw}` is not a sync run kind; use INCREMENTAL or HISTORICAL_IMPORT")
            }
            SyncError::ImportBoundaryRequired => {
                "a historical import has to name the boundary of its snapshot".to_string()
            }
            SyncError::ImportBoundaryOutsideWindow => {
                "the snapshot boundary has to fall inside the declared window".to_string()
            }
            SyncError::ImportBoundaryNotAdvancing => {
                "the snapshot boundary would count again what the checkpoint already covers"
                    .to_string()
            }
            SyncError::ExplanationWithoutDifference => {
                "an explanation may only be recorded for a difference".to_string()
            }
            SyncError::ExplanationReasonRequired => "an explanation needs a reason".to_string(),
            SyncError::ExplanationOwnerRequired => "an explanation needs a named owner".to_string(),
            SyncError::ExplanationDimensionInvalid(raw) => {
                format!("`{raw}` is not a reconciliation dimension; use RECORD_COUNT or QUANTITY")
            }
        }
    }
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for SyncError {}

/// The verdict on one sync run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReconciliationStatus {
    Matched,
    Explained,
    DifferenceUnexplained,
    UnitMismatch,
    WindowMismatch,
    QuantityUnverifiable,
}

impl ReconciliationStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ReconciliationStatus::Matched => "MATCHED",
            ReconciliationStatus::Explained => "EXPLAINED",
            ReconciliationStatus::DifferenceUnexplained => "DIFFERENCE_UNEXPLAINED",
            ReconciliationStatus::UnitMismatch => "UNIT_MISMATCH",
            ReconciliationStatus::WindowMismatch => "WINDOW_MISMATCH",
            ReconciliationStatus::QuantityUnverifiable => "QUANTITY_UNVERIFIABLE",
        }
    }
}

/// The reconciliation of one declared run against what was ingested.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reconciliation {
    pub declared_record_count: i64,
    pub ingested_record_count: i64,
    /// Declared minus ingested: positive means records are missing.
    pub difference: i64,
    pub explained_difference: i64,
    pub declared_quantity: i64,
    pub ingested_quantity: i64,
    /// Declared minus ingested: positive means quantity is missing.
    pub quantity_difference: i64,
    pub explained_quantity_difference: i64,
    pub quantity_missing_records: i64,
    pub unit_mismatches: Vec<String>,
    pub out_of_window_records: i64,
    pub already_covered_records: i64,
    /// The window the run was counted against, after the checkpoint and, for an
    /// import, the snapshot boundary were applied.
    pub effective_window_start: DateTime<Utc>,
    pub effective_window_end: DateTime<Utc>,
    pub status: ReconciliationStatus,
}

impl Reconciliation {
    /// Whether the run may be treated as complete.
    pub fn is_reconciled(&self) -> bool {
        matches!(
            self.status,
            ReconciliationStatus::Matched | ReconciliationStatus::Explained
        )
    }
}

pub fn validate_declaration(declaration: &SyncDeclaration) -> Result<(), SyncError> {
    if declaration.source_system.trim().is_empty() {
        return Err(SyncError::SourceSystemRequired);
    }
    if declaration.sync_run_id.trim().is_empty() {
        return Err(SyncError::SyncRunIdRequired);
    }
    if declaration.declared_record_count < 0 {
        return Err(SyncError::NegativeDeclaredCount);
    }
    if declaration.declared_quantity < 0 {
        return Err(SyncError::NegativeDeclaredQuantity);
    }
    if declaration.unit.trim().is_empty() {
        return Err(SyncError::UnitRequired);
    }
    if declaration.window_end < declaration.window_start {
        return Err(SyncError::WindowInverted);
    }
    if declaration.run_kind == RunKind::HistoricalImport {
        let boundary = declaration
            .snapshot_boundary
            .ok_or(SyncError::ImportBoundaryRequired)?;
        if boundary < declaration.window_start || boundary > declaration.window_end {
            return Err(SyncError::ImportBoundaryOutsideWindow);
        }
        if declaration
            .covered_through
            .is_some_and(|covered| boundary <= covered)
        {
            return Err(SyncError::ImportBoundaryNotAdvancing);
        }
    }
    // A run that starts after the checkpoint would leave the time in between
    // uncovered: the platform would silently lose records.
    if declaration
        .covered_through
        .is_some_and(|covered| declaration.window_start > covered)
    {
        return Err(SyncError::WindowGap);
    }
    Ok(())
}

pub fn validate_explanation(explanation: &SyncExplanation) -> Result<(), SyncError> {
    if explanation.difference == 0 {
        return Err(SyncError::ExplanationWithoutDifference);
    }
    if explanation.reason.trim().is_empty() {
        return Err(SyncError::ExplanationReasonRequired);
    }
    if explanation.named_owner.trim().is_empty() {
        return Err(SyncError::ExplanationOwnerRequired);
    }
    Ok(())
}

/// Reconciles one declared run against what was ingested.
///
/// A run is only complete when the record counts and the business quantity both
/// match, or when every difference in both dimensions is explained by a named
/// owner. A unit the declaration did not announce, a fact outside the declared
/// window and a declared quantity the ingested facts cannot prove all keep the
/// run unreconciled: they mean the platform cannot claim to hold the same facts
/// the source system meant to send.
pub fn reconcile(
    declaration: &SyncDeclaration,
    ingested: &IngestedRun,
    explanations: &[SyncExplanation],
) -> Result<Reconciliation, SyncError> {
    validate_declaration(declaration)?;
    for explanation in explanations {
        validate_explanation(explanation)?;
    }

    let difference = declaration.declared_record_count - ingested.record_count;
    let quantity_difference = declaration.declared_quantity - ingested.quantity_total;

    let explained_difference: i64 = explanations
        .iter()
        .filter(|item| item.dimension == ExplanationDimension::RecordCount)
        .map(|item| item.difference)
        .sum();
    let explained_quantity_difference: i64 = explanations
        .iter()
        .filter(|item| item.dimension == ExplanationDimension::Quantity)
        .map(|item| item.difference)
        .sum();

    // An explanation may only exist for a dimension that actually differs.
    for explanation in explanations {
        let dimension_difference = match explanation.dimension {
            ExplanationDimension::RecordCount => difference,
            ExplanationDimension::Quantity => quantity_difference,
        };
        if dimension_difference == 0 {
            return Err(SyncError::ExplanationWithoutDifference);
        }
    }

    let mut unit_mismatches: Vec<String> = ingested
        .units
        .iter()
        .filter(|unit| unit.as_str() != declaration.unit)
        .cloned()
        .collect();
    unit_mismatches.sort();
    unit_mismatches.dedup();

    let status = if !unit_mismatches.is_empty() {
        ReconciliationStatus::UnitMismatch
    } else if ingested.out_of_window_records > 0 {
        ReconciliationStatus::WindowMismatch
    } else if declaration.declared_quantity > 0 && ingested.quantity_missing_records > 0 {
        ReconciliationStatus::QuantityUnverifiable
    } else if difference == 0 && quantity_difference == 0 {
        ReconciliationStatus::Matched
    } else if explained_difference == difference
        && explained_quantity_difference == quantity_difference
    {
        ReconciliationStatus::Explained
    } else {
        ReconciliationStatus::DifferenceUnexplained
    };

    Ok(Reconciliation {
        declared_record_count: declaration.declared_record_count,
        ingested_record_count: ingested.record_count,
        difference,
        explained_difference,
        declared_quantity: declaration.declared_quantity,
        ingested_quantity: ingested.quantity_total,
        quantity_difference,
        explained_quantity_difference,
        quantity_missing_records: ingested.quantity_missing_records,
        unit_mismatches,
        out_of_window_records: ingested.out_of_window_records,
        already_covered_records: ingested.already_covered_records,
        effective_window_start: declaration.effective_window().0,
        effective_window_end: declaration.effective_window().1,
        status,
    })
}

/// How current the evidence of one source system is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreshnessStatus {
    Never,
    Fresh,
    Stale {
        age_seconds: i64,
        max_age_seconds: i64,
    },
}

impl FreshnessStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            FreshnessStatus::Never => "NEVER",
            FreshnessStatus::Fresh => "FRESH",
            FreshnessStatus::Stale { .. } => "STALE",
        }
    }

    pub fn blocks_high_risk(self) -> bool {
        !matches!(self, FreshnessStatus::Fresh)
    }
}

/// Measures the age of the newest ingested fact against the agreed maximum.
pub fn assess_freshness(
    last_ingested_at: Option<DateTime<Utc>>,
    max_age_seconds: i64,
    as_of: DateTime<Utc>,
) -> FreshnessStatus {
    let Some(last_ingested_at) = last_ingested_at else {
        return FreshnessStatus::Never;
    };
    let age_seconds = (as_of - last_ingested_at).num_seconds();
    if age_seconds > max_age_seconds {
        FreshnessStatus::Stale {
            age_seconds,
            max_age_seconds,
        }
    } else {
        FreshnessStatus::Fresh
    }
}

/// The sync health of one source system an event depends on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceSyncHealth {
    pub source_system: String,
    pub freshness: FreshnessStatus,
    pub unreconciled_runs: Vec<String>,
    /// The risk level of the agreed data contract, when one is agreed.
    pub contract_risk: Option<RiskLevel>,
    /// The gap codes of the agreed data contract; empty when the contract is
    /// ready or no contract is agreed for this system.
    pub contract_gaps: Vec<String>,
}
