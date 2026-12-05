//! Real PostgreSQL tests for the registry-driven object workflows.
//!
//! Final plan sections 3 and 5: every base object has an enforceable workflow,
//! QMS never takes over a source system's master ledger, and high-risk
//! decisions stay behind a G3 human signature.

mod common;

use common::*;
use serde_json::{json, Value};

async fn create(
    app: &TestApp,
    token: &str,
    object: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!("/api/v1/objects/{object}/records"))
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn transition(
    app: &TestApp,
    token: &str,
    object: &str,
    id: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!("/api/v1/objects/{object}/records/{id}/transition"))
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn esign(
    app: &TestApp,
    token: &str,
    object: &str,
    id: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!("/api/v1/objects/{object}/records/{id}/esign"))
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn revise(
    app: &TestApp,
    token: &str,
    object: &str,
    id: &str,
    version: i64,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::patch(&format!("/api/v1/objects/{object}/records/{id}"))
            .token(token)
            .idem(&idem_key())
            .if_match(version)
            .body(body),
    )
    .await
}

async fn detail(
    app: &TestApp,
    token: &str,
    object: &str,
    id: &str,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::get(&format!("/api/v1/objects/{object}/records/{id}")).token(token),
    )
    .await
}

async fn audit_actions(app: &TestApp, token: &str) -> Vec<String> {
    let (status, body) = send(app, Req::get("/api/v1/audit?limit=500").token(token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    body["items"]
        .as_array()
        .expect("audit items")
        .iter()
        .map(|item| item["action"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn id_of(body: &Value) -> String {
    body["id"].as_str().expect("record id").to_string()
}

#[tokio::test]
async fn the_registry_is_served_with_ownership_gates_and_signature_requirements() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, body) = send(&app, Req::get("/api/v1/objects").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["total"], 14, "{body}");

    let items = body["items"].as_array().expect("items");
    for item in items {
        assert_eq!(item["workflow_status"], "IMPLEMENTED", "{}", item["name"]);
    }

    let change = items
        .iter()
        .find(|item| item["name"] == "ChangeControl")
        .expect("ChangeControl");
    assert_eq!(change["ownership"], "QMS_OWNED");
    assert_eq!(change["create_action"], "WRITE_RECORD");
    let approve = change["transitions"]
        .as_array()
        .expect("transitions")
        .iter()
        .find(|item| item["from"] == "UNDER_REVIEW" && item["to"] == "APPROVED")
        .expect("approve transition");
    assert_eq!(approve["action"], "SIGN");
    assert_eq!(approve["requires_signature"], true);
    assert_eq!(approve["signing_meaning"], "APPROVAL");

    let training = items
        .iter()
        .find(|item| item["name"] == "TrainingRecord")
        .expect("TrainingRecord");
    assert_eq!(training["ownership"], "SOURCE_OWNED");
    assert_eq!(training["create_action"], "RECORD_SOURCE_FACT");

    app.cleanup().await;
}

#[tokio::test]
async fn a_human_creates_a_qms_owned_record_and_the_engine_sets_the_initial_state() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, body) = create(
        &app,
        &token,
        "ChangeControl",
        json!({"title": "Retort cycle change", "change_type": "PROCESS"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "DRAFT");
    assert_eq!(body["version"], 1);
    assert_eq!(body["object_type"], "ChangeControl");

    let (status, detail) = detail(&app, &token, "ChangeControl", &id_of(&body)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert_eq!(detail["revisions"].as_array().expect("revisions").len(), 1);
    assert_eq!(detail["revisions"][0]["reason"], "created");

    let actions = audit_actions(&app, &token).await;
    assert!(actions
        .iter()
        .any(|action| action == "OBJECT_RECORD_CREATED"));

    app.cleanup().await;
}

#[tokio::test]
async fn required_fields_are_enforced_on_create() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, body) = create(
        &app,
        &token,
        "ChangeControl",
        json!({"title": "Retort cycle change"}),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "REQUIRED_FIELDS_MISSING");
    assert_eq!(body["details"]["fields"], json!(["change_type"]));

    let (status, body) = create(&app, &token, "NoSuchObject", json!({"title": "x"})).await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "OBJECT_UNKNOWN");

    app.cleanup().await;
}

#[tokio::test]
async fn an_agent_may_not_create_or_transition_any_object_record() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = create(
        &app,
        AGENT_TOKEN,
        "RiskItem",
        json!({"title": "Allergen cross contact", "category": "FOOD_SAFETY", "severity": "MAJOR"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_NOT_PERMITTED");

    let (_, record) = create(
        &app,
        &qa,
        "RiskItem",
        json!({"title": "Allergen cross contact", "category": "FOOD_SAFETY", "severity": "MAJOR"}),
    )
    .await;
    let (status, body) = transition(
        &app,
        AGENT_TOKEN,
        "RiskItem",
        &id_of(&record),
        json!({"to_state": "ASSESSED", "reason": "agent tries"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_NOT_PERMITTED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_human_may_not_create_source_owned_master_data() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, body) = create(
        &app,
        &token,
        "TrainingRecord",
        json!({
            "employee_ref": "EMP-100",
            "course_ref": "COURSE-1",
            "source_system": "LMS",
            "source_record_ref": "LMS-100"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "HUMAN_NOT_PERMITTED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_source_system_mirrors_only_the_systems_it_is_bound_to() {
    let app = create_app().await;

    // The LIMS / WMS / MES connector may not write an LMS record.
    let (status, body) = create(
        &app,
        SOURCE_TOKEN,
        "TrainingRecord",
        json!({
            "employee_ref": "EMP-100",
            "course_ref": "COURSE-1",
            "source_system": "LMS",
            "source_record_ref": "LMS-100"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "SOURCE_SYSTEM_NOT_ALLOWED");

    let (status, body) = create(
        &app,
        SOURCE_B_TOKEN,
        "TrainingRecord",
        json!({
            "employee_ref": "EMP-100",
            "course_ref": "COURSE-1",
            "source_system": "LMS",
            "source_record_ref": "LMS-100"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "ASSIGNED");
    assert_eq!(body["source_system"], "LMS");

    // A source-owned record must name its source system and record.
    let (status, body) = create(
        &app,
        SOURCE_B_TOKEN,
        "ComplianceParty",
        json!({"party_name": "Dairy Co", "party_type": "SUPPLIER"}),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "SOURCE_BINDING_REQUIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_change_control_cannot_become_effective_until_every_position_is_qualified() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (_, change) = create(
        &app,
        &qa,
        "ChangeControl",
        json!({"title": "Retort cycle change", "change_type": "PROCESS"}),
    )
    .await;
    let change_id = id_of(&change);

    let (_, training) = create(
        &app,
        SOURCE_B_TOKEN,
        "TrainingRecord",
        json!({
            "employee_ref": "EMP-100",
            "course_ref": "COURSE-RETORT",
            "source_system": "LMS",
            "source_record_ref": "LMS-100"
        }),
    )
    .await;
    let training_id = id_of(&training);

    let (status, body) = revise(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        1,
        json!({
            "reason": "link the affected position",
            "linked_refs": [{"object_type": "TrainingRecord", "id": training_id}]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["version"], 2);

    let (status, body) = transition(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        json!({"to_state": "UNDER_REVIEW", "reason": "ready for review"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let (status, body) = transition(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        json!({"to_state": "APPROVED", "reason": "no signature"}),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::PRECONDITION_REQUIRED,
        "{body}"
    );
    assert_eq!(error_code(&body), "SIGNATURE_REQUIRED");

    let (status, body) = esign(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "APPROVAL",
            "to_state": "APPROVED",
            "reason": "approved by the QA manager"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "APPROVED");
    assert_eq!(body["signature"]["signing_meaning"], "APPROVAL");

    // Effective still needs a signature, and the signature is refused while the
    // linked position is not qualified.
    let (status, body) = esign(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "RELEASE",
            "to_state": "EFFECTIVE",
            "reason": "release the change"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "TRAINING_INCOMPLETE");

    let (status, body) = transition(
        &app,
        SOURCE_B_TOKEN,
        "TrainingRecord",
        &training_id,
        json!({"to_state": "IN_PROGRESS", "reason": "course started"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let (status, body) = transition(
        &app,
        SOURCE_B_TOKEN,
        "TrainingRecord",
        &training_id,
        json!({"to_state": "QUALIFIED", "reason": "exam passed"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "TRAINING_ASSESSMENT_REQUIRED");

    let (status, body) = transition(
        &app,
        SOURCE_B_TOKEN,
        "TrainingRecord",
        &training_id,
        json!({
            "to_state": "QUALIFIED",
            "reason": "exam passed",
            "payload_patch": {"assessment_ref": "LMS-EXAM-991"}
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "QUALIFIED");

    let (status, body) = esign(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "RELEASE",
            "to_state": "EFFECTIVE",
            "reason": "every affected position is qualified"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "EFFECTIVE");

    let (_, record) = detail(&app, &qa, "ChangeControl", &change_id).await;
    assert_eq!(
        record["signatures"].as_array().expect("signatures").len(),
        2
    );
    assert_eq!(record["revisions"].as_array().expect("revisions").len(), 5);

    let actions = audit_actions(&app, &qa).await;
    for expected in [
        "OBJECT_RECORD_CREATED",
        "OBJECT_RECORD_REVISED",
        "OBJECT_RECORD_TRANSITIONED",
        "OBJECT_RECORD_SIGNED",
    ] {
        assert!(
            actions.iter().any(|action| action == expected),
            "missing audit action {expected} in {actions:?}"
        );
    }

    app.cleanup().await;
}

#[tokio::test]
async fn a_change_control_may_declare_no_training_impact_with_a_reason() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (_, change) = create(
        &app,
        &qa,
        "ChangeControl",
        json!({"title": "Label artwork change", "change_type": "DOCUMENT"}),
    )
    .await;
    let change_id = id_of(&change);

    transition(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        json!({"to_state": "UNDER_REVIEW", "reason": "ready"}),
    )
    .await;
    esign(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "APPROVAL",
            "to_state": "APPROVED",
            "reason": "approved"
        }),
    )
    .await;

    let (status, body) = esign(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "RELEASE",
            "to_state": "EFFECTIVE",
            "reason": "release",
            "payload_patch": {"training_not_required": true}
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "TRAINING_JUSTIFICATION_REQUIRED");

    let (status, body) = esign(
        &app,
        &qa,
        "ChangeControl",
        &change_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "RELEASE",
            "to_state": "EFFECTIVE",
            "reason": "release",
            "payload_patch": {
                "training_not_required": true,
                "training_not_required_reason": "no affected position or standard"
            }
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "EFFECTIVE");

    app.cleanup().await;
}

#[tokio::test]
async fn risk_acceptance_requires_a_g3_signature_and_a_reason() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (_, risk) = create(
        &app,
        &qa,
        "RiskItem",
        json!({"title": "Allergen cross contact", "category": "FOOD_SAFETY", "severity": "MAJOR"}),
    )
    .await;
    let risk_id = id_of(&risk);

    let (status, body) = transition(
        &app,
        &qa,
        "RiskItem",
        &risk_id,
        json!({"to_state": "ASSESSED", "reason": "assessment complete"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let (status, body) = esign(
        &app,
        &qa,
        "RiskItem",
        &risk_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "APPROVAL",
            "to_state": "ACCEPTED",
            "reason": "accept the residual risk"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "RISK_ACCEPTANCE_REASON_REQUIRED");

    let (status, body) = esign(
        &app,
        &qa,
        "RiskItem",
        &risk_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "RELEASE",
            "to_state": "ACCEPTED",
            "reason": "accept the residual risk",
            "payload_patch": {"acceptance_reason": "residual risk accepted by the director"}
        }),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "VALIDATION_FAILED");

    let (status, body) = esign(
        &app,
        &qa,
        "RiskItem",
        &risk_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "APPROVAL",
            "to_state": "ACCEPTED",
            "reason": "accept the residual risk",
            "payload_patch": {"acceptance_reason": "residual risk accepted by the director"}
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ACCEPTED");
    assert_eq!(
        body["payload"]["acceptance_reason"],
        "residual risk accepted by the director"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn an_audit_case_cannot_close_with_open_findings() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (_, audit) = create(
        &app,
        &qa,
        "AuditCase",
        json!({
            "title": "Supplier audit",
            "scope": "dairy line",
            "findings": [{"code": "F-1", "status": "OPEN"}]
        }),
    )
    .await;
    let audit_id = id_of(&audit);

    for to_state in ["IN_PROGRESS", "REPORTED"] {
        let (status, body) = transition(
            &app,
            &qa,
            "AuditCase",
            &audit_id,
            json!({"to_state": to_state, "reason": "audit progress"}),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    }

    let (status, body) = esign(
        &app,
        &qa,
        "AuditCase",
        &audit_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "CLOSE",
            "to_state": "CLOSED",
            "reason": "close the audit"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "AUDIT_FINDINGS_OPEN");

    let (status, body) = esign(
        &app,
        &qa,
        "AuditCase",
        &audit_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "CLOSE",
            "to_state": "CLOSED",
            "reason": "close the audit",
            "payload_patch": {"findings": [{"code": "F-1", "status": "CLOSED"}]}
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "CLOSED");

    app.cleanup().await;
}

#[tokio::test]
async fn an_inspection_spec_may_only_be_superseded_by_an_effective_successor() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (_, first) = create(
        &app,
        &qa,
        "InspectionSpec",
        json!({"spec_no": "SPEC-1", "test_code": "MICRO-01", "version": "1"}),
    )
    .await;
    let first_id = id_of(&first);

    let (status, body) = esign(
        &app,
        &qa,
        "InspectionSpec",
        &first_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "RELEASE",
            "to_state": "EFFECTIVE",
            "reason": "release version 1"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let (_, second) = create(
        &app,
        &qa,
        "InspectionSpec",
        json!({"spec_no": "SPEC-1", "test_code": "MICRO-01", "version": "2"}),
    )
    .await;
    let second_id = id_of(&second);

    let (status, body) = transition(
        &app,
        &qa,
        "InspectionSpec",
        &first_id,
        json!({"to_state": "SUPERSEDED", "reason": "new version"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "SPEC_SUCCESSOR_REQUIRED");

    let (status, body) = transition(
        &app,
        &qa,
        "InspectionSpec",
        &first_id,
        json!({
            "to_state": "SUPERSEDED",
            "reason": "new version",
            "payload_patch": {"superseded_by": second_id},
            "linked_refs": [{"object_type": "InspectionSpec", "id": second_id}]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "SPEC_SUCCESSOR_INVALID");

    let (status, body) = esign(
        &app,
        &qa,
        "InspectionSpec",
        &second_id,
        json!({
            "password": QA_PASSWORD,
            "signing_meaning": "RELEASE",
            "to_state": "EFFECTIVE",
            "reason": "release version 2"
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");

    let (status, body) = transition(
        &app,
        &qa,
        "InspectionSpec",
        &first_id,
        json!({
            "to_state": "SUPERSEDED",
            "reason": "version 2 is effective",
            "payload_patch": {"superseded_by": second_id},
            "linked_refs": [{"object_type": "InspectionSpec", "id": second_id}]
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "SUPERSEDED");

    // The superseded version is kept, not overwritten.
    let (status, kept) = detail(&app, &qa, "InspectionSpec", &first_id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{kept}");
    assert_eq!(kept["payload"]["version"], "1");

    app.cleanup().await;
}

#[tokio::test]
async fn a_revision_appends_history_and_refuses_a_stale_version() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (_, record) = create(
        &app,
        &qa,
        "RiskItem",
        json!({"title": "Allergen cross contact", "category": "FOOD_SAFETY", "severity": "MAJOR"}),
    )
    .await;
    let record_id = id_of(&record);

    let (status, body) = revise(
        &app,
        &qa,
        "RiskItem",
        &record_id,
        2,
        json!({"reason": "stale", "severity": "CRITICAL"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "VERSION_MISMATCH");

    let (status, body) = revise(
        &app,
        &qa,
        "RiskItem",
        &record_id,
        1,
        json!({"reason": "reassessed", "severity": "CRITICAL"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["version"], 2);
    assert_eq!(body["payload"]["severity"], "CRITICAL");
    assert_eq!(body["payload"]["title"], "Allergen cross contact");

    // A revision may not drop a required field.
    let (status, body) = revise(
        &app,
        &qa,
        "RiskItem",
        &record_id,
        2,
        json!({"reason": "drop the title", "title": ""}),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "REQUIRED_FIELDS_MISSING");

    let (_, detail) = detail(&app, &qa, "RiskItem", &record_id).await;
    let revisions = detail["revisions"].as_array().expect("revisions");
    assert_eq!(revisions.len(), 2);
    assert_eq!(revisions[0]["version"], 1);
    assert_eq!(revisions[1]["version"], 2);
    assert_eq!(revisions[1]["reason"], "reassessed");

    app.cleanup().await;
}

#[tokio::test]
async fn object_records_are_tenant_isolated() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let other = tenant_b_token(&app).await;

    let (_, record) = create(
        &app,
        &qa,
        "AuditCase",
        json!({"title": "Internal audit", "scope": "packaging"}),
    )
    .await;
    let record_id = id_of(&record);

    let (status, body) = detail(&app, &other, "AuditCase", &record_id).await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "OBJECT_RECORD_NOT_FOUND");

    let (status, body) = send(
        &app,
        Req::get("/api/v1/objects/AuditCase/records").token(&other),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["total"], 0);

    let (status, body) = transition(
        &app,
        &other,
        "AuditCase",
        &record_id,
        json!({"to_state": "IN_PROGRESS", "reason": "cross tenant"}),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_dry_run_creates_and_transitions_nothing() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = create(
        &app,
        &qa,
        "RiskItem",
        json!({
            "title": "Allergen cross contact",
            "category": "FOOD_SAFETY",
            "severity": "MAJOR",
            "dry_run": true
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["dry_run"], true);

    let (status, body) = send(
        &app,
        Req::get("/api/v1/objects/RiskItem/records").token(&qa),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["total"], 0);

    app.cleanup().await;
}
