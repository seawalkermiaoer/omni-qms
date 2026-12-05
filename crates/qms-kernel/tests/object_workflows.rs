//! Kernel tests: registry-driven workflows for the remaining base objects.
//!
//! Final plan sections 3 and 5: every base object declares its states,
//! transitions and required fields, QMS owns quality decisions while source
//! systems keep their own master data, and high-risk decisions stay behind the
//! G3 human signature.

use qms_kernel::gate::{Action, Actor, Denial, Gate, IdentityKind};
use qms_kernel::objects::{registry, WorkflowStatus};
use qms_kernel::signature::SigningMeaning;
use qms_kernel::workflow::{
    check_create, check_transition, create_action, ownership, signing_meaning, transition_action,
    LinkedRecord, Ownership, TransitionRequest, WorkflowError,
};
use serde_json::{json, Value};
use uuid::Uuid;

const TENANT: Uuid = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);

fn actor(id: u128, kind: IdentityKind, gate: Gate, systems: &[&str]) -> Actor {
    Actor {
        id: Uuid::from_u128(id),
        tenant_id: TENANT,
        kind,
        display_name: format!("{kind:?}"),
        roles: vec![],
        max_gate: gate,
        allowed_source_systems: systems.iter().map(|value| value.to_string()).collect(),
    }
}

fn human() -> Actor {
    actor(
        0xaaaa_0000_0000_0000_0000_0000_0000_0001,
        IdentityKind::Human,
        Gate::G3,
        &[],
    )
}

fn operator() -> Actor {
    actor(
        0xaaaa_0000_0000_0000_0000_0000_0000_0005,
        IdentityKind::Human,
        Gate::G2,
        &[],
    )
}

fn agent() -> Actor {
    actor(
        0xaaaa_0000_0000_0000_0000_0000_0000_0002,
        IdentityKind::Agent,
        Gate::G1,
        &[],
    )
}

fn system() -> Actor {
    actor(
        0xaaaa_0000_0000_0000_0000_0000_0000_0003,
        IdentityKind::System,
        Gate::G2,
        &["LMS", "HR", "ERP", "MES", "WMS", "OA", "DMS", "LIMS"],
    )
}

fn linked(object_type: &str, status: &str, key: &str, version: &str) -> LinkedRecord {
    LinkedRecord {
        id: format!("{object_type}-{key}-{version}"),
        object_type: object_type.to_string(),
        status: status.to_string(),
        business_key: key.to_string(),
        version: version.to_string(),
    }
}

fn request<'a>(
    object: &'a str,
    from: &'a str,
    to: &'a str,
    payload: &'a Value,
    linked_records: &'a [LinkedRecord],
    signature_present: bool,
) -> TransitionRequest<'a> {
    TransitionRequest {
        object,
        from,
        to,
        reason: "acceptance run",
        payload,
        linked: linked_records,
        signature_present,
    }
}

fn code(error: &WorkflowError) -> String {
    error.code().to_string()
}

#[test]
fn every_base_object_declares_a_legal_workflow() {
    for contract in registry() {
        assert!(
            contract.states.contains(&contract.initial_state),
            "{} initial state {} is not declared",
            contract.name,
            contract.initial_state
        );
        assert!(
            !contract.transitions.is_empty(),
            "{} declares no transition",
            contract.name
        );
        for (from, to) in contract.transitions {
            assert!(
                contract.states.contains(from),
                "{} unknown from {from}",
                contract.name
            );
            assert!(
                contract.states.contains(to),
                "{} unknown to {to}",
                contract.name
            );
            assert_ne!(from, to, "{} declares a self transition", contract.name);
        }
    }
}

#[test]
fn every_base_object_workflow_is_implemented() {
    let missing: Vec<&str> = registry()
        .iter()
        .filter(|contract| contract.workflow_status != WorkflowStatus::Implemented)
        .map(|contract| contract.name)
        .collect();
    assert!(
        missing.is_empty(),
        "these base objects still have no implemented workflow: {missing:?}"
    );
}

