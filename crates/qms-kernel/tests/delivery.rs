//! Final plan section 3 item 12: the delivery package may only be handed over
//! when every one of the six deliverables is backed by what the platform holds.

use chrono::{TimeZone, Utc};
use qms_kernel::delivery::{
    assess, AlertOwnerEntry, DataExit, Deliverable, DeliveryBlocker, DeliveryFacts,
    ExplanationEntry, OpenDefect, ReconciliationEntry, RunSop, SourceMappingEntry,
    TestEvidenceEntry,
};

fn mapping(source_system: &str) -> SourceMappingEntry {
    SourceMappingEntry {
        source_system: source_system.to_string(),
        dataset: "BATCH".to_string(),
        master_system: "MES".to_string(),
        business_owner: "张质量".to_string(),
        interface_owner: "李接口".to_string(),
        access_scope: "READ_ONLY".to_string(),
        quality_purpose: "批次追溯".to_string(),
        retention_requirement: "5年".to_string(),
        risk_level: "HIGH".to_string(),
        mapped_fields: vec!["lot_key".to_string(), "quantity".to_string()],
        required_fields: vec!["lot_key".to_string()],
        denominator: Some("DECLARED_RECORDS".to_string()),
        minimum_completeness_bps: Some(9900),
        max_age_seconds: Some(3600),
        history_from: Some(Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 0).unwrap()),
        history_to: None,
    }
}

fn reconciled_run(source_system: &str, sync_run_id: &str) -> ReconciliationEntry {
    ReconciliationEntry {
        id: format!("run-{sync_run_id}"),
        source_system: source_system.to_string(),
        sync_run_id: sync_run_id.to_string(),
        run_kind: "INCREMENTAL".to_string(),
        declared_record_count: 10,
        ingested_record_count: 10,
        difference: 0,
        declared_quantity: 100,
        ingested_quantity: 100,
        quantity_difference: 0,
        status: "MATCHED".to_string(),
        reconciled: true,
        explanations: Vec::new(),
    }
}

fn evidence() -> Vec<TestEvidenceEntry> {
    qms_kernel::acceptance::GateId::all()
        .into_iter()
        .map(|gate| TestEvidenceEntry {
            gate: gate.as_str().to_string(),
            round_no: 1,
            version_text: "1.0.0".to_string(),
            environment: "PREPROD".to_string(),
            sample_ref: "LOT-1".to_string(),
            owner_name: "王工".to_string(),
            passed: true,
            evidence_count: 2,
        })
        .collect()
}

fn base_facts() -> DeliveryFacts {
    DeliveryFacts {
        known_sources: vec!["MES".to_string()],
        mappings: vec![mapping("MES")],
        evidence: evidence(),
        open_defects: Vec::new(),
        reconciliation: vec![reconciled_run("MES", "RUN-1")],
        unhealthy_sources: Vec::new(),
        alert_owners: Vec::new(),
        run_sop: RunSop {
            approved: true,
            statement: Some("运行SOP已批准".to_string()),
            approved_at: Some(Utc.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap()),
        },
        data_exit: DataExit {
            object_types: vec![
                "QUALITY_EVENT".to_string(),
                "SOURCE_RECORD".to_string(),
                "OBJECT_RECORD".to_string(),
                "ATTACHMENT".to_string(),
            ],
            human_only: true,
            audited: true,
        },
    }
}

fn codes(assessment: &qms_kernel::delivery::DeliveryAssessment) -> Vec<&'static str> {
    assessment
        .blockers
        .iter()
        .map(|blocker| blocker.code())
        .collect()
}

#[test]
fn a_complete_package_hands_over_all_six_deliverables() {
    let assessment = assess(&base_facts());
    assert!(
        assessment.complete,
        "unexpected blockers: {:?}",
        assessment.blockers
    );
    assert!(assessment.blockers.is_empty());
    assert_eq!(assessment.deliverables.len(), 6);
    for status in &assessment.deliverables {
        assert!(
            status.present,
            "{} must be present",
            status.deliverable.as_str()
        );
    }
}

#[test]
fn a_source_that_delivers_data_without_a_mapping_row_blocks_the_package() {
    let mut facts = base_facts();
    facts.known_sources.push("WMS".to_string());
    facts.reconciliation.push(reconciled_run("WMS", "RUN-2"));

    let assessment = assess(&facts);
    assert!(!assessment.complete);
    assert!(assessment
        .blockers
        .contains(&DeliveryBlocker::SourceMappingMissing {
            source_system: "WMS".to_string(),
        }));
    assert!(assessment
        .deliverables
        .iter()
        .any(|status| status.deliverable == Deliverable::SourceMapping && !status.present));
}

#[test]
fn a_mapping_without_named_owners_or_mapped_fields_is_incomplete() {
    let mut facts = base_facts();
    facts.mappings[0].business_owner = "  ".to_string();
    facts.mappings[0].mapped_fields = Vec::new();

    let assessment = assess(&facts);
    assert!(assessment
        .blockers
        .contains(&DeliveryBlocker::SourceMappingIncomplete {
            source_system: "MES".to_string(),
            missing: vec!["BUSINESS_OWNER".to_string(), "MAPPED_FIELDS".to_string()],
        }));
}

