//! Final plan section 3 items 7 and 8, section 9 gate 1: sync run
//! reconciliation, named explanations and evidence freshness.

use chrono::{DateTime, Utc};
use qms_kernel::capa::CapaState;
use qms_kernel::closure::{assess_closure, CapaSummary, ClosureBlocker, ClosureInput};
use qms_kernel::responsibility::RiskLevel;
use qms_kernel::sync::{
    assess_freshness, parse_dimension, parse_run_kind, reconcile, validate_declaration,
    ExplanationDimension, FreshnessStatus, IngestedRun, ReconciliationStatus, RunKind,
    SourceSyncHealth, SyncDeclaration, SyncError, SyncExplanation,
};
use uuid::Uuid;

fn at(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("a valid timestamp")
        .with_timezone(&Utc)
}

/// A run declares both how many records and how much business quantity it was
/// supposed to deliver; the unit is the same for both.
fn declaration(count: i64) -> SyncDeclaration {
    SyncDeclaration {
        source_system: "LIMS".to_string(),
        sync_run_id: "SYNC-2026-12-06-01".to_string(),
        declared_record_count: count,
        declared_quantity: count * 10,
        unit: "cfu_per_25g".to_string(),
        window_start: at("2026-12-01T00:00:00Z"),
        window_end: at("2026-12-02T00:00:00Z"),
        run_kind: RunKind::Incremental,
        snapshot_boundary: None,
        covered_through: None,
    }
}

fn ingested(count: i64) -> IngestedRun {
    IngestedRun {
        record_count: count,
        units: vec!["cfu_per_25g".to_string()],
        out_of_window_records: 0,
        already_covered_records: 0,
        last_ingested_at: Some(at("2026-12-01T06:00:00Z")),
        quantity_total: count * 10,
        quantity_missing_records: 0,
    }
}

fn explanation(difference: i64) -> SyncExplanation {
    SyncExplanation {
        dimension: ExplanationDimension::RecordCount,
        difference,
        reason: "two samples were cancelled by the lab before analysis".to_string(),
        named_owner: "lims-data-owner@example.test".to_string(),
    }
}

fn quantity_explanation(difference: i64) -> SyncExplanation {
    SyncExplanation {
        dimension: ExplanationDimension::Quantity,
        difference,
        reason: "the cancelled samples carried 10 cfu each".to_string(),
        named_owner: "lims-data-owner@example.test".to_string(),
    }
}

#[test]
fn a_run_whose_counts_and_quantities_match_is_reconciled_without_explanations() {
    let result = reconcile(&declaration(120), &ingested(120), &[]).expect("a valid run");
    assert_eq!(result.difference, 0);
    assert_eq!(result.quantity_difference, 0);
    assert_eq!(result.status, ReconciliationStatus::Matched);
    assert!(result.is_reconciled());
}

#[test]
fn a_difference_is_never_reconciled_until_every_item_is_explained_by_name() {
    let result = reconcile(&declaration(120), &ingested(118), &[]).expect("a valid run");
    assert_eq!(result.difference, 2);
    assert_eq!(result.explained_difference, 0);
    assert_eq!(result.status, ReconciliationStatus::DifferenceUnexplained);
    assert!(!result.is_reconciled());

    let partial =
        reconcile(&declaration(120), &ingested(118), &[explanation(1)]).expect("a valid run");
    assert_eq!(partial.status, ReconciliationStatus::DifferenceUnexplained);
    assert!(!partial.is_reconciled());

    let complete = reconcile(
        &declaration(120),
        &ingested(118),
        &[explanation(1), explanation(1)],
    )
    .expect("a valid run");
    assert_eq!(complete.status, ReconciliationStatus::DifferenceUnexplained);
    assert!(!complete.is_reconciled());

    // The business quantity gap is a separate difference and needs its own
    // named explanation.
    let reconciled = reconcile(
        &declaration(120),
        &ingested(118),
        &[
            explanation(1),
            explanation(1),
            quantity_explanation(10),
            quantity_explanation(10),
        ],
    )
    .expect("a valid run");
    assert_eq!(reconciled.explained_quantity_difference, 20);
    assert_eq!(reconciled.status, ReconciliationStatus::Explained);
    assert!(reconciled.is_reconciled());
}

#[test]
fn a_quantity_gap_alone_keeps_the_run_unreconciled() {
    let mut run = ingested(120);
    run.quantity_total = 1_180;

    let result = reconcile(&declaration(120), &run, &[]).expect("a valid run");
    assert_eq!(result.difference, 0);
    assert_eq!(result.quantity_difference, 20);
    assert_eq!(result.status, ReconciliationStatus::DifferenceUnexplained);
    assert!(!result.is_reconciled());

    // An explanation for the record count does not cover the quantity, and a
    // dimension without a difference may not be explained at all.
    assert_eq!(
        reconcile(&declaration(120), &run, &[explanation(20)]),
        Err(SyncError::ExplanationWithoutDifference)
    );

    let explained =
        reconcile(&declaration(120), &run, &[quantity_explanation(20)]).expect("a valid run");
    assert_eq!(explained.status, ReconciliationStatus::Explained);
    assert!(explained.is_reconciled());
}

