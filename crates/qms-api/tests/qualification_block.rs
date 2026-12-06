//! Real PostgreSQL tests: final plan section 7.1 approval blocking.
//!
//! An expired licence, a revoked authority or a position mismatch must not only
//! raise an alarm; the person it is about must be blocked from signing, closing,
//! releasing, starting a recall and approving effectiveness until the finding is
//! resolved. Another authorised human is never affected, and a finding that
//! cannot be tied to a person blocks nobody.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};
use sqlx::Row;

async fn fact(app: &TestApp, token: &str, system: &str, record_id: &str, payload: Value) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "source_system": system,
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": "2026-12-01T08:00:00Z",
                "unit": "n/a",
                "payload": payload,
                "sync_run_id": "SYNC-QUAL-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source fact: {created}");
    created
}

async fn event_from_rule(
    app: &TestApp,
    token: &str,
    record_id: &str,
    rule_id: &str,
    title: &str,
) -> Value {
    let (status, event) = send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": record_id,
                "rule_id": rule_id,
                "severity": "MAJOR",
                "title": title,
                "description": "deterministic qualification rule fired on linked evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "from-source: {event}");
    event
}

fn expired_licence(subject: &str) -> Value {
    json!({
        "subject_ref": subject,
        "licence_no": "LIC-2026-0001",
        "expires_at": "2026-01-01T00:00:00Z",
        "as_of": "2026-12-01T00:00:00Z"
    })
}

async fn sign(app: &TestApp, token: &str, event_id: &str, password: &str) -> (StatusCode, Value) {
    send(
        app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "password": password,
                "signing_meaning": "REVIEW",
                "dry_run": false
            })),
    )
    .await
}

async fn signature_count(app: &TestApp, event_id: &str) -> i64 {
    sqlx::query("SELECT count(*) AS total FROM signatures WHERE object_id = $1::uuid")
        .bind(event_id)
        .fetch_one(&app.admin_pool)
        .await
        .expect("count signatures")
        .get("total")
}