#[test]
fn qms_owned_objects_are_written_by_humans_and_source_owned_by_source_systems() {
    for name in ["ChangeControl", "RiskItem", "InspectionSpec", "AuditCase"] {
        assert_eq!(ownership(name), Ownership::QmsOwned, "{name}");
        assert_eq!(create_action(name), Action::WriteRecord, "{name}");
    }
    for name in [
        "TrainingRecord",
        "ComplianceParty",
        "ProductReference",
        "LotGenealogy",
    ] {
        assert_eq!(ownership(name), Ownership::SourceOwned, "{name}");
        assert_eq!(create_action(name), Action::RecordSourceFact, "{name}");
    }
}

#[test]
fn an_agent_may_never_create_or_transition_any_object() {
    let payload =
        json!({"title": "Cold chain excursion", "change_type": "PROCESS", "status": "DRAFT"});
    let error = check_create(&agent(), "ChangeControl", &payload).expect_err("agent create");
    assert_eq!(code(&error), "AGENT_NOT_PERMITTED");

    let empty = json!({});
    let error = check_transition(
        &agent(),
        &request("ChangeControl", "DRAFT", "UNDER_REVIEW", &empty, &[], false),
    )
    .expect_err("agent transition");
    assert_eq!(code(&error), "AGENT_NOT_PERMITTED");
}

#[test]
fn a_human_may_not_fabricate_source_system_master_data() {
    let payload = json!({
        "employee_ref": "EMP-1",
        "course_ref": "COURSE-1",
        "source_system": "LMS",
        "source_record_ref": "LMS-1"
    });
    let error = check_create(&human(), "TrainingRecord", &payload).expect_err("human source write");
    assert_eq!(code(&error), "HUMAN_NOT_PERMITTED");
    assert!(matches!(
        error,
        WorkflowError::Gate(Denial::HumanNotPermitted {
            action: Action::RecordSourceFact
        })
    ));
}

#[test]
fn a_source_system_may_only_write_the_systems_it_is_bound_to() {
    let lms_only = actor(
        0xaaaa_0000_0000_0000_0000_0000_0000_0009,
        IdentityKind::System,
        Gate::G2,
        &["LMS"],
    );
    let payload = json!({
        "employee_ref": "EMP-1",
        "course_ref": "COURSE-1",
        "source_system": "LMS",
        "source_record_ref": "LMS-1"
    });
    check_create(&lms_only, "TrainingRecord", &payload).expect("bound system writes");

    let foreign = json!({
        "product_ref": "PROD-1",
        "name": "Yoghurt",
        "source_system": "ERP",
        "source_record_ref": "ERP-1"
    });
    let error = check_create(&lms_only, "ProductReference", &foreign).expect_err("unbound system");
    assert_eq!(code(&error), "SOURCE_SYSTEM_NOT_ALLOWED");
}

#[test]
fn a_source_owned_record_must_name_its_source_system_and_record() {
    let payload = json!({"product_ref": "PROD-1", "name": "Yoghurt"});
    let error = check_create(&system(), "ProductReference", &payload).expect_err("no binding");
    assert_eq!(code(&error), "SOURCE_BINDING_REQUIRED");

    let wrong_system = json!({
        "product_ref": "PROD-1",
        "name": "Yoghurt",
        "source_system": "LIMS",
        "source_record_ref": "LIMS-1"
    });
    let error =
        check_create(&system(), "ProductReference", &wrong_system).expect_err("wrong system");
    assert_eq!(code(&error), "SOURCE_BINDING_REQUIRED");
}

