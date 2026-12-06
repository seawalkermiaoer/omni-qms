//! Real PostgreSQL tests: command timeout escalation.
//!
//! Final plan sections 3, 6 and 7.4: a hold command that passes its deadline
//! without being verified must escalate — to the director while it is still
//! pending, to the owner once the source system merely acknowledged it — and a
//! verified or failed hold never escalates.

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
                "sync_run_id": "SYNC-ESCALATION-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source fact: {created}");
    created
}

/// Creates an event with a pending hold command and returns its ids.
async fn pending_hold(app: &TestApp, token: &str, suffix: &str) -> (String, String, String) {
    let fact = source_fact(app, &format!("LIMS-ESCALATION-{suffix}")).await;
    let (status, event) = send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": fact["id"].as_str().unwrap(),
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
    (
        containment["id"].as_str().unwrap().to_string(),
        containment["command_id"].as_str().unwrap().to_string(),
        fact["id"].as_str().unwrap().to_string(),
    )
}

async fn escalation_of(app: &TestApp, token: &str, action_id: &str) -> String {
    let (status, listed) = send(
        app,
        Req::get("/api/v1/containment-actions?limit=200").token(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    listed["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == action_id)
        .unwrap_or_else(|| panic!("containment action {action_id} must be listed: {listed}"))
        ["escalation"]
        .as_str()
        .unwrap_or_else(|| panic!("the escalation level must be visible: {listed}"))
        .to_string()
}

async fn make_overdue(app: &TestApp, action_id: &str) {
    sqlx::query(
        "UPDATE containment_actions
            SET deadline_at = now() - interval '1 hour'
          WHERE id = $1::uuid",
    )
    .bind(action_id)
    .execute(&app.admin_pool)
    .await
    .expect("move the deadline into the past");
}

#[tokio::test]
async fn an_overdue_pending_command_escalates_to_the_director() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (action_id, _, _) = pending_hold(&app, &token, "0001").await;

    assert_eq!(
        escalation_of(&app, &token, &action_id).await,
        "NONE",
        "a command inside its deadline must not escalate"
    );

    make_overdue(&app, &action_id).await;

    assert_eq!(
        escalation_of(&app, &token, &action_id).await,
        "DIRECTOR",
        "an overdue pending command must escalate to the director"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn an_overdue_acknowledged_command_escalates_to_the_owner_and_a_verified_hold_never_escalates(
) {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (action_id, command_id, evidence_id) = pending_hold(&app, &token, "0002").await;
    make_overdue(&app, &action_id).await;

    let (status, acked) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/source-ack"
        ))
        .token(SOURCE_TOKEN)
        .idem(&idem_key())
        .body(json!({
            "command_id": command_id,
            "target_version": "1",
            "source_system": "WMS",
            "status": "ACCEPTED",
            "actual_state": "UNKNOWN",
            "evidence": [{
                "ref_type": "SOURCE_RECORD_VERSION",
                "ref_id": evidence_id,
                "version": "1"
            }],
            "dry_run": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{acked}");
    assert_eq!(acked["status"], "ACKNOWLEDGED", "{acked}");
    assert_eq!(
        escalation_of(&app, &token, &action_id).await,
        "OWNER",
        "an acknowledged but unverified overdue command must escalate to the owner"
    );

    let (status, verified) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/manual-fallback"
        ))
        .token(&token)
        .idem(&idem_key())
        .body(json!({
            "reason": "源系统断网，现场已贴封条并拍照留存",
            "actual_state": "HELD",
            "evidence": [{
                "ref_type": "SOURCE_RECORD_VERSION",
                "ref_id": evidence_id,
                "version": "1"
            }],
            "dry_run": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{verified}");
    assert_eq!(
        escalation_of(&app, &token, &action_id).await,
        "NONE",
        "a verified hold must never escalate"
    );

    app.cleanup().await;
}