#[tokio::test]
async fn an_expired_licence_blocks_that_person_from_signing() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = fact(
        &app,
        SOURCE_B_TOKEN,
        "ERP",
        "ERP-QUAL-0001",
        expired_licence(QA_EMAIL),
    )
    .await;
    let event = event_from_rule(
        &app,
        SOURCE_B_TOKEN,
        record["id"].as_str().unwrap(),
        "RULE_LICENSE_EXPIRED",
        "证照过期",
    )
    .await;
    assert_eq!(event["subject_ref"], json!(QA_EMAIL), "{event}");
    assert_eq!(
        event["subject_actor_id"],
        json!(QA_ACTOR_ID.to_string()),
        "{event}"
    );

    let event_id = event["id"].as_str().unwrap().to_string();

    // The list endpoint renders the same shape and must not break on the
    // subject columns.
    let (status, listed) = send(&app, Req::get("/api/v1/events?limit=50").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let item = listed["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == event_id.as_str())
        .unwrap_or_else(|| panic!("the event must be listed: {listed}"));
    assert_eq!(item["subject_ref"], json!(QA_EMAIL), "{item}");

    let (status, body) = sign(&app, &token, &event_id, QA_PASSWORD).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "ACTOR_QUALIFICATION_BLOCKED", "{body}");
    assert_error_shape(&body);
    assert_eq!(
        body["details"]["findings"][0]["rule_id"],
        json!("RULE_LICENSE_EXPIRED"),
        "{body}"
    );
    assert_eq!(
        signature_count(&app, &event_id).await,
        0,
        "a blocked approval must not leave a signature"
    );

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=200").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{audit}");
    assert!(
        audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["action"] == "SECURITY_QUALIFICATION_BLOCKED"),
        "the refusal must be security audited: {audit}"
    );

    let (status, blocks) = send(&app, Req::get("/api/v1/qualification/blocks").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{blocks}");
    assert_eq!(blocks["blocked"], json!(true), "{blocks}");
    assert_eq!(
        blocks["findings"][0]["rule_id"],
        json!("RULE_LICENSE_EXPIRED"),
        "{blocks}"
    );

    // Another authorised human is never affected by someone else's finding.
    let director = director_token(&app).await;
    let (status, signed) = sign(&app, &director, &event_id, DIRECTOR_PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{signed}");
    assert_eq!(signed["signature"]["signer_kind"], json!("HUMAN"));

    let (status, director_blocks) = send(
        &app,
        Req::get("/api/v1/qualification/blocks").token(&director),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{director_blocks}");
    assert_eq!(
        director_blocks["blocked"],
        json!(false),
        "{director_blocks}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn resolving_the_finding_restores_the_person() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = fact(
        &app,
        SOURCE_B_TOKEN,
        "HR",
        "HR-QUAL-0002",
        json!({"subject_ref": QA_EMAIL, "authority_status": "REVOKED"}),
    )
    .await;
    let event = event_from_rule(
        &app,
        SOURCE_B_TOKEN,
        record["id"].as_str().unwrap(),
        "RULE_AUTHORITY_REVOKED",
        "授权被撤销",
    )
    .await;
    let event_id = event["id"].as_str().unwrap().to_string();

    let (status, body) = sign(&app, &token, &event_id, QA_PASSWORD).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "ACTOR_QUALIFICATION_BLOCKED", "{body}");

    sqlx::query(
        "UPDATE quality_events SET status = 'CLOSED', closed_at = now() WHERE id = $1::uuid",
    )
    .bind(&event_id)
    .execute(&app.admin_pool)
    .await
    .expect("resolve the finding");

    let (status, signed) = sign(&app, &token, &event_id, QA_PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{signed}");

    let (status, blocks) = send(&app, Req::get("/api/v1/qualification/blocks").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{blocks}");
    assert_eq!(blocks["blocked"], json!(false), "{blocks}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_process_finding_about_the_same_person_never_blocks() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = fact(
        &app,
        SOURCE_TOKEN,
        "MES",
        "MES-QUAL-0003",
        json!({"subject_ref": QA_EMAIL, "gap_seconds": 7200, "max_gap_seconds": 900}),
    )
    .await;
    let event = event_from_rule(
        &app,
        SOURCE_TOKEN,
        record["id"].as_str().unwrap(),
        "RULE_DATA_GAP",
        "监测断流",
    )
    .await;
    assert_eq!(event["subject_ref"], json!(QA_EMAIL), "{event}");
    let event_id = event["id"].as_str().unwrap().to_string();

    let (status, signed) = sign(&app, &token, &event_id, QA_PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{signed}");

    let (status, blocks) = send(&app, Req::get("/api/v1/qualification/blocks").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{blocks}");
    assert_eq!(blocks["blocked"], json!(false), "{blocks}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_finding_that_names_nobody_blocks_nobody() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = fact(
        &app,
        SOURCE_B_TOKEN,
        "ERP",
        "ERP-QUAL-0004",
        expired_licence("unknown.person@example.test"),
    )
    .await;
    let event = event_from_rule(
        &app,
        SOURCE_B_TOKEN,
        record["id"].as_str().unwrap(),
        "RULE_LICENSE_EXPIRED",
        "证照过期（未知人员）",
    )
    .await;
    assert_eq!(
        event["subject_ref"],
        json!("unknown.person@example.test"),
        "{event}"
    );
    assert!(event["subject_actor_id"].is_null(), "{event}");
    let event_id = event["id"].as_str().unwrap().to_string();

    let (status, signed) = sign(&app, &token, &event_id, QA_PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{signed}");

    app.cleanup().await;
}

#[tokio::test]
async fn the_blocked_person_may_not_resolve_their_own_finding() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = fact(
        &app,
        SOURCE_B_TOKEN,
        "ERP",
        "ERP-QUAL-0006",
        expired_licence(QA_EMAIL),
    )
    .await;
    let event = event_from_rule(
        &app,
        SOURCE_B_TOKEN,
        record["id"].as_str().unwrap(),
        "RULE_LICENSE_EXPIRED",
        "证照过期",
    )
    .await;
    let event_id = event["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"to_state": "CANCELLED", "reason": "自行解除", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        error_code(&body),
        "QUALIFICATION_SELF_RESOLUTION_FORBIDDEN",
        "{body}"
    );
    assert_error_shape(&body);

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=200").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{audit}");
    assert!(
        audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["action"] == "SECURITY_QUALIFICATION_SELF_RESOLUTION"),
        "the attempt must be security audited: {audit}"
    );

    // Someone else may resolve it, and the person is unblocked afterwards.
    let director = director_token(&app).await;
    let (status, resolved) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(&director)
            .idem(&idem_key())
            .body(json!({"to_state": "CANCELLED", "reason": "已核实证照续期", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resolved}");

    let (status, signed) = sign(&app, &token, &event_id, QA_PASSWORD).await;
    assert_eq!(status, StatusCode::OK, "{signed}");

    app.cleanup().await;
}

#[tokio::test]
async fn the_rule_of_a_qualification_finding_may_never_be_rewritten() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = fact(
        &app,
        SOURCE_B_TOKEN,
        "ERP",
        "ERP-QUAL-0007",
        expired_licence(QA_EMAIL),
    )
    .await;
    let event = event_from_rule(
        &app,
        SOURCE_B_TOKEN,
        record["id"].as_str().unwrap(),
        "RULE_LICENSE_EXPIRED",
        "证照过期",
    )
    .await;
    let event_id = event["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        &app,
        Req::patch(&format!("/api/v1/events/{event_id}"))
            .token(&token)
            .if_match(1)
            .idem(&idem_key())
            .body(json!({
                "changes": {"rule_id": "RULE_DATA_GAP"},
                "reason_for_change": "改掉规则以解除阻断",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "QUALIFICATION_RULE_IMMUTABLE", "{body}");

    let (status, blocked) = sign(&app, &token, &event_id, QA_PASSWORD).await;
    assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
    assert_eq!(
        error_code(&blocked),
        "ACTOR_QUALIFICATION_BLOCKED",
        "{blocked}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn another_tenant_is_never_blocked_by_a_foreign_finding() {
    let app = create_app().await;
    let token_b = tenant_b_token(&app).await;

    let record = fact(
        &app,
        SOURCE_B_TOKEN,
        "ERP",
        "ERP-QUAL-0005",
        expired_licence(QA_EMAIL),
    )
    .await;
    event_from_rule(
        &app,
        SOURCE_B_TOKEN,
        record["id"].as_str().unwrap(),
        "RULE_LICENSE_EXPIRED",
        "证照过期",
    )
    .await;

    let (status, blocks) = send(
        &app,
        Req::get("/api/v1/qualification/blocks").token(&token_b),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{blocks}");
    assert_eq!(blocks["blocked"], json!(false), "{blocks}");
    assert_eq!(blocks["findings"], json!([]), "{blocks}");

    app.cleanup().await;
}
