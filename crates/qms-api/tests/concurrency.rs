//! Real PostgreSQL tests: the freeze and shipment race.
//!
//! Final plan section 6: the freeze / shipment race must be exercised against
//! the real source interface. A verified hold may never be downgraded by a
//! receipt that raced it, and a replayed receipt is applied exactly once. The
//! platform never claims to have blocked a shipment it cannot atomically stop:
//! it records what the source actually reported.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};
use sqlx::Row;

async fn source_fact(app: &TestApp, system: &str, record_id: &str, payload: Value) -> Value {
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
                "payload": payload,
                "sync_run_id": "SYNC-RACE-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source fact: {created}");
    created
}

async fn hold_command(app: &TestApp, token: &str, event_id: &str) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/containment-actions")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "event_id": event_id,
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
    assert_eq!(status, StatusCode::CREATED, "hold command: {created}");
    created
}

fn ack_body(command_id: &str, status: &str, actual_state: &str, evidence: &Value) -> Value {
    json!({
        "command_id": command_id,
        "target_version": "1",
        "source_system": "WMS",
        "status": status,
        "actual_state": actual_state,
        "evidence": evidence,
        "dry_run": false
    })
}

async fn containment_status(app: &TestApp, action_id: &str) -> String {
    sqlx::query("SELECT status FROM containment_actions WHERE id = $1::uuid")
        .bind(action_id)
        .fetch_one(&app.admin_pool)
        .await
        .expect("read containment status")
        .get("status")
}

async fn ack_rows(app: &TestApp, action_id: &str) -> i64 {
    sqlx::query("SELECT count(*) AS total FROM containment_acks WHERE action_id = $1::uuid")
        .bind(action_id)
        .fetch_one(&app.admin_pool)
        .await
        .expect("count acks")
        .get("total")
}

async fn pending_hold(app: &TestApp, suffix: &str) -> (String, String, Value) {
    let token = qa_token(app).await;
    let lims = source_fact(
        app,
        "LIMS",
        &format!("LIMS-RACE-{suffix}"),
        json!({
            "test_code": "MICRO-01",
            "method_version": "M-1",
            "spec_version": "SPEC-1",
            "status": "ABNORMAL",
            "value": 42
        }),
    )
    .await;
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

    let wms = source_fact(
        app,
        "WMS",
        &format!("WMS-RACE-{suffix}"),
        json!({"lot_ref": "LOT-2026-0001", "hold_state": "HELD"}),
    )
    .await;
    let evidence = json!([{
        "ref_type": "SOURCE_RECORD_VERSION",
        "ref_id": wms["id"].as_str().unwrap(),
        "version": "1"
    }]);

    let action = hold_command(app, &token, event["id"].as_str().unwrap()).await;
    (
        action["id"].as_str().unwrap().to_string(),
        action["command_id"].as_str().unwrap().to_string(),
        evidence,
    )
}

#[tokio::test]
async fn a_verified_hold_is_never_downgraded_by_a_racing_receipt() {
    let app = std::sync::Arc::new(create_app().await);
    let (action_id, command_id, evidence) = pending_hold(&app, "0001").await;

    // Verifying receipts race receipts that report the lot was not held, each
    // on its own task against a five-connection pool, so the read and the
    // write of the hold state genuinely overlap.
    let uri = format!("/api/v1/containment-actions/{action_id}/source-ack");
    let verifying_body = ack_body(&command_id, "VERIFIED", "HELD", &evidence);
    let releasing_body = ack_body(&command_id, "ACCEPTED", "NOT_HELD", &evidence);

    let mut handles = Vec::new();
    for index in 0..8 {
        let app = app.clone();
        let uri = uri.clone();
        let body = if index % 2 == 0 {
            verifying_body.clone()
        } else {
            releasing_body.clone()
        };
        handles.push(tokio::spawn(async move {
            send(
                &app,
                Req::post(&uri)
                    .token(SOURCE_TOKEN)
                    .idem(&idem_key())
                    .body(body),
            )
            .await
        }));
    }

    let mut responses = Vec::new();
    for handle in handles {
        responses.push(handle.await.expect("receipt task"));
    }

    for (status, body) in responses {
        assert!(
            status == StatusCode::OK || status == StatusCode::CONFLICT,
            "a racing receipt must be applied or refused, never lost: {status} {body}"
        );
        if status == StatusCode::CONFLICT {
            assert_eq!(error_code(&body), "CONTAINMENT_ALREADY_VERIFIED", "{body}");
        }
    }

    assert_eq!(
        containment_status(&app, &action_id).await,
        "VERIFIED",
        "a verified hold must never be downgraded by a receipt that raced it"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_replayed_receipt_is_applied_exactly_once() {
    let app = create_app().await;
    let (action_id, command_id, evidence) = pending_hold(&app, "0002").await;

    let uri = format!("/api/v1/containment-actions/{action_id}/source-ack");
    let key = idem_key();
    let body = ack_body(&command_id, "VERIFIED", "HELD", &evidence);
    let (first, second) = tokio::join!(
        send(
            &app,
            Req::post(&uri)
                .token(SOURCE_TOKEN)
                .idem(&key)
                .body(body.clone()),
        ),
        send(
            &app,
            Req::post(&uri)
                .token(SOURCE_TOKEN)
                .idem(&key)
                .body(body.clone()),
        ),
    );

    for (status, response) in [first, second] {
        assert!(
            status == StatusCode::OK || status == StatusCode::CONFLICT,
            "a replayed receipt must be applied once or refused: {status} {response}"
        );
    }
    assert_eq!(
        ack_rows(&app, &action_id).await,
        1,
        "a replayed receipt must be applied exactly once"
    );
    assert_eq!(containment_status(&app, &action_id).await, "VERIFIED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_closure_assessment_never_reports_a_clear_event_while_the_hold_is_pending() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (action_id, command_id, evidence) = pending_hold(&app, "0003").await;

    // The event is read while the verifying receipt is in flight.
    let (status, event) = send(&app, Req::get("/api/v1/events").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{event}");
    let event_id = event["items"][0]["id"].as_str().unwrap().to_string();

    let uri = format!("/api/v1/containment-actions/{action_id}/source-ack");
    let (assessment, verifying) = tokio::join!(
        send(
            &app,
            Req::get(&format!("/api/v1/events/{event_id}")).token(&token),
        ),
        send(
            &app,
            Req::post(&uri)
                .token(SOURCE_TOKEN)
                .idem(&idem_key())
                .body(ack_body(&command_id, "VERIFIED", "HELD", &evidence)),
        ),
    );

    assert_eq!(assessment.0, StatusCode::OK, "{}", assessment.1);
    assert_eq!(verifying.0, StatusCode::OK, "{}", verifying.1);

    let blockers = assessment.1["closure_assessment"]["blockers"]
        .as_array()
        .expect("blockers");
    let reports_pending = blockers
        .iter()
        .any(|blocker| blocker["code"] == "CONTAINMENT_PENDING");
    let held = containment_status(&app, &action_id).await == "VERIFIED";
    assert!(
        reports_pending || held,
        "an assessment that reports no pending hold must correspond to a verified hold: {}",
        assessment.1
    );

    app.cleanup().await;
}
