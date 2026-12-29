//! Final plan section 7.8 against real PostgreSQL: contract manufacturing.
//!
//! Both parties stay separate authorities, each confirms for itself and keeps
//! its own copy, the statutory report is due ten working days after a contract
//! or related change and goes to each party's own county regulator, a contract
//! can never move the statutory recall responsibility and the label duty of
//! order 113 can never be deferred to the food label order 100.

mod common;

use common::*;
use serde_json::{json, Value};

fn agreement_body(reference: &str) -> Value {
    json!({
        "agreement_ref": reference,
        "product_ref": "PROD-CM-1",
        "quality_agreement_ref": "QA-2026-0001",
        "contracted_at": "2026-11-20T08:00:00Z",
        "principal": { "party_ref": "ENT-PRINCIPAL-A", "actor_id": DIRECTOR_ACTOR_ID.to_string() },
        "contractor": { "party_ref": "ENT-CONTRACTOR-B", "actor_id": QA_ACTOR_ID.to_string() },
        "dry_run": false
    })
}

async fn create_agreement(
    app: &TestApp,
    token: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/contract-manufacturing/agreements")
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn agreement(app: &TestApp, token: &str, id: &str) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::get(&format!("/api/v1/contract-manufacturing/agreements/{id}")).token(token),
    )
    .await
}

async fn confirm(
    app: &TestApp,
    token: &str,
    id: &str,
    party_role: &str,
    retained_copy_ref: &str,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!(
            "/api/v1/contract-manufacturing/agreements/{id}/confirmations"
        ))
        .token(token)
        .idem(&idem_key())
        .body(json!({
            "party_role": party_role,
            "retained_copy_ref": retained_copy_ref,
            "dry_run": false
        })),
    )
    .await
}

async fn add_evidence(
    app: &TestApp,
    token: &str,
    id: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!(
            "/api/v1/contract-manufacturing/agreements/{id}/evidence"
        ))
        .token(token)
        .idem(&idem_key())
        .body(body),
    )
    .await
}

async fn create_obligation(
    app: &TestApp,
    token: &str,
    id: &str,
    body: Value,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!(
            "/api/v1/contract-manufacturing/agreements/{id}/report-obligations"
        ))
        .token(token)
        .idem(&idem_key())
        .body(body),
    )
    .await
}

async fn submit_report(
    app: &TestApp,
    token: &str,
    obligation_id: &str,
    report_ref: &str,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!(
            "/api/v1/contract-manufacturing/report-obligations/{obligation_id}/submit"
        ))
        .token(token)
        .idem(&idem_key())
        .body(json!({ "report_ref": report_ref, "dry_run": false })),
    )
    .await
}

fn obligation_body(party_role: &str, regulator: &str, change_at: &str) -> Value {
    json!({
        "party_role": party_role,
        "regulator_ref": regulator,
        "change_kind": "CONTRACT_CHANGE",
        "change_at": change_at,
        "holidays": [],
        "dry_run": false
    })
}

async fn seeded_agreement(app: &TestApp, director: &str) -> String {
    let (status, body) = create_agreement(app, director, agreement_body("CM-2026-0001")).await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    body["id"].as_str().expect("agreement id").to_string()
}

#[tokio::test]
async fn only_a_human_may_bind_parties_and_a_party_must_be_a_real_actor() {
    let app = create_app().await;
    let director = director_token(&app).await;
    let operator = login(&app, OPERATOR_EMAIL, OPERATOR_PASSWORD).await;

    let (status, body) = create_agreement(&app, AGENT_TOKEN, agreement_body("CM-AGENT")).await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_G3_REJECTED");
    assert_error_shape(&body);

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=200").token(&director)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(
        audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["action"] == "SECURITY_AGENT_G3_REJECTED"),
        "an agent trying to bind parties must be security audited: {audit}"
    );

    let (status, body) = create_agreement(&app, SOURCE_TOKEN, agreement_body("CM-SOURCE")).await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "SYSTEM_NOT_PERMITTED");

    let (status, body) = create_agreement(&app, &operator, agreement_body("CM-OPERATOR")).await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "INSUFFICIENT_GATE");

    // An agent may never be bound as a party.
    let mut agent_party = agreement_body("CM-AGENT-PARTY");
    agent_party["contractor"]["actor_id"] = json!(AGENT_ACTOR_ID.to_string());
    let (status, body) = create_agreement(&app, &director, agent_party).await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "PARTY_ACTOR_NOT_PERMITTED");

    // One actor can never represent both parties.
    let mut same_actor = agreement_body("CM-SAME-ACTOR");
    same_actor["contractor"]["actor_id"] = json!(DIRECTOR_ACTOR_ID.to_string());
    let (status, body) = create_agreement(&app, &director, same_actor).await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "PARTY_ACTOR_CONFLICT");

    let (status, created) = create_agreement(&app, &director, agreement_body("CM-2026-0001")).await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{created}");
    assert_eq!(created["status"], "DRAFT");
    assert_eq!(created["recall_responsible_party"], "PRINCIPAL");

    app.cleanup().await;
}

