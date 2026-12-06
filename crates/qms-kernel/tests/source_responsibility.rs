//! Final plan section 3 item 1 and section 9 gate 1: the data source
//! responsibility matrix and the escalation of a broken feed to named owners.

use qms_kernel::responsibility::{
    escalation_for, validate_responsibility, EscalationReason, ResponsibilityError, RiskLevel,
    SourceResponsibility,
};
use qms_kernel::sync::{FreshnessStatus, SourceSyncHealth};

fn entry() -> SourceResponsibility {
    SourceResponsibility {
        source_system: "LIMS".to_string(),
        dataset: "microbiological inspection results".to_string(),
        master_system: "LIMS".to_string(),
        business_owner: "qa-lims-owner@example.test".to_string(),
        interface_owner: "lims-data-owner@example.test".to_string(),
        access_scope: "read inspection results for SITE-A".to_string(),
        quality_purpose: "release decisions and CAPA evidence".to_string(),
        retention_requirement: "keep 3 years after the batch shelf life".to_string(),
        risk_level: RiskLevel::High,
    }
}

fn healthy() -> SourceSyncHealth {
    SourceSyncHealth {
        source_system: "LIMS".to_string(),
        freshness: FreshnessStatus::Fresh,
        unreconciled_runs: Vec::new(),
        contract_risk: None,
        contract_gaps: Vec::new(),
    }
}

#[test]
fn a_complete_entry_is_accepted() {
    assert_eq!(validate_responsibility(&entry()), Ok(()));
}

#[test]
fn an_entry_without_a_named_owner_or_a_retention_requirement_is_refused() {
    let mut missing_business_owner = entry();
    missing_business_owner.business_owner = "  ".to_string();
    assert_eq!(
        validate_responsibility(&missing_business_owner),
        Err(ResponsibilityError::BusinessOwnerRequired)
    );

    let mut missing_interface_owner = entry();
    missing_interface_owner.interface_owner = String::new();
    assert_eq!(
        validate_responsibility(&missing_interface_owner),
        Err(ResponsibilityError::InterfaceOwnerRequired)
    );

    let mut missing_retention = entry();
    missing_retention.retention_requirement = String::new();
    assert_eq!(
        validate_responsibility(&missing_retention),
        Err(ResponsibilityError::RetentionRequirementRequired)
    );

    let mut missing_purpose = entry();
    missing_purpose.quality_purpose = String::new();
    assert_eq!(
        validate_responsibility(&missing_purpose),
        Err(ResponsibilityError::QualityPurposeRequired)
    );
}

#[test]
fn an_entry_without_a_dataset_or_a_master_system_is_refused() {
    let mut missing_dataset = entry();
    missing_dataset.dataset = String::new();
    assert_eq!(
        validate_responsibility(&missing_dataset),
        Err(ResponsibilityError::DatasetRequired)
    );

    let mut missing_master = entry();
    missing_master.master_system = String::new();
    assert_eq!(
        validate_responsibility(&missing_master),
        Err(ResponsibilityError::MasterSystemRequired)
    );

    let mut missing_scope = entry();
    missing_scope.access_scope = String::new();
    assert_eq!(
        validate_responsibility(&missing_scope),
        Err(ResponsibilityError::AccessScopeRequired)
    );
}

#[test]
fn only_the_four_declared_risk_levels_are_accepted() {
    assert_eq!(RiskLevel::parse("LOW"), Some(RiskLevel::Low));
    assert_eq!(RiskLevel::parse("MEDIUM"), Some(RiskLevel::Medium));
    assert_eq!(RiskLevel::parse("HIGH"), Some(RiskLevel::High));
    assert_eq!(RiskLevel::parse("CRITICAL"), Some(RiskLevel::Critical));
    assert_eq!(RiskLevel::parse("EXTREME"), None);
    assert_eq!(RiskLevel::Critical.as_str(), "CRITICAL");
}

#[test]
fn a_high_risk_dataset_may_not_run_on_a_default_freshness_limit() {
    assert!(RiskLevel::High.is_high_risk());
    assert!(RiskLevel::Critical.is_high_risk());
    assert!(!RiskLevel::Low.is_high_risk());
    assert!(!RiskLevel::Medium.is_high_risk());
}

#[test]
fn an_unreconciled_run_and_a_silent_feed_both_escalate_to_the_named_owners() {
    let health = SourceSyncHealth {
        source_system: "LIMS".to_string(),
        freshness: FreshnessStatus::Stale {
            age_seconds: 7_200,
            max_age_seconds: 3_600,
        },
        unreconciled_runs: vec!["SYNC-2026-0001".to_string()],
        contract_risk: None,
        contract_gaps: Vec::new(),
    };

    let escalation = escalation_for(&health, Some(&entry())).expect("escalation");

    assert_eq!(escalation.source_system, "LIMS");
    assert_eq!(escalation.risk_level, RiskLevel::High);
    assert_eq!(escalation.business_owner, "qa-lims-owner@example.test");
    assert_eq!(escalation.interface_owner, "lims-data-owner@example.test");
    assert_eq!(
        escalation.reasons,
        vec![
            EscalationReason::UnreconciledRun {
                sync_run_id: "SYNC-2026-0001".to_string()
            },
            EscalationReason::EvidenceStale {
                age_seconds: 7_200,
                max_age_seconds: 3_600
            },
        ]
    );
    assert_eq!(escalation.reasons[0].as_str(), "UNRECONCILED_RUN");
    assert_eq!(escalation.reasons[1].as_str(), "EVIDENCE_STALE");
}

#[test]
fn a_feed_that_never_delivered_escalates_as_never_synced() {
    let health = SourceSyncHealth {
        source_system: "LIMS".to_string(),
        freshness: FreshnessStatus::Never,
        unreconciled_runs: Vec::new(),
        contract_risk: None,
        contract_gaps: Vec::new(),
    };

    let escalation = escalation_for(&health, Some(&entry())).expect("escalation");

    assert_eq!(escalation.reasons, vec![EscalationReason::NeverSynced]);
    assert_eq!(escalation.reasons[0].as_str(), "NEVER_SYNCED");
}

#[test]
fn a_reconciled_and_fresh_feed_is_not_escalated() {
    assert_eq!(escalation_for(&healthy(), Some(&entry())), None);
}

#[test]
fn without_a_responsibility_entry_nobody_can_be_named() {
    let health = SourceSyncHealth {
        source_system: "LIMS".to_string(),
        freshness: FreshnessStatus::Never,
        unreconciled_runs: vec!["SYNC-2026-0002".to_string()],
        contract_risk: None,
        contract_gaps: Vec::new(),
    };

    assert_eq!(escalation_for(&health, None), None);
}

#[test]
fn a_contract_gap_escalates_to_the_named_owners() {
    let health = SourceSyncHealth {
        source_system: "LIMS".to_string(),
        freshness: FreshnessStatus::Fresh,
        unreconciled_runs: Vec::new(),
        contract_risk: Some(RiskLevel::High),
        contract_gaps: vec!["FIELD_ANOMALIES".to_string(), "UNMAPPED_FIELDS".to_string()],
    };

    let escalation = escalation_for(&health, Some(&entry())).expect("escalation");

    assert_eq!(
        escalation.reasons,
        vec![EscalationReason::ContractNotReady {
            gaps: vec!["FIELD_ANOMALIES".to_string(), "UNMAPPED_FIELDS".to_string()],
        }]
    );
    assert_eq!(escalation.reasons[0].as_str(), "CONTRACT_NOT_READY");
}
