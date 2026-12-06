//! Real PostgreSQL tests: the shipment block promise.
//!
//! Final plan section 3 item 11 and section 6: the platform may only promise
//! that shipments are blocked when the source system intercepts a concurrent
//! shipment atomically, and an atomic capability only counts together with the
//! race test that proves it. Where it does not, a named rectification or a named
//! on-site fallback stands behind the hold and the platform never states that
//! shipments were blocked automatically.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};

const SOURCE_SYSTEM: &str = "WMS";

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
                "sync_run_id": "SYNC-INTERCEPTION-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source fact: {created}");
    created
}

async fn event_id(app: &TestApp, suffix: &str) -> (String, String) {
    let fact = source_fact(app, &format!("LIMS-INTERCEPTION-{suffix}")).await;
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
    (
        event["id"].as_str().unwrap().to_string(),
        fact["id"].as_str().unwrap().to_string(),
    )
}

fn hold_body(event_id: &str, promise: bool) -> Value {
    json!({
        "event_id": event_id,
        "action_type": "LOT_HOLD",
        "hold_reason": "MICROBIOLOGICAL",
        "target_source_system": SOURCE_SYSTEM,
        "target_ref": "LOT-2026-0001",
        "target_version": "1",
        "authorization_basis": {"kind": "HUMAN_DECISION", "reference": "QA-DECISION-0001"},
        "quantity": 100,
        "unit": "kg",
        "deadline_at": "2027-01-01T00:00:00Z",
        "promise_shipment_block": promise,
        "dry_run": false
    })
}

async fn issue_hold(
    app: &TestApp,
    token: &str,
    event_id: &str,
    promise: bool,
) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/containment-actions")
            .token(token)
            .idem(&idem_key())
            .body(hold_body(event_id, promise)),
    )
    .await
}