#[tokio::test]
async fn each_party_confirms_for_itself_and_keeps_its_own_copy() {
    let app = create_app().await;
    let director = director_token(&app).await;
    let qa = qa_token(&app).await;
    let id = seeded_agreement(&app, &director).await;

    // The principal may not confirm on behalf of the contractor.
    let (status, body) = confirm(&app, &director, &id, "CONTRACTOR", "COPY-B").await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "PARTY_ROLE_NOT_BOUND");
    assert_error_shape(&body);

    let (status, body) = confirm(&app, &director, &id, "PRINCIPAL", "COPY-A-1").await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    assert_eq!(body["party_role"], "PRINCIPAL");
    assert_eq!(body["retained_copy_ref"], "COPY-A-1");

    // A confirmation can never be repeated or rewritten.
    let (status, body) = confirm(&app, &director, &id, "PRINCIPAL", "COPY-A-2").await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "PARTY_ALREADY_CONFIRMED");

    let (status, detail) = agreement(&app, &director, &id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert_eq!(detail["both_parties_confirmed"], json!(false));
    assert_eq!(detail["status"], "DRAFT");

    let (status, body) = confirm(&app, &qa, &id, "CONTRACTOR", "COPY-B-1").await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    let (status, detail) = agreement(&app, &director, &id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert_eq!(detail["both_parties_confirmed"], json!(true));
    assert_eq!(detail["status"], "CONFIRMED");

    let confirmations = detail["confirmations"].as_array().expect("confirmations");
    assert_eq!(confirmations.len(), 2, "each party keeps its own copy");
    let principal = confirmations
        .iter()
        .find(|item| item["party_role"] == "PRINCIPAL")
        .expect("principal confirmation");
    let contractor = confirmations
        .iter()
        .find(|item| item["party_role"] == "CONTRACTOR")
        .expect("contractor confirmation");
    assert_eq!(principal["retained_copy_ref"], "COPY-A-1");
    assert_eq!(contractor["retained_copy_ref"], "COPY-B-1");
    assert_ne!(principal["actor_id"], contractor["actor_id"]);

    app.cleanup().await;
}

#[tokio::test]
async fn a_contract_can_never_move_the_statutory_recall_responsibility() {
    let app = create_app().await;
    let director = director_token(&app).await;

    let mut body = agreement_body("CM-RECALL-CLAIM");
    body["contractual_recall_party"] = json!("CONTRACTOR");
    let (status, created) = create_agreement(&app, &director, body).await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{created}");

    let id = created["id"].as_str().expect("id").to_string();
    let (status, detail) = agreement(&app, &director, &id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");

    // The claim is recorded so it can be traced, but it is never honoured.
    assert_eq!(detail["contractual_recall_party"], "CONTRACTOR");
    assert_eq!(detail["recall_responsible_party"], "PRINCIPAL");
    assert_eq!(detail["contractual_recall_claim_honoured"], json!(false));

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=200").token(&director)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let entry = audit["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["action"] == "CONTRACT_AGREEMENT_REGISTERED")
        .expect("the registration must be audited");
    assert_eq!(entry["payload"]["statutory_recall_party"], "PRINCIPAL");
    assert_eq!(entry["payload"]["contractual_recall_party"], "CONTRACTOR");

    app.cleanup().await;
}

#[tokio::test]
async fn the_current_label_duty_cannot_be_deferred_to_the_100_order() {
    let app = create_app().await;
    let director = director_token(&app).await;
    let operator = login(&app, OPERATOR_EMAIL, OPERATOR_PASSWORD).await;
    let id = seeded_agreement(&app, &director).await;

    // Only a bound party may file evidence for the agreement.
    let (status, body) = add_evidence(
        &app,
        &operator,
        &id,
        json!({
            "evidence_kind": "PARTY_QUALIFICATION",
            "ref_id": "LIC-001",
            "version": "1",
            "dry_run": false
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "PARTY_NOT_BOUND");

    // Order 113 is in force since 2026-12-01, so it can never be deferred.
    let (status, body) = add_evidence(
        &app,
        &director,
        &id,
        json!({
            "evidence_kind": "LABEL_REVIEW_VERSION",
            "ref_id": "LABEL-001",
            "version": "1",
            "duty_basis": "100号令",
            "dry_run": false
        }),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "LABEL_DUTY_CANNOT_BE_DEFERRED");

    let (status, body) = add_evidence(
        &app,
        &director,
        &id,
        json!({
            "evidence_kind": "LABEL_REVIEW_VERSION",
            "ref_id": "LABEL-001",
            "version": "1",
            "duty_basis": "113号令",
            "dry_run": false
        }),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    assert_eq!(body["party_role"], "PRINCIPAL");
    assert_eq!(body["duty_basis"], "113号令");

    let (status, detail) = agreement(&app, &director, &id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert_eq!(detail["label_duty_basis"], "113号令");
    assert_eq!(detail["evidence"].as_array().expect("evidence").len(), 1);

    app.cleanup().await;
}

#[tokio::test]
async fn a_report_is_due_ten_working_days_after_the_change_for_each_partys_own_regulator() {
    let app = create_app().await;
    let director = director_token(&app).await;
    let id = seeded_agreement(&app, &director).await;

    let (status, principal) = create_obligation(
        &app,
        &director,
        &id,
        obligation_body("PRINCIPAL", "REG-CN-A", "2026-12-01T08:00:00Z"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{principal}");
    assert_eq!(principal["due_at"], "2026-12-15T23:59:59Z");
    let due = chrono::DateTime::parse_from_rfc3339("2026-12-15T23:59:59Z").unwrap();
    assert_eq!(
        principal["status"],
        if chrono::Utc::now() > due {
            "OVERDUE"
        } else {
            "PENDING"
        }
    );
    assert_eq!(principal["working_days"], json!(10));

    let (status, contractor) = create_obligation(
        &app,
        &director,
        &id,
        obligation_body("CONTRACTOR", "REG-CN-B", "2026-12-01T08:00:00Z"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{contractor}");
    assert_eq!(contractor["due_at"], "2026-12-15T23:59:59Z");

    let (status, detail) = agreement(&app, &director, &id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    let obligations = detail["report_obligations"]
        .as_array()
        .expect("report obligations");
    assert_eq!(obligations.len(), 2);
    assert_eq!(
        detail["parties_without_report_obligation"],
        json!([]),
        "both parties must carry their own report task"
    );
    let regulators: Vec<&str> = obligations
        .iter()
        .map(|item| item["regulator_ref"].as_str().unwrap_or_default())
        .collect();
    assert!(regulators.contains(&"REG-CN-A"));
    assert!(regulators.contains(&"REG-CN-B"));

    // A holiday configured for the tenant pushes the deadline out.
    let mut holiday_body = obligation_body("PRINCIPAL", "REG-CN-A", "2026-12-01T08:00:00Z");
    holiday_body["change_kind"] = json!("QUALITY_AGREEMENT_CHANGE");
    holiday_body["holidays"] = json!(["2026-12-08"]);
    let (status, shifted) = create_obligation(&app, &director, &id, holiday_body).await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{shifted}");
    assert_eq!(shifted["due_at"], "2026-12-16T23:59:59Z");

    app.cleanup().await;
}

#[tokio::test]
async fn a_report_is_overdue_only_after_the_deadline_and_is_recorded_once() {
    let app = create_app().await;
    let director = director_token(&app).await;
    let qa = qa_token(&app).await;
    let id = seeded_agreement(&app, &director).await;

    let (status, obligation) = create_obligation(
        &app,
        &director,
        &id,
        obligation_body("PRINCIPAL", "REG-CN-A", "2026-01-05T08:00:00Z"),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{obligation}");
    assert_eq!(obligation["due_at"], "2026-01-19T23:59:59Z");
    assert_eq!(obligation["status"], "OVERDUE");
    let obligation_id = obligation["id"].as_str().expect("id").to_string();

    // An agent may never file a regulatory report.
    let (status, body) = submit_report(&app, AGENT_TOKEN, &obligation_id, "RPT-AGENT").await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_G3_REJECTED");

    let (status, body) = submit_report(&app, SOURCE_TOKEN, &obligation_id, "RPT-SOURCE").await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "SYSTEM_NOT_PERMITTED");

    // The contractor may not file the principal's report.
    let (status, body) = submit_report(&app, &qa, &obligation_id, "RPT-WRONG").await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "PARTY_ROLE_NOT_BOUND");

    let (status, body) = submit_report(&app, &director, &obligation_id, "RPT-2026-0001").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "REPORTED");
    assert_eq!(body["report_ref"], "RPT-2026-0001");
    assert!(body["reported_at"].is_string());

    // A filed report can never be filed again.
    let (status, body) = submit_report(&app, &director, &obligation_id, "RPT-2026-0002").await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "REGULATORY_REPORT_ALREADY_SUBMITTED");

    let (status, list) = send(
        &app,
        Req::get("/api/v1/contract-manufacturing/report-obligations?limit=50").token(&director),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{list}");
    let filed = list["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == obligation_id.as_str())
        .expect("the obligation must stay traceable");
    assert_eq!(filed["status"], "REPORTED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_party_binding_never_leaks_across_tenants() {
    let app = create_app().await;
    let director = director_token(&app).await;
    let other = tenant_b_token(&app).await;
    let id = seeded_agreement(&app, &director).await;

    let (status, body) = agreement(&app, &other, &id).await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_AGREEMENT_NOT_FOUND");
    assert_error_shape(&body);

    let (status, list) = send(
        &app,
        Req::get("/api/v1/contract-manufacturing/agreements?limit=50").token(&other),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{list}");
    assert!(
        list["items"].as_array().expect("items").is_empty(),
        "tenant B must never see another tenant's agreements: {list}"
    );

    // Confirming a foreign agreement is a 404, never a partial write.
    let (status, body) = confirm(&app, &other, &id, "PRINCIPAL", "COPY-X").await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_AGREEMENT_NOT_FOUND");

    app.cleanup().await;
}