#[test]
fn a_declared_quantity_the_ingested_facts_cannot_prove_keeps_the_run_unreconciled() {
    let mut run = ingested(120);
    run.quantity_missing_records = 3;

    let result = reconcile(&declaration(120), &run, &[]).expect("a valid run");
    assert_eq!(result.quantity_missing_records, 3);
    assert_eq!(result.status, ReconciliationStatus::QuantityUnverifiable);
    assert!(!result.is_reconciled());
}

#[test]
fn an_explanation_without_a_reason_or_a_named_owner_is_refused() {
    let missing_reason = SyncExplanation {
        reason: "   ".to_string(),
        ..explanation(2)
    };
    assert_eq!(
        reconcile(&declaration(120), &ingested(118), &[missing_reason]),
        Err(SyncError::ExplanationReasonRequired)
    );

    let missing_owner = SyncExplanation {
        named_owner: String::new(),
        ..explanation(2)
    };
    assert_eq!(
        reconcile(&declaration(120), &ingested(118), &[missing_owner]),
        Err(SyncError::ExplanationOwnerRequired)
    );
}

#[test]
fn an_explanation_may_not_be_invented_for_a_run_that_has_no_difference() {
    assert_eq!(
        reconcile(&declaration(120), &ingested(120), &[explanation(2)]),
        Err(SyncError::ExplanationWithoutDifference)
    );
    assert_eq!(
        reconcile(
            &declaration(120),
            &ingested(120),
            &[quantity_explanation(20)]
        ),
        Err(SyncError::ExplanationWithoutDifference)
    );
}

#[test]
fn an_explanation_must_name_a_dimension_that_exists() {
    assert_eq!(
        parse_dimension("RECORD_COUNT"),
        Ok(ExplanationDimension::RecordCount)
    );
    assert_eq!(
        parse_dimension("QUANTITY"),
        Ok(ExplanationDimension::Quantity)
    );
    assert_eq!(
        parse_dimension("SOMETHING_ELSE"),
        Err(SyncError::ExplanationDimensionInvalid(
            "SOMETHING_ELSE".to_string()
        ))
    );
}

#[test]
fn a_unit_the_declaration_never_announced_keeps_the_run_unreconciled() {
    let mut run = ingested(120);
    run.units = vec!["cfu_per_25g".to_string(), "cfu_per_g".to_string()];
    let result = reconcile(&declaration(120), &run, &[]).expect("a valid run");
    assert_eq!(result.unit_mismatches, vec!["cfu_per_g".to_string()]);
    assert_eq!(result.status, ReconciliationStatus::UnitMismatch);
    assert!(!result.is_reconciled());
}

#[test]
fn a_fact_outside_the_declared_window_keeps_the_run_unreconciled() {
    let mut run = ingested(120);
    run.out_of_window_records = 3;
    let result = reconcile(&declaration(120), &run, &[]).expect("a valid run");
    assert_eq!(result.status, ReconciliationStatus::WindowMismatch);
    assert!(!result.is_reconciled());
}

#[test]
fn a_declaration_without_a_unit_or_with_an_inverted_window_is_refused() {
    let mut without_unit = declaration(10);
    without_unit.unit = String::new();
    assert_eq!(
        validate_declaration(&without_unit),
        Err(SyncError::UnitRequired)
    );

    let mut inverted = declaration(10);
    inverted.window_end = at("2026-11-30T00:00:00Z");
    assert_eq!(
        validate_declaration(&inverted),
        Err(SyncError::WindowInverted)
    );

    let mut negative = declaration(-1);
    negative.declared_record_count = -1;
    assert_eq!(
        validate_declaration(&negative),
        Err(SyncError::NegativeDeclaredCount)
    );

    let mut negative_quantity = declaration(10);
    negative_quantity.declared_quantity = -1;
    assert_eq!(
        validate_declaration(&negative_quantity),
        Err(SyncError::NegativeDeclaredQuantity)
    );
}

