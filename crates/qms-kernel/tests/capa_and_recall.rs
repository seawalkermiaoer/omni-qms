//! Kernel tests: CAPA effectiveness and recall quantity balance.
//!
//! Final plan sections 6 and 7: CAPA requires criteria, observation window,
//! evidence and reviewer; an ineffective result reopens. Recall quantities must
//! be mutually exclusive and balance:
//!   affected = inventory_held + recovered_pending_disposal + disposed
//!              + in_transit_controlled + unrecovered
//! and every difference needs a named explanation.

use chrono::{Duration, TimeZone, Utc};
use qms_kernel::capa::{
    apply_effectiveness, can_close, validate_plan, CapaError, CapaPlan, CapaState,
    EffectivenessInput, EffectivenessOutcome,
};
use qms_kernel::citation::RefType;
use qms_kernel::evidence::EvidenceRef;
use qms_kernel::recall::{
    allowed_transition, category_totals, check_balance, validate_lot_transition, Explanation,
    LotAllocation, QuantityCategory, RecallError,
};
use uuid::Uuid;

fn evidence() -> EvidenceRef {
    EvidenceRef {
        ref_type: RefType::EvidenceSnapshot,
        ref_id: Uuid::from_u128(11),
        version: "1".to_string(),
        payload_hash: None,
    }
}

fn window_start() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap()
}

fn plan() -> CapaPlan {
    CapaPlan {
        root_cause: "Cold chain excursion during transfer".to_string(),
        root_cause_evidence: vec![evidence()],
        criteria: "No further excursions in the observation window".to_string(),
        metric: "excursion_count".to_string(),
        observation_window_start: window_start(),
        observation_window_end: window_start() + Duration::days(30),
        owner_actor_id: Uuid::from_u128(100),
        reviewer_actor_id: Uuid::from_u128(200),
        due_date: window_start() + Duration::days(45),
    }
}

#[test]
fn complete_capa_plan_is_accepted() {
    validate_plan(&plan()).expect("valid plan");
}

#[test]
fn capa_plan_requires_criteria_metric_root_cause_evidence_and_reviewer() {
    let mut p = plan();
    p.criteria = String::new();
    assert!(matches!(validate_plan(&p), Err(CapaError::MissingCriteria)));

    let mut p = plan();
    p.metric = String::new();
    assert!(matches!(validate_plan(&p), Err(CapaError::MissingMetric)));

    let mut p = plan();
    p.root_cause = String::new();
    assert!(matches!(
        validate_plan(&p),
        Err(CapaError::MissingRootCause)
    ));

    let mut p = plan();
    p.root_cause_evidence = vec![];
    assert!(matches!(validate_plan(&p), Err(CapaError::MissingEvidence)));

    let mut p = plan();
    p.reviewer_actor_id = Uuid::nil();
    assert!(matches!(validate_plan(&p), Err(CapaError::MissingReviewer)));
}

#[test]
fn capa_observation_window_must_be_ordered() {
    let mut p = plan();
    p.observation_window_end = p.observation_window_start - Duration::days(1);
    assert!(matches!(
        validate_plan(&p),
        Err(CapaError::InvalidObservationWindow { .. })
    ));
}

#[test]
fn capa_reviewer_must_be_independent_of_the_owner() {
    let mut p = plan();
    p.reviewer_actor_id = p.owner_actor_id;
    assert!(matches!(
        validate_plan(&p),
        Err(CapaError::ReviewerEqualsOwner)
    ));
}

#[test]
fn effectiveness_review_before_the_window_ends_is_rejected() {
    let input = EffectivenessInput {
        outcome: EffectivenessOutcome::Effective,
        evidence: vec![evidence()],
        reviewer_actor_id: Uuid::from_u128(200),
        reviewed_at: window_start() + Duration::days(3),
        metric_result: "0 excursions".to_string(),
    };
    let err = apply_effectiveness(CapaState::EffectivenessReview, &plan(), &input)
        .expect_err("too early");
    assert!(
        matches!(err, CapaError::ReviewBeforeWindowEnd { .. }),
        "{err:?}"
    );
}

#[test]
fn effectiveness_requires_evidence() {
    let input = EffectivenessInput {
        outcome: EffectivenessOutcome::Effective,
        evidence: vec![],
        reviewer_actor_id: Uuid::from_u128(200),
        reviewed_at: window_start() + Duration::days(31),
        metric_result: "0 excursions".to_string(),
    };
    let err = apply_effectiveness(CapaState::EffectivenessReview, &plan(), &input)
        .expect_err("no evidence");
    assert!(
        matches!(err, CapaError::MissingEffectivenessEvidence),
        "{err:?}"
    );
}

