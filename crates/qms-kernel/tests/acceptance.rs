//! Final plan section 9: the five real-data acceptance gates.
//!
//! Every gate records version, environment, sample, expected and actual result,
//! defects and the responsible owner. A failure may never be silently marked
//! green, a gate only closes after a re-verification, a high-risk gap may never
//! disappear through a commercial waiver, and the go-live sign-off approves the
//! intended use, the applicable regulations, the validation scope, the operating
//! SOP, the failure escalation, the retention policy and the acceptance report.
//! Technical evidence never substitutes for that sign-off.

use qms_kernel::acceptance::{
    claim_improvement, evaluate_gate, sign_off_blockers, waive_defect, BaselineMetric,
    ClaimBlocker, Defect, DefectSeverity, Evidence, GateBlocker, GateId, GateRecord, SignOffItem,
    WaiverError,
};

fn evidence(item: &str, expected: &str, actual: &str) -> Evidence {
    Evidence {
        item: item.to_string(),
        expected: expected.to_string(),
        actual: actual.to_string(),
        explanation: None,
        owner: None,
    }
}

fn defect(id: &str, severity: DefectSeverity) -> Defect {
    Defect {
        id: id.to_string(),
        severity,
        description: format!("defect {id}"),
        owner: "owner-1".to_string(),
        resolved: false,
        waived: false,
    }
}

fn record(gate: GateId) -> GateRecord {
    GateRecord {
        gate,
        version: "1.0.0".to_string(),
        environment: "tenant-a pilot".to_string(),
        sample: "batch 2026-11-01".to_string(),
        owner: "fde-1".to_string(),
        round: 1,
        evidence: vec![evidence("真实批次全链路", "100%", "100%")],
        defects: Vec::new(),
        sign_off: Vec::new(),
    }
}

fn blocker_codes(blockers: &[GateBlocker]) -> Vec<&'static str> {
    blockers.iter().map(GateBlocker::code).collect()
}

#[test]
fn a_gate_without_version_environment_sample_or_owner_never_passes() {
    let mut blank = record(GateId::DataIngestion);
    blank.version = " ".to_string();
    blank.environment = String::new();
    blank.sample = String::new();
    blank.owner = String::new();

    let verdict = evaluate_gate(&blank, None);
    assert!(!verdict.passed);
    assert_eq!(
        blocker_codes(&verdict.blockers),
        vec![
            "ACCEPTANCE_VERSION_MISSING",
            "ACCEPTANCE_ENVIRONMENT_MISSING",
            "ACCEPTANCE_SAMPLE_MISSING",
            "ACCEPTANCE_OWNER_MISSING",
        ]
    );
}

#[test]
fn a_gate_without_evidence_never_passes() {
    let mut empty = record(GateId::QualityExecution);
    empty.evidence.clear();

    let verdict = evaluate_gate(&empty, None);
    assert!(!verdict.passed);
    assert_eq!(
        blocker_codes(&verdict.blockers),
        vec!["ACCEPTANCE_NO_EVIDENCE"]
    );
}

#[test]
fn an_expected_or_actual_result_that_was_not_recorded_blocks_the_gate() {
    let mut missing = record(GateId::DataIngestion);
    missing.evidence = vec![evidence("同步时效", "", "")];

    let verdict = evaluate_gate(&missing, None);
    assert!(!verdict.passed);
    assert_eq!(
        blocker_codes(&verdict.blockers),
        vec!["ACCEPTANCE_EXPECTED_MISSING", "ACCEPTANCE_ACTUAL_MISSING"]
    );
}

#[test]
fn a_difference_between_expected_and_actual_must_be_explained_with_an_owner() {
    let mut difference = record(GateId::DataIngestion);
    difference.evidence = vec![evidence("记录数与业务数量", "1200", "1187")];

    let verdict = evaluate_gate(&difference, None);
    assert!(
        !verdict.passed,
        "an unexplained difference may never be green"
    );
    assert_eq!(
        blocker_codes(&verdict.blockers),
        vec!["ACCEPTANCE_DIFFERENCE_UNEXPLAINED"]
    );

    // Explained item by item, with the person who owns the explanation.
    let mut explained = difference.clone();
    explained.evidence[0].explanation = Some("13 条来自尚未同步的二号仓".to_string());
    explained.evidence[0].owner = Some("source-owner-1".to_string());
    assert!(evaluate_gate(&explained, None).passed);

    // An explanation without an owner is not an explanation.
    let mut ownerless = difference.clone();
    ownerless.evidence[0].explanation = Some("13 条来自尚未同步的二号仓".to_string());
    assert_eq!(
        blocker_codes(&evaluate_gate(&ownerless, None).blockers),
        vec!["ACCEPTANCE_DIFFERENCE_UNEXPLAINED"]
    );
}

#[test]
fn an_open_defect_blocks_the_gate_and_a_resolved_one_does_not() {
    let mut with_defect = record(GateId::BusinessClosure);
    with_defect.defects = vec![defect("D-1", DefectSeverity::Medium)];

    let verdict = evaluate_gate(&with_defect, None);
    assert!(!verdict.passed);
    assert_eq!(
        blocker_codes(&verdict.blockers),
        vec!["ACCEPTANCE_DEFECT_OPEN"]
    );

    with_defect.defects[0].resolved = true;
    assert!(evaluate_gate(&with_defect, None).passed);
}