#[test]
fn a_historical_import_must_name_the_boundary_of_its_snapshot() {
    let mut import = declaration(120);
    import.run_kind = RunKind::HistoricalImport;
    assert_eq!(
        validate_declaration(&import),
        Err(SyncError::ImportBoundaryRequired)
    );

    import.snapshot_boundary = Some(at("2026-12-03T00:00:00Z"));
    assert_eq!(
        validate_declaration(&import),
        Err(SyncError::ImportBoundaryOutsideWindow)
    );

    import.snapshot_boundary = Some(at("2026-11-30T00:00:00Z"));
    assert_eq!(
        validate_declaration(&import),
        Err(SyncError::ImportBoundaryOutsideWindow)
    );

    import.snapshot_boundary = Some(at("2026-12-01T12:00:00Z"));
    assert_eq!(validate_declaration(&import), Ok(()));
    // The import is counted up to its snapshot boundary, not to the end of the
    // window the connector happened to use.
    assert_eq!(
        import.effective_window(),
        (at("2026-12-01T00:00:00Z"), at("2026-12-01T12:00:00Z"))
    );
    assert_eq!(import.checkpoint_boundary(), at("2026-12-01T12:00:00Z"));
}

#[test]
fn an_import_may_not_count_again_what_the_checkpoint_already_covers() {
    let mut import = declaration(120);
    import.run_kind = RunKind::HistoricalImport;
    import.covered_through = Some(at("2026-12-01T12:00:00Z"));

    import.snapshot_boundary = Some(at("2026-12-01T12:00:00Z"));
    assert_eq!(
        validate_declaration(&import),
        Err(SyncError::ImportBoundaryNotAdvancing)
    );

    import.snapshot_boundary = Some(at("2026-12-01T06:00:00Z"));
    assert_eq!(
        validate_declaration(&import),
        Err(SyncError::ImportBoundaryNotAdvancing)
    );

    import.snapshot_boundary = Some(at("2026-12-01T18:00:00Z"));
    assert_eq!(validate_declaration(&import), Ok(()));
    assert_eq!(
        import.effective_window(),
        (at("2026-12-01T12:00:00Z"), at("2026-12-01T18:00:00Z"))
    );
}

#[test]
fn a_run_may_not_leave_a_gap_after_the_checkpoint() {
    let mut run = declaration(120);
    run.covered_through = Some(at("2026-12-01T12:00:00Z"));
    run.window_start = at("2026-12-01T13:00:00Z");
    assert_eq!(validate_declaration(&run), Err(SyncError::WindowGap));

    // Starting before the checkpoint is how a run crosses the import window.
    run.window_start = at("2026-12-01T06:00:00Z");
    assert_eq!(validate_declaration(&run), Ok(()));
    assert_eq!(
        run.effective_window(),
        (at("2026-12-01T12:00:00Z"), at("2026-12-02T00:00:00Z"))
    );
}

#[test]
fn a_run_crossing_the_checkpoint_is_counted_from_the_checkpoint_onwards() {
    let mut run = declaration(120);
    run.covered_through = Some(at("2026-12-01T12:00:00Z"));
    run.window_start = at("2026-12-01T00:00:00Z");

    let result = reconcile(&run, &ingested(120), &[]).expect("a valid run");
    assert_eq!(result.effective_window_start, at("2026-12-01T12:00:00Z"));
    assert_eq!(result.effective_window_end, at("2026-12-02T00:00:00Z"));
    assert_eq!(result.status, ReconciliationStatus::Matched);
    // A reconciled incremental run advances the checkpoint to the end of the
    // window it actually covered.
    assert_eq!(run.checkpoint_boundary(), at("2026-12-02T00:00:00Z"));
}

#[test]
fn a_run_kind_has_to_be_one_the_platform_knows() {
    assert_eq!(parse_run_kind("INCREMENTAL"), Ok(RunKind::Incremental));
    assert_eq!(
        parse_run_kind("HISTORICAL_IMPORT"),
        Ok(RunKind::HistoricalImport)
    );
    assert_eq!(
        parse_run_kind("FULL_RELOAD"),
        Err(SyncError::RunKindInvalid("FULL_RELOAD".to_string()))
    );
}

#[test]
fn a_record_the_checkpoint_already_covers_is_reported_instead_of_counted_twice() {
    let mut run = ingested(120);
    run.already_covered_records = 2;

    let result = reconcile(&declaration(120), &run, &[]).expect("a valid run");
    assert_eq!(result.already_covered_records, 2);
    assert_eq!(result.difference, 0);
    assert_eq!(result.status, ReconciliationStatus::Matched);
}