#[test]
fn effective_result_marks_the_capa_effective() {
    let input = EffectivenessInput {
        outcome: EffectivenessOutcome::Effective,
        evidence: vec![evidence()],
        reviewer_actor_id: Uuid::from_u128(200),
        reviewed_at: window_start() + Duration::days(31),
        metric_result: "0 excursions".to_string(),
    };
    let result =
        apply_effectiveness(CapaState::EffectivenessReview, &plan(), &input).expect("effective");
    assert_eq!(result.resulting_state, CapaState::Effective);
    assert!(!result.reopen);
    assert!(!result.escalate);
}

#[test]
fn ineffective_result_reopens_and_escalates() {
    let input = EffectivenessInput {
        outcome: EffectivenessOutcome::Ineffective,
        evidence: vec![evidence()],
        reviewer_actor_id: Uuid::from_u128(200),
        reviewed_at: window_start() + Duration::days(31),
        metric_result: "2 excursions".to_string(),
    };
    let result =
        apply_effectiveness(CapaState::EffectivenessReview, &plan(), &input).expect("ineffective");
    assert_eq!(result.resulting_state, CapaState::Reopened);
    assert!(result.reopen);
    assert!(result.escalate);
}

#[test]
fn only_an_effective_capa_may_be_closed() {
    assert!(can_close(CapaState::Effective).is_ok());
    for state in [
        CapaState::Open,
        CapaState::InProgress,
        CapaState::EffectivenessReview,
        CapaState::Ineffective,
        CapaState::Reopened,
    ] {
        assert!(can_close(state).is_err(), "{state:?} must not close");
    }
}

// ------------------------------------------------------------------- recall

fn allocation(lot: &str, qty: i64, category: QuantityCategory) -> LotAllocation {
    LotAllocation {
        lot_ref: lot.to_string(),
        quantity: qty,
        unit: "kg".to_string(),
        category,
    }
}

#[test]
fn balanced_recall_quantities_are_accepted() {
    let allocations = vec![
        allocation("LOT-1", 100, QuantityCategory::InventoryHeld),
        allocation("LOT-2", 50, QuantityCategory::RecoveredPendingDisposal),
        allocation("LOT-3", 25, QuantityCategory::Disposed),
        allocation("LOT-4", 10, QuantityCategory::InTransitControlled),
        allocation("LOT-5", 15, QuantityCategory::Unrecovered),
    ];
    let balance = check_balance(200, "kg", &allocations, &[]).expect("balanced");
    assert_eq!(balance.difference, 0);
    assert_eq!(balance.categories[&QuantityCategory::InventoryHeld], 100);
    assert_eq!(balance.categories[&QuantityCategory::Unrecovered], 15);
}

