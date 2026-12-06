//! Real PostgreSQL tests: the on-site manual fallback for containment.
//!
//! Final plan sections 3 and 6: when a command never reaches the source system,
//! an authorized human attests the actual on-site state. The attestation needs a
//! reason and evidence, it is audited, an agent may never record it, and it
//! never downgrades a verified hold.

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
                "sync_run_id": "SYNC-FALLBACK-001",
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
    let fact = source_fact(app, &format!("LIMS-FALLBACK-{suffix}")).await;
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
        fact["id"].as_str().unwrap().to_string(),
        event["id"].as_str().unwrap().to_string(),
    )
}

fn fallback_body(evidence_id: &str, reason: &str, actual_state: &str) -> Value {
    json!({
        "reason": reason,
        "actual_state": actual_state,
        "evidence": [{
            "ref_type": "SOURCE_RECORD_VERSION",
            "ref_id": evidence_id,
            "version": "1"
        }],
        "dry_run": false
    })
}

async fn hold_status(app: &TestApp, token: &str, action_id: &str) -> String {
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
        ["status"]
        .as_str()
        .expect("status")
        .to_string()
}

#[tokio::test]
async fn an_on_site_fallback_verifies_a_hold_and_is_audited() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (action_id, evidence_id, _) = pending_hold(&app, &token, "0001").await;

    let (status, body) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/manual-fallback"
        ))
        .token(&token)
        .idem(&idem_key())
        .body(fallback_body(
            &evidence_id,
            "源系统断网，现场已贴封条并拍照留存",
            "HELD",
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["status"], "VERIFIED", "{body}");
    assert_eq!(body["previous_status"], "PENDING", "{body}");

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=100").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{audit}");
    assert!(
        audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["action"] == "CONTAINMENT_MANUAL_FALLBACK"),
        "the fallback must be audited: {audit}"
    );

    // A manual fallback is not a source receipt.
    let acks: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM containment_acks WHERE tenant_id = $1 AND action_id = $2::uuid",
    )
    .bind(TENANT_A)
    .bind(&action_id)
    .fetch_one(&app.admin_pool)
    .await
    .expect("count acks");
    assert_eq!(acks, 0, "a manual fallback must not fake a source receipt");

    app.cleanup().await;
}

#[tokio::test]
async fn an_on_site_fallback_without_a_reason_or_evidence_is_refused() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (action_id, evidence_id, _) = pending_hold(&app, &token, "0002").await;

    let mut without_reason = fallback_body(&evidence_id, "现场已冻结", "HELD");
    without_reason["reason"] = json!("   ");
    let (status, body) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/manual-fallback"
        ))
        .token(&token)
        .idem(&idem_key())
        .body(without_reason),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        error_code(&body),
        "CONTAINMENT_FALLBACK_REQUIRES_REASON",
        "{body}"
    );

    let mut without_evidence = fallback_body(&evidence_id, "现场已冻结", "HELD");
    without_evidence["evidence"] = json!([]);
    let (status, body) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/manual-fallback"
        ))
        .token(&token)
        .idem(&idem_key())
        .body(without_evidence),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(
        error_code(&body),
        "CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE",
        "{body}"
    );

    assert_eq!(
        hold_status(&app, &token, &action_id).await,
        "PENDING",
        "a refused fallback must not move the hold"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn an_agent_may_never_record_an_on_site_fallback() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (action_id, evidence_id, _) = pending_hold(&app, &token, "0003").await;

    let (status, body) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/manual-fallback"
        ))
        .token(AGENT_TOKEN)
        .idem(&idem_key())
        .body(fallback_body(&evidence_id, "智能体声称现场已冻结", "HELD")),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        hold_status(&app, &token, &action_id).await,
        "PENDING",
        "an agent must not move the hold"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn an_on_site_fallback_never_downgrades_a_verified_hold() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (action_id, evidence_id, _) = pending_hold(&app, &token, "0004").await;

    let (status, verified) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/manual-fallback"
        ))
        .token(&token)
        .idem(&idem_key())
        .body(fallback_body(&evidence_id, "现场已冻结", "HELD")),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{verified}");

    let (status, body) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/manual-fallback"
        ))
        .token(&token)
        .idem(&idem_key())
        .body(fallback_body(&evidence_id, "事后改口", "NOT_HELD")),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "CONTAINMENT_ALREADY_VERIFIED", "{body}");
    assert_eq!(
        hold_status(&app, &token, &action_id).await,
        "VERIFIED",
        "a verified hold stays verified"
    );

    app.cleanup().await;
}
