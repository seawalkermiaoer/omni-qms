//! Real PostgreSQL tests: recovery after a network outage.
//!
//! Final plan section 6: timeouts, rejections, duplicate receipts, outage
//! recovery and manual fallback. A command that never reached the source system
//! must stay visible and replayable, a delivered command is never replayed, and
//! another tenant can neither see nor replay it.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};
use sqlx::Row;

async fn source_fact(app: &TestApp, system: &str, record_id: &str) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": system,
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": "2026-12-01T08:00:00Z",
                "unit": "cfu_per_25g",
                "payload": {
                    "test_code": "MICRO-01",
                    "method_version": "M-1",
                    "spec_version": "SPEC-1",
                    "status": "ABNORMAL",
                    "value": 42
                },
                "sync_run_id": "SYNC-OUTAGE-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source fact: {created}");
    created
}

/// Issues a hold command and returns its outbox message id.
async fn undelivered_command(app: &TestApp, suffix: &str) -> String {
    let token = qa_token(app).await;
    let lims = source_fact(app, "LIMS", &format!("LIMS-OUTAGE-{suffix}")).await;
    let (status, event) = send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": lims["id"].as_str().unwrap(),
                "rule_id": "RULE_INSPECTION_ABNORMAL",
                "severity": "MAJOR",
                "title": "Synthetic abnormal inspection result",
                "description": "deterministic rule fired on linked LIMS evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "from-source: {event}");

    let (status, containment) = send(
        app,
        Req::post("/api/v1/containment-actions")
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "event_id": event["id"].as_str().unwrap(),
                "action_type": "LOT_HOLD",
                "hold_reason": "MICROBIOLOGICAL",
                "target_source_system": "WMS",
                "target_ref": "LOT-2026-0001",
                "target_version": "1",
                "authorization_basis": {"kind": "HUMAN_DECISION", "reference": "QA-DECISION-0001"},
                "quantity": 100,
                "unit": "kg",
                "deadline_at": "2027-01-01T00:00:00Z",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "hold command: {containment}");
    containment["outbox_message_id"]
        .as_str()
        .expect("outbox message id")
        .to_string()
}

#[tokio::test]
async fn an_undelivered_command_stays_visible_after_an_outage() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let outbox_id = undelivered_command(&app, "0001").await;

    let (status, listed) = send(&app, Req::get("/api/v1/outbox").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let items = listed["items"].as_array().expect("items");
    let message = items
        .iter()
        .find(|item| item["id"] == outbox_id.as_str())
        .unwrap_or_else(|| panic!("the undelivered command must be listed: {listed}"));
    assert_eq!(message["status"], "PENDING", "{message}");
    assert_eq!(message["attempts"], 0, "{message}");
    assert!(message["cloudevent"]["type"].is_string(), "{message}");
    assert!(message["created_at"].is_string(), "{message}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_undelivered_command_can_be_replayed_and_the_replay_is_audited() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let outbox_id = undelivered_command(&app, "0002").await;

    let (status, replayed) = send(
        &app,
        Req::post(&format!("/api/v1/outbox/{outbox_id}/replay"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"reason": "源系统断网，指令未送达", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replayed}");
    assert_eq!(replayed["status"], "PENDING", "{replayed}");
    assert_eq!(replayed["attempts"], 1, "{replayed}");

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=50").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{audit}");
    assert!(
        audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["action"] == "OUTBOX_REPLAYED"),
        "the replay must be audited: {audit}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_delivered_command_is_never_replayed() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let outbox_id = undelivered_command(&app, "0003").await;

    sqlx::query(
        "UPDATE outbox_messages SET status = 'PUBLISHED', published_at = now() WHERE id = $1::uuid",
    )
    .bind(&outbox_id)
    .execute(&app.admin_pool)
    .await
    .expect("simulate delivery");

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/outbox/{outbox_id}/replay"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"reason": "重复下发", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "OUTBOX_ALREADY_PUBLISHED", "{body}");

    app.cleanup().await;
}

#[tokio::test]
async fn another_tenant_can_neither_see_nor_replay_a_command() {
    let app = create_app().await;
    let outbox_id = undelivered_command(&app, "0004").await;
    let token_b = tenant_b_token(&app).await;

    let (status, listed) = send(&app, Req::get("/api/v1/outbox").token(&token_b)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert!(
        listed["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item["id"] != outbox_id.as_str()),
        "another tenant must not see the command: {listed}"
    );

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/outbox/{outbox_id}/replay"))
            .token(&token_b)
            .idem(&idem_key())
            .body(json!({"reason": "越权重放", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "OUTBOX_MESSAGE_NOT_FOUND", "{body}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_outbox_message_is_never_replayed_without_a_reason() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let outbox_id = undelivered_command(&app, "0005").await;

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/outbox/{outbox_id}/replay"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "VALIDATION_FAILED", "{body}");
    assert_error_shape(&body);

    let attempts: i32 = sqlx::query("SELECT attempts FROM outbox_messages WHERE id = $1::uuid")
        .bind(&outbox_id)
        .fetch_one(&app.admin_pool)
        .await
        .expect("read attempts")
        .get("attempts");
    assert_eq!(attempts, 0, "a refused replay must not count as an attempt");

    app.cleanup().await;
}