#[test]
fn unbalanced_quantities_without_explanation_are_rejected() {
    let allocations = vec![allocation("LOT-1", 100, QuantityCategory::InventoryHeld)];
    let err = check_balance(200, "kg", &allocations, &[]).expect_err("unbalanced");
    assert!(
        matches!(
            err,
            RecallError::BalanceNotMet {
                difference: 100,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn unbalanced_quantities_with_named_explanations_are_accepted() {
    let allocations = vec![allocation("LOT-1", 100, QuantityCategory::InventoryHeld)];
    let explanations = vec![Explanation {
        difference: 100,
        reason: "Shipment manifest not yet reconciled with WMS".to_string(),
        named_owner: "warehouse-lead@example.test".to_string(),
    }];
    let balance = check_balance(200, "kg", &allocations, &explanations).expect("explained");
    assert_eq!(balance.difference, 100);
}

#[test]
fn explanations_must_sum_exactly_to_the_difference() {
    let allocations = vec![allocation("LOT-1", 100, QuantityCategory::InventoryHeld)];
    let explanations = vec![Explanation {
        difference: 40,
        reason: "partial".to_string(),
        named_owner: "owner".to_string(),
    }];
    let err = check_balance(200, "kg", &allocations, &explanations).expect_err("wrong sum");
    assert!(
        matches!(err, RecallError::ExplanationMismatch { .. }),
        "{err:?}"
    );
}

#[test]
fn explanations_require_reason_and_named_owner() {
    let allocations = vec![allocation("LOT-1", 100, QuantityCategory::InventoryHeld)];
    let explanations = vec![Explanation {
        difference: 100,
        reason: "  ".to_string(),
        named_owner: "owner".to_string(),
    }];
    assert!(matches!(
        check_balance(200, "kg", &allocations, &explanations),
        Err(RecallError::EmptyExplanationReason)
    ));

    let explanations = vec![Explanation {
        difference: 100,
        reason: "reason".to_string(),
        named_owner: String::new(),
    }];
    assert!(matches!(
        check_balance(200, "kg", &allocations, &explanations),
        Err(RecallError::EmptyExplanationOwner)
    ));
}

#[test]
fn categories_are_mutually_exclusive_per_lot() {
    let allocations = vec![
        allocation("LOT-1", 100, QuantityCategory::InventoryHeld),
        allocation("LOT-1", 100, QuantityCategory::Disposed),
    ];
    let err = check_balance(200, "kg", &allocations, &[]).expect_err("double counted lot");
    assert!(matches!(err, RecallError::DuplicateLot { .. }), "{err:?}");
}

#[test]
fn all_allocations_must_use_the_same_unit() {
    let allocations = vec![
        allocation("LOT-1", 100, QuantityCategory::InventoryHeld),
        LotAllocation {
            lot_ref: "LOT-2".to_string(),
            quantity: 100,
            unit: "g".to_string(),
            category: QuantityCategory::Disposed,
        },
    ];
    let err = check_balance(200, "kg", &allocations, &[]).expect_err("unit mismatch");
    assert!(matches!(err, RecallError::UnitMismatch { .. }), "{err:?}");
}

#[test]
fn negative_quantities_are_rejected() {
    let allocations = vec![allocation("LOT-1", -5, QuantityCategory::InventoryHeld)];
    let err = check_balance(-5, "kg", &allocations, &[]).expect_err("negative");
    assert!(
        matches!(err, RecallError::NegativeQuantity { .. }),
        "{err:?}"
    );
}

#[test]
fn empty_allocation_set_is_rejected() {
    let err = check_balance(0, "kg", &[], &[]).expect_err("empty");
    assert!(matches!(err, RecallError::EmptyAllocations), "{err:?}");
}

#[test]
fn moving_a_lot_between_categories_migrates_state_without_double_counting() {
    let existing = allocation("LOT-2", 50, QuantityCategory::RecoveredPendingDisposal);
    let proposed = allocation("LOT-2", 50, QuantityCategory::Disposed);
    let transition = validate_lot_transition(&existing, &proposed).expect("transition allowed");
    assert_eq!(transition.from, QuantityCategory::RecoveredPendingDisposal);
    assert_eq!(transition.to, QuantityCategory::Disposed);
    assert_eq!(transition.quantity, 50);

    // Quantity may not change while only the category migrates.
    let changed = allocation("LOT-2", 80, QuantityCategory::Disposed);
    assert!(matches!(
        validate_lot_transition(&existing, &changed),
        Err(RecallError::LotQuantityMismatch { .. })
    ));
}

#[test]
fn only_physically_meaningful_category_transitions_are_allowed() {
    assert!(allowed_transition(
        QuantityCategory::RecoveredPendingDisposal,
        QuantityCategory::Disposed
    ));
    assert!(allowed_transition(
        QuantityCategory::Unrecovered,
        QuantityCategory::RecoveredPendingDisposal
    ));
    assert!(allowed_transition(
        QuantityCategory::InTransitControlled,
        QuantityCategory::RecoveredPendingDisposal
    ));
    // Disposal is terminal; already disposed product cannot become unrecovered.
    assert!(!allowed_transition(
        QuantityCategory::Disposed,
        QuantityCategory::Unrecovered
    ));
    assert!(!allowed_transition(
        QuantityCategory::InventoryHeld,
        QuantityCategory::Unrecovered
    ));
}

#[test]
fn illegal_lot_transition_is_rejected() {
    let existing = allocation("LOT-3", 25, QuantityCategory::Disposed);
    let proposed = allocation("LOT-3", 25, QuantityCategory::Unrecovered);
    let err = validate_lot_transition(&existing, &proposed).expect_err("illegal");
    assert!(
        matches!(err, RecallError::IllegalCategoryTransition { .. }),
        "{err:?}"
    );
}

#[test]
fn category_totals_are_computed_from_allocations() {
    let allocations = vec![
        allocation("LOT-1", 10, QuantityCategory::InventoryHeld),
        allocation("LOT-2", 20, QuantityCategory::InventoryHeld),
        allocation("LOT-3", 5, QuantityCategory::Unrecovered),
    ];
    let totals = category_totals(&allocations).expect("totals");
    assert_eq!(totals[&QuantityCategory::InventoryHeld], 30);
    assert_eq!(totals[&QuantityCategory::Unrecovered], 5);
    assert_eq!(totals[&QuantityCategory::Disposed], 0);
}