async fn interception(app: &TestApp, token: &str) -> Value {
    let (status, body) = send(
        app,
        Req::get(&format!("/api/v1/source-interception/{SOURCE_SYSTEM}")).token(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "interception read: {body}");
    body
}

async fn register(app: &TestApp, token: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Req::put(&format!("/api/v1/source-interception/{SOURCE_SYSTEM}"))
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

fn blocker_codes(body: &Value) -> Vec<String> {
    body["blockers"]
        .as_array()
        .map(|blockers| {
            blockers
                .iter()
                .map(|blocker| blocker["code"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

async fn audit_actions(app: &TestApp, token: &str) -> Vec<String> {
    let (status, body) = send(app, Req::get("/api/v1/audit?limit=500").token(token)).await;
    assert_eq!(status, StatusCode::OK, "audit list failed: {body}");
    body["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|entry| entry["action"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn an_undeclared_source_may_not_be_promised_to_block_shipments() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let body = interception(&app, &qa).await;
    assert_eq!(body["may_promise_blocked"], json!(false), "{body}");
    assert_eq!(
        blocker_codes(&body),
        vec!["INTERCEPTION_CAPABILITY_UNDECLARED".to_string()]
    );

    let (event, _) = event_id(&app, "0001").await;
    let (status, refused) = issue_hold(&app, &qa, &event, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "INTERCEPTION_PROMISE_REFUSED");
    assert!(blocker_codes(&refused["details"])
        .contains(&"INTERCEPTION_CAPABILITY_UNDECLARED".to_string()));
    assert!(audit_actions(&app, &qa)
        .await
        .contains(&"SECURITY_INTERCEPTION_PROMISE_REJECTED".to_string()));

    // The hold itself is still allowed; only the promise is refused.
    let (status, held) = issue_hold(&app, &qa, &event, false).await;
    assert_eq!(status, StatusCode::CREATED, "{held}");
    assert_eq!(held["shipment_block_promised"], json!(false), "{held}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_non_atomic_source_is_never_promised_and_needs_a_named_fallback() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = register(
        &app,
        &qa,
        json!({ "capability": "NOT_ATOMIC", "dry_run": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["may_promise_blocked"], json!(false), "{body}");
    assert_eq!(
        blocker_codes(&body),
        vec![
            "INTERCEPTION_NOT_ATOMIC".to_string(),
            "INTERCEPTION_FALLBACK_MISSING".to_string()
        ]
    );

    let (event, _) = event_id(&app, "0002").await;
    let (status, refused) = issue_hold(&app, &qa, &event, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "INTERCEPTION_PROMISE_REFUSED");

    // A named on-site fallback stands behind the hold, but it never turns a
    // non-atomic source system into a promise.
    let (status, body) = register(
        &app,
        &qa,
        json!({
            "capability": "NOT_ATOMIC",
            "onsite_fallback": {
                "owner_name": "仓储班长",
                "instruction": "冻结实物并逐托盘核对后回传照片"
            },
            "dry_run": false
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        blocker_codes(&body),
        vec!["INTERCEPTION_NOT_ATOMIC".to_string()]
    );
    assert_eq!(
        body["entry"]["onsite_fallback"]["owner_name"],
        json!("仓储班长")
    );

    let (status, refused) = issue_hold(&app, &qa, &event, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_atomic_claim_without_a_race_test_may_not_be_promised() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = register(
        &app,
        &qa,
        json!({ "capability": "ATOMIC", "dry_run": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["may_promise_blocked"], json!(false), "{body}");
    assert_eq!(
        blocker_codes(&body),
        vec!["INTERCEPTION_CONCURRENCY_TEST_MISSING".to_string()]
    );

    let (event, _) = event_id(&app, "0003").await;
    let (status, refused) = issue_hold(&app, &qa, &event, true).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_atomic_source_proven_by_a_race_test_may_be_promised() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = register(
        &app,
        &qa,
        json!({
            "capability": "ATOMIC",
            "concurrency_test_ref": "RACE-WMS-2026-12-06",
            "dry_run": false
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["may_promise_blocked"], json!(true), "{body}");
    assert!(blocker_codes(&body).is_empty(), "{body}");

    let (event, _) = event_id(&app, "0004").await;
    let (status, held) = issue_hold(&app, &qa, &event, true).await;
    assert_eq!(status, StatusCode::CREATED, "{held}");
    assert_eq!(held["shipment_block_promised"], json!(true), "{held}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_receipt_never_creates_the_promise() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (event, evidence_id) = event_id(&app, "0005").await;
    let (status, held) = issue_hold(&app, &qa, &event, false).await;
    assert_eq!(status, StatusCode::CREATED, "{held}");
    let action_id = held["id"].as_str().unwrap().to_string();
    let command_id = held["command_id"].as_str().unwrap().to_string();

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
            "source_system": SOURCE_SYSTEM,
            "status": "VERIFIED",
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
    assert_eq!(status, StatusCode::OK, "{acked}");
    assert_eq!(acked["status"], "VERIFIED", "{acked}");
    // The hold is verified, and the platform still makes no shipment promise.
    assert_eq!(acked["shipment_block_promised"], json!(false), "{acked}");

    app.cleanup().await;
}

#[tokio::test]
async fn only_a_human_may_establish_the_interception_capability() {
    let app = create_app().await;

    let (status, refused) = register(
        &app,
        AGENT_TOKEN,
        json!({ "capability": "ATOMIC", "concurrency_test_ref": "RACE-1", "dry_run": false }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(error_code(&refused), "INTERCEPTION_HUMAN_ONLY");

    let qa = qa_token(&app).await;
    assert!(audit_actions(&app, &qa)
        .await
        .contains(&"SECURITY_INTERCEPTION_REJECTED".to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn an_unknown_capability_and_a_missing_fallback_owner_are_refused() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = register(
        &app,
        &qa,
        json!({ "capability": "MAYBE", "dry_run": false }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "INTERCEPTION_CAPABILITY_INVALID");

    let (status, body) = register(
        &app,
        &qa,
        json!({
            "capability": "NOT_ATOMIC",
            "onsite_fallback": { "owner_name": "  ", "instruction": "冻结实物" },
            "dry_run": false
        }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "INTERCEPTION_FALLBACK_OWNER_REQUIRED");

    let (status, body) = register(
        &app,
        &qa,
        json!({ "capability": "UNKNOWN", "dry_run": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        blocker_codes(&body),
        vec!["INTERCEPTION_CAPABILITY_UNKNOWN".to_string()]
    );

    app.cleanup().await;
}