#[test]
fn freshness_is_measured_against_the_agreed_maximum_age() {
    let as_of = at("2026-12-06T12:00:00Z");

    assert_eq!(assess_freshness(None, 3_600, as_of), FreshnessStatus::Never);
    assert_eq!(
        assess_freshness(Some(at("2026-12-06T11:30:00Z")), 3_600, as_of),
        FreshnessStatus::Fresh
    );
    // Exactly at the limit is still inside it.
    assert_eq!(
        assess_freshness(Some(at("2026-12-06T11:00:00Z")), 3_600, as_of),
        FreshnessStatus::Fresh
    );
    assert_eq!(
        assess_freshness(Some(at("2026-12-06T10:59:59Z")), 3_600, as_of),
        FreshnessStatus::Stale {
            age_seconds: 3_601,
            max_age_seconds: 3_600,
        }
    );
    assert!(FreshnessStatus::Never.blocks_high_risk());
    assert!(!FreshnessStatus::Fresh.blocks_high_risk());
}

fn closure_input(source_sync: Vec<SourceSyncHealth>) -> ClosureInput {
    ClosureInput {
        tests: Vec::new(),
        evidence: Vec::new(),
        containment: Vec::new(),
        capa: Some(CapaSummary {
            capa_id: Uuid::new_v4(),
            status: CapaState::Effective,
        }),
        effectiveness_reviewed: true,
        source_sync,
        as_of: at("2026-12-06T12:00:00Z"),
    }
}

#[test]
fn closing_an_event_is_blocked_while_a_source_run_is_unreconciled() {
    let health = SourceSyncHealth {
        source_system: "LIMS".to_string(),
        freshness: FreshnessStatus::Fresh,
        unreconciled_runs: vec!["SYNC-2026-12-06-01".to_string()],
        contract_risk: None,
        contract_gaps: Vec::new(),
    };
    let assessment = assess_closure(&closure_input(vec![health]));
    assert!(assessment
        .blockers
        .contains(&ClosureBlocker::SourceSyncUnreconciled {
            source_system: "LIMS".to_string(),
            sync_run_id: "SYNC-2026-12-06-01".to_string(),
        }));
    assert!(!assessment.is_clear());
}

#[test]
fn closing_an_event_is_blocked_when_a_source_feed_has_gone_silent() {
    let stale = assess_closure(&closure_input(vec![SourceSyncHealth {
        source_system: "WMS".to_string(),
        freshness: FreshnessStatus::Stale {
            age_seconds: 90_000,
            max_age_seconds: 3_600,
        },
        unreconciled_runs: Vec::new(),
        contract_risk: None,
        contract_gaps: Vec::new(),
    }]));
    assert!(stale
        .blockers
        .contains(&ClosureBlocker::SourceEvidenceStale {
            source_system: "WMS".to_string(),
            age_seconds: 90_000,
            max_age_seconds: 3_600,
        }));

    let never = assess_closure(&closure_input(vec![SourceSyncHealth {
        source_system: "MES".to_string(),
        freshness: FreshnessStatus::Never,
        unreconciled_runs: Vec::new(),
        contract_risk: None,
        contract_gaps: Vec::new(),
    }]));
    assert!(never.blockers.contains(&ClosureBlocker::SourceNeverSynced {
        source_system: "MES".to_string(),
    }));
}

#[test]
fn closing_an_event_is_clear_once_every_source_is_reconciled_and_fresh() {
    let assessment = assess_closure(&closure_input(vec![SourceSyncHealth {
        source_system: "LIMS".to_string(),
        freshness: FreshnessStatus::Fresh,
        unreconciled_runs: Vec::new(),
        contract_risk: None,
        contract_gaps: Vec::new(),
    }]));
    assert!(assessment.is_clear(), "{:?}", assessment.blockers);
}

#[test]
fn closing_an_event_is_blocked_while_a_high_risk_source_contract_has_gaps() {
    let assessment = assess_closure(&closure_input(vec![SourceSyncHealth {
        source_system: "LIMS".to_string(),
        freshness: FreshnessStatus::Fresh,
        unreconciled_runs: Vec::new(),
        contract_risk: Some(RiskLevel::High),
        contract_gaps: vec!["FIELD_ANOMALIES".to_string(), "UNMAPPED_FIELDS".to_string()],
    }]));

    assert!(assessment
        .blockers
        .contains(&ClosureBlocker::SourceContractNotReady {
            source_system: "LIMS".to_string(),
            gaps: vec!["FIELD_ANOMALIES".to_string(), "UNMAPPED_FIELDS".to_string()],
        }));
    assert!(!assessment.is_clear());
}

#[test]
fn a_low_risk_contract_gap_is_escalated_instead_of_blocking() {
    let assessment = assess_closure(&closure_input(vec![SourceSyncHealth {
        source_system: "WMS".to_string(),
        freshness: FreshnessStatus::Fresh,
        unreconciled_runs: Vec::new(),
        contract_risk: Some(RiskLevel::Low),
        contract_gaps: vec!["COMPLETENESS_BELOW_MINIMUM".to_string()],
    }]));

    assert!(assessment.is_clear(), "{:?}", assessment.blockers);
}