#[test]
fn an_unexplained_difference_blocks_the_reconciliation_report() {
    let mut facts = base_facts();
    facts.reconciliation[0].ingested_record_count = 8;
    facts.reconciliation[0].difference = 2;
    facts.reconciliation[0].status = "DIFFERENCE_UNEXPLAINED".to_string();
    facts.reconciliation[0].reconciled = false;

    let assessment = assess(&facts);
    assert!(assessment
        .blockers
        .contains(&DeliveryBlocker::ReconciliationUnexplained {
            source_system: "MES".to_string(),
            sync_run_id: "RUN-1".to_string(),
            status: "DIFFERENCE_UNEXPLAINED".to_string(),
        }));
    assert!(assessment
        .deliverables
        .iter()
        .any(|status| status.deliverable == Deliverable::ReconciliationReport && !status.present));
}

#[test]
fn an_explained_difference_does_not_block_the_report() {
    let mut facts = base_facts();
    facts.reconciliation[0].ingested_record_count = 8;
    facts.reconciliation[0].difference = 2;
    facts.reconciliation[0].status = "EXPLAINED".to_string();
    facts.reconciliation[0].reconciled = true;
    facts.reconciliation[0].explanations = vec![ExplanationEntry {
        dimension: "RECORD_COUNT".to_string(),
        difference: 2,
        reason: "源系统撤回两条记录".to_string(),
        named_owner: "李接口".to_string(),
    }];

    let assessment = assess(&facts);
    assert!(
        assessment.complete,
        "unexpected blockers: {:?}",
        assessment.blockers
    );
}

#[test]
fn a_source_without_a_declared_run_has_nothing_reconciled() {
    let mut facts = base_facts();
    facts.reconciliation.clear();

    let assessment = assess(&facts);
    assert!(assessment
        .blockers
        .contains(&DeliveryBlocker::ReconciliationMissing {
            source_system: "MES".to_string(),
        }));
}

#[test]
fn a_gate_without_a_recorded_round_blocks_the_test_evidence() {
    let mut facts = base_facts();
    facts
        .evidence
        .retain(|round| round.gate != "BUSINESS_CLOSURE");

    let assessment = assess(&facts);
    assert!(assessment
        .blockers
        .contains(&DeliveryBlocker::TestEvidenceMissing {
            gate: "BUSINESS_CLOSURE".to_string(),
        }));
}

#[test]
fn an_open_high_risk_defect_blocks_the_package_even_when_it_was_waived() {
    let mut facts = base_facts();
    facts.open_defects.push(OpenDefect {
        gate: "DATA_INGESTION".to_string(),
        defect_ref: "D-1".to_string(),
        severity: "HIGH".to_string(),
        owner_name: "王工".to_string(),
        waived: true,
    });

    let assessment = assess(&facts);
    assert!(assessment
        .blockers
        .contains(&DeliveryBlocker::HighRiskDefectOpen {
            gate: "DATA_INGESTION".to_string(),
            defect_ref: "D-1".to_string(),
        }));
}

#[test]
fn a_low_risk_open_defect_is_reported_but_does_not_block_the_package() {
    let mut facts = base_facts();
    facts.open_defects.push(OpenDefect {
        gate: "DATA_INGESTION".to_string(),
        defect_ref: "D-2".to_string(),
        severity: "LOW".to_string(),
        owner_name: "王工".to_string(),
        waived: false,
    });

    let assessment = assess(&facts);
    assert!(
        assessment.complete,
        "unexpected blockers: {:?}",
        assessment.blockers
    );
}

#[test]
fn an_unapproved_operating_sop_blocks_the_package() {
    let mut facts = base_facts();
    facts.run_sop.approved = false;
    facts.run_sop.statement = None;
    facts.run_sop.approved_at = None;

    let assessment = assess(&facts);
    assert!(assessment
        .blockers
        .contains(&DeliveryBlocker::RunSopNotApproved));
}

#[test]
fn a_broken_feed_without_a_named_owner_blocks_the_alert_owners() {
    let mut facts = base_facts();
    facts.unhealthy_sources.push("MES".to_string());

    let assessment = assess(&facts);
    assert!(assessment
        .blockers
        .contains(&DeliveryBlocker::AlertOwnerMissing {
            source_system: "MES".to_string(),
        }));

    facts.alert_owners.push(AlertOwnerEntry {
        source_system: "MES".to_string(),
        risk_level: "HIGH".to_string(),
        business_owner: "张质量".to_string(),
        interface_owner: "李接口".to_string(),
        reasons: vec!["UNRECONCILED_RUN".to_string()],
    });
    let assessment = assess(&facts);
    assert!(
        assessment.complete,
        "unexpected blockers: {:?}",
        assessment.blockers
    );
}

#[test]
fn a_data_exit_that_is_not_human_only_and_audited_blocks_the_package() {
    let mut facts = base_facts();
    facts.data_exit.human_only = false;
    facts.data_exit.audited = false;

    let assessment = assess(&facts);
    assert!(assessment
        .blockers
        .contains(&DeliveryBlocker::DataExitIncomplete {
            missing: vec!["HUMAN_ONLY".to_string(), "AUDITED".to_string()],
        }));
    assert_eq!(
        codes(&assessment),
        vec!["DELIVERY_DATA_EXIT_INCOMPLETE"],
        "only the data exit may be missing"
    );
}