#[test]
fn required_fields_are_enforced_on_create_and_status_is_engine_owned() {
    let payload = json!({"title": "Retort change", "status": "DRAFT"});
    let error = check_create(&human(), "ChangeControl", &payload).expect_err("missing field");
    assert_eq!(code(&error), "REQUIRED_FIELDS_MISSING");
    match error {
        WorkflowError::RequiredFieldsMissing { fields, .. } => {
            assert_eq!(fields, vec!["change_type".to_string()]);
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let complete = json!({"title": "Retort change", "change_type": "PROCESS"});
    check_create(&human(), "ChangeControl", &complete).expect("status is set by the engine");
}

#[test]
fn an_unknown_object_is_refused() {
    let error = check_create(&human(), "NoSuchObject", &json!({})).expect_err("unknown object");
    assert_eq!(code(&error), "OBJECT_UNKNOWN");
}

#[test]
fn only_declared_transitions_are_allowed() {
    let empty = json!({});
    let error = check_transition(
        &human(),
        &request("RiskItem", "IDENTIFIED", "CLOSED", &empty, &[], true),
    )
    .expect_err("undeclared transition");
    assert_eq!(code(&error), "ILLEGAL_TRANSITION");
}

#[test]
fn high_risk_transitions_require_a_human_signature() {
    let cases = [
        (
            "ChangeControl",
            "UNDER_REVIEW",
            "APPROVED",
            Action::Sign,
            SigningMeaning::Approval,
        ),
        (
            "ChangeControl",
            "APPROVED",
            "EFFECTIVE",
            Action::Release,
            SigningMeaning::Release,
        ),
        (
            "ChangeControl",
            "EFFECTIVE",
            "CLOSED",
            Action::CloseRecord,
            SigningMeaning::Close,
        ),
        (
            "RiskItem",
            "ASSESSED",
            "ACCEPTED",
            Action::Sign,
            SigningMeaning::Approval,
        ),
        (
            "RiskItem",
            "MITIGATED",
            "CLOSED",
            Action::CloseRecord,
            SigningMeaning::Close,
        ),
        (
            "AuditCase",
            "REPORTED",
            "CLOSED",
            Action::CloseRecord,
            SigningMeaning::Close,
        ),
        (
            "InspectionSpec",
            "DRAFT",
            "EFFECTIVE",
            Action::Release,
            SigningMeaning::Release,
        ),
    ];

    for (object, from, to, action, meaning) in cases {
        assert_eq!(
            transition_action(object, from, to),
            action,
            "{object} {from}->{to}"
        );
        assert_eq!(
            signing_meaning(object, from, to),
            Some(meaning),
            "{object} {from}->{to}"
        );

        let payload = json!({
            "training_not_required": true,
            "training_not_required_reason": "no affected position",
            "acceptance_reason": "residual risk accepted by the quality director",
            "findings": [],
            "spec_no": "SPEC-1",
            "version": "1"
        });
        let error = check_transition(&human(), &request(object, from, to, &payload, &[], false))
            .expect_err("signature required");
        assert_eq!(code(&error), "SIGNATURE_REQUIRED", "{object} {from}->{to}");

        check_transition(&human(), &request(object, from, to, &payload, &[], true))
            .unwrap_or_else(|error| panic!("{object} {from}->{to} refused: {error:?}"));
    }
}

#[test]
fn a_g2_human_cannot_approve_release_or_close() {
    let payload = json!({"training_not_required": true, "training_not_required_reason": "none"});
    let error = check_transition(
        &operator(),
        &request(
            "ChangeControl",
            "UNDER_REVIEW",
            "APPROVED",
            &payload,
            &[],
            true,
        ),
    )
    .expect_err("g2 human approval");
    assert_eq!(code(&error), "INSUFFICIENT_GATE");
}

#[test]
fn a_change_control_cannot_become_effective_while_training_is_incomplete() {
    let payload = json!({"title": "Retort change", "change_type": "PROCESS"});
    let in_progress = [linked("TrainingRecord", "IN_PROGRESS", "EMP-1", "1")];
    let error = check_transition(
        &human(),
        &request(
            "ChangeControl",
            "APPROVED",
            "EFFECTIVE",
            &payload,
            &in_progress,
            true,
        ),
    )
    .expect_err("training incomplete");
    assert_eq!(code(&error), "TRAINING_INCOMPLETE");

    let qualified = [
        linked("TrainingRecord", "QUALIFIED", "EMP-1", "1"),
        linked("TrainingRecord", "QUALIFIED", "EMP-2", "1"),
    ];
    check_transition(
        &human(),
        &request(
            "ChangeControl",
            "APPROVED",
            "EFFECTIVE",
            &payload,
            &qualified,
            true,
        ),
    )
    .expect("all positions qualified");

    let no_training = json!({"title": "Retort change", "change_type": "PROCESS"});
    let error = check_transition(
        &human(),
        &request(
            "ChangeControl",
            "APPROVED",
            "EFFECTIVE",
            &no_training,
            &[],
            true,
        ),
    )
    .expect_err("no training evidence at all");
    assert_eq!(code(&error), "TRAINING_INCOMPLETE");
}

#[test]
fn a_change_control_may_declare_no_training_impact_only_with_a_reason() {
    let declared = json!({"training_not_required": true});
    let error = check_transition(
        &human(),
        &request(
            "ChangeControl",
            "APPROVED",
            "EFFECTIVE",
            &declared,
            &[],
            true,
        ),
    )
    .expect_err("justification required");
    assert_eq!(code(&error), "TRAINING_JUSTIFICATION_REQUIRED");

    let justified = json!({
        "training_not_required": true,
        "training_not_required_reason": "no affected position or standard"
    });
    let unqualified = [linked("TrainingRecord", "ASSIGNED", "EMP-1", "1")];
    check_transition(
        &human(),
        &request(
            "ChangeControl",
            "APPROVED",
            "EFFECTIVE",
            &justified,
            &unqualified,
            true,
        ),
    )
    .expect("declared no training impact");
}

#[test]
fn an_inspection_spec_may_only_be_superseded_by_an_effective_successor() {
    let current = json!({"spec_no": "SPEC-1", "test_code": "MICRO-01", "version": "1"});

    let error = check_transition(
        &human(),
        &request(
            "InspectionSpec",
            "EFFECTIVE",
            "SUPERSEDED",
            &current,
            &[],
            false,
        ),
    )
    .expect_err("successor required");
    assert_eq!(code(&error), "SPEC_SUCCESSOR_REQUIRED");

    let mut with_successor = current.clone();
    with_successor["superseded_by"] = json!("InspectionSpec-SPEC-1-2");

    let draft_successor = [linked("InspectionSpec", "DRAFT", "SPEC-1", "2")];
    let error = check_transition(
        &human(),
        &request(
            "InspectionSpec",
            "EFFECTIVE",
            "SUPERSEDED",
            &with_successor,
            &draft_successor,
            false,
        ),
    )
    .expect_err("draft successor");
    assert_eq!(code(&error), "SPEC_SUCCESSOR_INVALID");

    let other_spec = [linked("InspectionSpec", "EFFECTIVE", "SPEC-2", "2")];
    let error = check_transition(
        &human(),
        &request(
            "InspectionSpec",
            "EFFECTIVE",
            "SUPERSEDED",
            &with_successor,
            &other_spec,
            false,
        ),
    )
    .expect_err("successor of another spec");
    assert_eq!(code(&error), "SPEC_SUCCESSOR_INVALID");

    let same_version = [linked("InspectionSpec", "EFFECTIVE", "SPEC-1", "1")];
    let error = check_transition(
        &human(),
        &request(
            "InspectionSpec",
            "EFFECTIVE",
            "SUPERSEDED",
            &with_successor,
            &same_version,
            false,
        ),
    )
    .expect_err("successor must be a new version");
    assert_eq!(code(&error), "SPEC_SUCCESSOR_INVALID");

    let effective_successor = [linked("InspectionSpec", "EFFECTIVE", "SPEC-1", "2")];
    check_transition(
        &human(),
        &request(
            "InspectionSpec",
            "EFFECTIVE",
            "SUPERSEDED",
            &with_successor,
            &effective_successor,
            false,
        ),
    )
    .expect("effective successor supersedes the old version");
}

#[test]
fn risk_acceptance_requires_a_reason() {
    let empty =
        json!({"title": "Allergen cross contact", "category": "FOOD_SAFETY", "severity": "MAJOR"});
    let error = check_transition(
        &human(),
        &request("RiskItem", "ASSESSED", "ACCEPTED", &empty, &[], true),
    )
    .expect_err("reason required");
    assert_eq!(code(&error), "RISK_ACCEPTANCE_REASON_REQUIRED");

    let reasoned = json!({
        "title": "Allergen cross contact",
        "category": "FOOD_SAFETY",
        "severity": "MAJOR",
        "acceptance_reason": "residual risk accepted by the quality director"
    });
    check_transition(
        &human(),
        &request("RiskItem", "ASSESSED", "ACCEPTED", &reasoned, &[], true),
    )
    .expect("reasoned acceptance");
}

#[test]
fn an_audit_case_cannot_close_with_open_findings() {
    let open = json!({
        "title": "Supplier audit",
        "scope": "dairy line",
        "findings": [
            {"code": "F-1", "status": "CLOSED"},
            {"code": "F-2", "status": "OPEN"}
        ]
    });
    let error = check_transition(
        &human(),
        &request("AuditCase", "REPORTED", "CLOSED", &open, &[], true),
    )
    .expect_err("open finding");
    assert_eq!(code(&error), "AUDIT_FINDINGS_OPEN");

    let closed = json!({
        "title": "Supplier audit",
        "scope": "dairy line",
        "findings": [{"code": "F-1", "status": "CLOSED"}]
    });
    check_transition(
        &human(),
        &request("AuditCase", "REPORTED", "CLOSED", &closed, &[], true),
    )
    .expect("every finding closed");

    let none = json!({"title": "Supplier audit", "scope": "dairy line", "findings": []});
    check_transition(
        &human(),
        &request("AuditCase", "REPORTED", "CLOSED", &none, &[], true),
    )
    .expect("an audit without findings may close");
}

#[test]
fn a_training_record_cannot_be_qualified_without_an_assessment_reference() {
    let empty = json!({"employee_ref": "EMP-1", "course_ref": "COURSE-1"});
    let error = check_transition(
        &system(),
        &request(
            "TrainingRecord",
            "IN_PROGRESS",
            "QUALIFIED",
            &empty,
            &[],
            false,
        ),
    )
    .expect_err("assessment required");
    assert_eq!(code(&error), "TRAINING_ASSESSMENT_REQUIRED");

    let assessed = json!({
        "employee_ref": "EMP-1",
        "course_ref": "COURSE-1",
        "assessment_ref": "LMS-EXAM-991"
    });
    check_transition(
        &system(),
        &request(
            "TrainingRecord",
            "IN_PROGRESS",
            "QUALIFIED",
            &assessed,
            &[],
            false,
        ),
    )
    .expect("assessment recorded");
}

#[test]
fn source_owned_transitions_stay_on_the_source_system_path() {
    let payload = json!({"employee_ref": "EMP-1", "course_ref": "COURSE-1"});
    let error = check_transition(
        &human(),
        &request(
            "TrainingRecord",
            "ASSIGNED",
            "IN_PROGRESS",
            &payload,
            &[],
            false,
        ),
    )
    .expect_err("human source transition");
    assert_eq!(code(&error), "HUMAN_NOT_PERMITTED");

    check_transition(
        &system(),
        &request(
            "TrainingRecord",
            "ASSIGNED",
            "IN_PROGRESS",
            &payload,
            &[],
            false,
        ),
    )
    .expect("source system transition");
}

#[test]
fn a_source_system_may_not_create_qms_owned_records() {
    let payload = json!({"title": "Retort change", "change_type": "PROCESS"});
    let error =
        check_create(&system(), "ChangeControl", &payload).expect_err("source writes QMS record");
    assert_eq!(code(&error), "SYSTEM_NOT_PERMITTED");

    let empty = json!({});
    let error = check_transition(
        &system(),
        &request("RiskItem", "IDENTIFIED", "ASSESSED", &empty, &[], false),
    )
    .expect_err("source transitions a QMS record");
    assert_eq!(code(&error), "SYSTEM_NOT_PERMITTED");
}

#[test]
fn a_source_owned_transition_never_needs_a_signature() {
    assert_eq!(
        transition_action("ProductReference", "ACTIVE", "RETIRED"),
        Action::RecordSourceFact
    );
    assert_eq!(
        signing_meaning("ProductReference", "ACTIVE", "RETIRED"),
        None
    );
}