#[test]
fn a_high_risk_gap_may_never_disappear_through_a_commercial_waiver() {
    let high = defect("D-9", DefectSeverity::High);
    let refused = waive_defect(&high, "客户接受", "commercial-1");
    assert_eq!(refused, Err(WaiverError::HighRiskNotWaivable));

    let low = defect("D-2", DefectSeverity::Low);
    let waived =
        waive_defect(&low, "客户接受", "commercial-1").expect("a low risk gap may be waived");
    assert!(waived.waived);

    let mut record = record(GateId::SecurityContinuity);
    record.defects = vec![waived];
    assert!(
        evaluate_gate(&record, None).passed,
        "a waived low risk gap no longer blocks the gate"
    );

    // Defence in depth: a high risk gap that was waived in the data still blocks.
    let mut smuggled = record.clone();
    smuggled.defects = vec![Defect {
        waived: true,
        ..defect("D-3", DefectSeverity::High)
    }];
    let verdict = evaluate_gate(&smuggled, None);
    assert!(!verdict.passed);
    assert_eq!(
        blocker_codes(&verdict.blockers),
        vec!["ACCEPTANCE_HIGH_RISK_DEFECT_OPEN"]
    );
}

#[test]
fn a_waiver_needs_a_reason_and_an_approver() {
    let low = defect("D-2", DefectSeverity::Low);
    assert_eq!(
        waive_defect(&low, "  ", "commercial-1"),
        Err(WaiverError::ReasonRequired)
    );
    assert_eq!(
        waive_defect(&low, "客户接受", ""),
        Err(WaiverError::ApproverRequired)
    );
}

#[test]
fn a_failed_gate_may_only_close_after_a_later_verification_round() {
    let mut second_round = record(GateId::QualityExecution);
    second_round.round = 2;

    // The gate failed in round 1, so round 1 may not close it and neither may
    // the same round again.
    let mut same_round = record(GateId::QualityExecution);
    same_round.round = 1;
    let verdict = evaluate_gate(&same_round, Some(1));
    assert!(!verdict.passed);
    assert_eq!(
        blocker_codes(&verdict.blockers),
        vec!["ACCEPTANCE_REVERIFICATION_REQUIRED"]
    );

    assert!(
        evaluate_gate(&second_round, Some(1)).passed,
        "a later round with a clean record closes the gate"
    );
}

#[test]
fn the_go_live_sign_off_needs_all_seven_approvals_and_technical_evidence_never_substitutes() {
    assert_eq!(GateId::GoLiveSignOff.number(), 5);
    let required = GateId::GoLiveSignOff.required_sign_off();
    assert_eq!(required.len(), 7);
    for item in [
        SignOffItem::IntendedUse,
        SignOffItem::ApplicableRegulations,
        SignOffItem::ValidationScope,
        SignOffItem::OperatingSop,
        SignOffItem::FailureEscalation,
        SignOffItem::RetentionPolicy,
        SignOffItem::AcceptanceReport,
    ] {
        assert!(required.contains(&item), "{item:?} must be approved");
    }

    // Full technical evidence and no sign-off is still not a pass.
    let mut technical = record(GateId::GoLiveSignOff);
    technical.evidence = vec![
        evidence("A 数据接入", "通过", "通过"),
        evidence("B 质量执行", "通过", "通过"),
        evidence("C 业务闭环", "通过", "通过"),
        evidence("D 安全连续性", "通过", "通过"),
    ];
    let verdict = evaluate_gate(&technical, None);
    assert!(!verdict.passed);
    assert_eq!(verdict.blockers.len(), 7);
    assert!(verdict
        .blockers
        .iter()
        .all(|blocker| blocker.code() == "ACCEPTANCE_SIGNOFF_MISSING"));

    let mut signed = technical.clone();
    signed.sign_off = SignOffItem::all().to_vec();
    assert!(evaluate_gate(&signed, None).passed);
    assert!(sign_off_blockers(&signed).is_empty());

    // The other four gates never require a sign-off item.
    assert!(sign_off_blockers(&record(GateId::DataIngestion)).is_empty());
}

#[test]
fn the_five_gates_are_numbered_and_named() {
    let all = GateId::all();
    assert_eq!(all.len(), 5);
    for (index, gate) in all.iter().enumerate() {
        assert_eq!(gate.number() as usize, index + 1);
        assert_eq!(GateId::parse(gate.as_str()), Some(*gate));
    }
    assert_eq!(GateId::parse("NOT_A_GATE"), None);
    assert_eq!(
        GateId::DataIngestion.as_str(),
        "DATA_INGESTION",
        "the gate names are stable machine identifiers"
    );
}

#[test]
fn an_improvement_ratio_is_never_claimed_without_a_denominator_and_an_observation_period() {
    let complete = BaselineMetric {
        name: "来源完整率".to_string(),
        numerator: Some(950.0),
        denominator: Some(1000.0),
        observation_days: Some(30),
        baseline_rate: Some(0.90),
    };
    let claim = claim_improvement(&complete).expect("a measured baseline may be claimed");
    assert!((claim.current_rate - 0.95).abs() < 1e-9);
    assert!((claim.delta - 0.05).abs() < 1e-9);

    let no_denominator = BaselineMetric {
        denominator: None,
        ..complete.clone()
    };
    assert_eq!(
        claim_improvement(&no_denominator),
        Err(ClaimBlocker::DenominatorMissing)
    );

    let zero_denominator = BaselineMetric {
        denominator: Some(0.0),
        ..complete.clone()
    };
    assert_eq!(
        claim_improvement(&zero_denominator),
        Err(ClaimBlocker::DenominatorMissing)
    );

    let no_period = BaselineMetric {
        observation_days: None,
        ..complete.clone()
    };
    assert_eq!(
        claim_improvement(&no_period),
        Err(ClaimBlocker::ObservationPeriodMissing)
    );

    let no_baseline = BaselineMetric {
        baseline_rate: None,
        ..complete.clone()
    };
    assert_eq!(
        claim_improvement(&no_baseline),
        Err(ClaimBlocker::BaselineMissing)
    );
}
