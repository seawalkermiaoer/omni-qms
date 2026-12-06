//! Real PostgreSQL tests: bounded outbox delivery, dead letters and replay.
//!
//! Final plan section 3: delivery keeps a persistent checkpoint, retries a
//! bounded number of times and then dead-letters the message instead of
//! retrying forever. A delivered command is never attempted again, a dead letter
//! is never retried automatically, and only a human replay gives it a fresh
//! budget.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};

async fn source_fact(app: &TestApp, record_id: &str) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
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
                "sync_run_id": "SYNC-DELIVERY-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source fact: {created}");
    created
}

/// Issues a hold command and returns its outbox message id.
async fn undelivered_command(app: &TestApp, token: &str, suffix: &str) -> String {
    let lims = source_fact(app, &format!("LIMS-DELIVERY-{suffix}")).await;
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
            .token(token)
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

async fn attempt(
    app: &TestApp,
    token: &str,
    outbox_id: &str,
    outcome: &str,
) -> (StatusCode, Value) {
    send(
        app,
        Req::post(&format!("/api/v1/outbox/{outbox_id}/delivery-attempt"))
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "outcome": outcome,
                "detail": "连接器返回的结果",
                "dry_run": false
            })),
    )
    .await
}

#[tokio::test]
async fn a_failed_delivery_is_bounded_and_the_message_is_dead_lettered() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let outbox_id = undelivered_command(&app, &token, "0001").await;

    for expected in 1..=4 {
        let (status, body) = attempt(&app, &token, &outbox_id, "FAILED").await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["status"], "PENDING", "{body}");
        assert_eq!(body["attempts"], expected, "{body}");
        assert_eq!(body["max_attempts"], 5, "{body}");
    }

    let (status, dead) = attempt(&app, &token, &outbox_id, "FAILED").await;
    assert_eq!(status, StatusCode::OK, "{dead}");
    assert_eq!(dead["status"], "DEAD_LETTER", "{dead}");
    assert_eq!(dead["attempts"], 5, "{dead}");

    let (status, refused) = attempt(&app, &token, &outbox_id, "FAILED").await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(error_code(&refused), "OUTBOX_DEAD_LETTERED", "{refused}");

    let (status, listed) = send(&app, Req::get("/api/v1/outbox").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let message = listed["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == outbox_id.as_str())
        .unwrap_or_else(|| panic!("the command must be listed: {listed}"));
    assert_eq!(message["status"], "DEAD_LETTER", "{message}");
    assert_eq!(message["attempts"], 5, "{message}");
    assert_eq!(message["last_error"], "连接器返回的结果", "{message}");

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=100").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{audit}");
    assert!(
        audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["action"] == "OUTBOX_DELIVERY_ATTEMPT"),
        "every delivery attempt must be audited: {audit}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_delivered_command_is_never_attempted_again() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let outbox_id = undelivered_command(&app, &token, "0002").await;

    let (status, delivered) = attempt(&app, &token, &outbox_id, "DELIVERED").await;
    assert_eq!(status, StatusCode::OK, "{delivered}");
    assert_eq!(delivered["status"], "PUBLISHED", "{delivered}");
    assert_eq!(delivered["attempts"], 1, "{delivered}");
    assert!(delivered["published_at"].is_string(), "{delivered}");

    let (status, refused) = attempt(&app, &token, &outbox_id, "FAILED").await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        error_code(&refused),
        "OUTBOX_ALREADY_PUBLISHED",
        "{refused}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_human_replay_gives_a_dead_letter_a_fresh_budget() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let outbox_id = undelivered_command(&app, &token, "0003").await;

    for _ in 0..5 {
        let (status, body) = attempt(&app, &token, &outbox_id, "FAILED").await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    let (status, replayed) = send(
        &app,
        Req::post(&format!("/api/v1/outbox/{outbox_id}/replay"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"reason": "源系统恢复，人工重放", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replayed}");
    assert_eq!(replayed["status"], "PENDING", "{replayed}");
    assert_eq!(replayed["attempts"], 0, "{replayed}");

    let (status, retried) = attempt(&app, &token, &outbox_id, "FAILED").await;
    assert_eq!(status, StatusCode::OK, "{retried}");
    assert_eq!(retried["status"], "PENDING", "{retried}");
    assert_eq!(retried["attempts"], 1, "{retried}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_agent_may_never_record_a_delivery_attempt() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let outbox_id = undelivered_command(&app, &token, "0004").await;

    let (status, refused) = attempt(&app, AGENT_TOKEN, &outbox_id, "DELIVERED").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");

    let (status, listed) = send(&app, Req::get("/api/v1/outbox").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let message = listed["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == outbox_id.as_str())
        .unwrap_or_else(|| panic!("the command must be listed: {listed}"));
    assert_eq!(message["status"], "PENDING", "{message}");
    assert_eq!(message["attempts"], 0, "{message}");

    app.cleanup().await;
}
