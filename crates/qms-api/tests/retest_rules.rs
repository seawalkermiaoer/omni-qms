//! Real PostgreSQL tests: a passing retest never covers an initial failure.
//!
//! Final plan section 6: the initial test, the retest, the retest reason, the
//! approval and the original file are kept separately, a supplier COA never
//! replaces an enterprise test, and a passing retest never covers the initial
//! failure.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};

fn inspection_payload(status: &str, value: i64) -> Value {
    json!({
        "test_code": "MICRO-01",
        "method_version": "M-1",
        "spec_version": "SPEC-1",
        "status": status,
        "value": value
    })
}

async fn create_source(
    app: &TestApp,
    record_id: &str,
    occurred_at: &str,
    payload: Value,
    object_id: Option<&str>,
) -> Value {
    let mut body = json!({
        "source_system": "LIMS",
        "source_record_id": record_id,
        "source_version": "1",
        "site_id": "SITE-A",
        "occurred_at": occurred_at,
        "unit": "cfu_per_25g",
        "payload": payload,
        "sync_run_id": "SYNC-RETEST-001",
        "object_type": "QUALITY_EVENT",
        "dry_run": false
    });
    if let Some(id) = object_id {
        body["object_id"] = json!(id);
    }
    let (status, created) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(body),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source create: {created}");
    created
}

async fn event_from_source(app: &TestApp, source_record_id: &str) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": source_record_id,
                "rule_id": "RULE_INSPECTION_ABNORMAL",
                "severity": "MAJOR",
                "title": "Synthetic abnormal inspection result",
                "description": "Deterministic rule fired on linked LIMS evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "from-source: {created}");
    created
}

async fn blocker_codes(app: &TestApp, token: &str, event_id: &str) -> Vec<String> {
    let (status, event) = send(
        app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{event}");
    event["closure_assessment"]["blockers"]
        .as_array()
        .expect("blockers")
        .iter()
        .map(|blocker| blocker["code"].as_str().unwrap().to_string())
        .collect()
}

fn retest_payload(initial_record_id: &str, reason: &str, approved_by: &str) -> Value {
    json!({
        "test_code": "MICRO-01",
        "method_version": "M-1",
        "spec_version": "SPEC-1",
        "status": "NORMAL",
        "value": 1,
        "retest_of": initial_record_id,
        "retest_reason": reason,
        "approved_by": approved_by
    })
}

#[tokio::test]
async fn a_passing_retest_without_a_reason_and_an_approval_never_covers_the_initial_failure() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let initial = create_source(
        &app,
        "LIMS-RETEST-0001",
        "2026-12-01T08:00:00Z",
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let event = event_from_source(&app, initial["id"].as_str().unwrap()).await;
    let event_id = event["id"].as_str().unwrap();

    create_source(
        &app,
        "LIMS-RETEST-0001-B",
        "2026-12-02T08:00:00Z",
        inspection_payload("NORMAL", 1),
        Some(event_id),
    )
    .await;

    let codes = blocker_codes(&app, &token, event_id).await;
    assert!(
        codes.contains(&"ABNORMAL_TEST".to_string()),
        "an unqualified retest must not cover the initial failure: {codes:?}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_retest_that_does_not_name_the_initial_test_never_covers_it() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let initial = create_source(
        &app,
        "LIMS-RETEST-0002",
        "2026-12-01T08:00:00Z",
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let event = event_from_source(&app, initial["id"].as_str().unwrap()).await;
    let event_id = event["id"].as_str().unwrap();

    let mut payload = retest_payload(
        initial["id"].as_str().unwrap(),
        "复检：培养基污染已排除",
        "QA-LEAD",
    );
    payload["retest_of"] = json!("00000000-0000-0000-0000-000000000000");
    create_source(
        &app,
        "LIMS-RETEST-0002-B",
        "2026-12-02T08:00:00Z",
        payload,
        Some(event_id),
    )
    .await;

    let codes = blocker_codes(&app, &token, event_id).await;
    assert!(
        codes.contains(&"ABNORMAL_TEST".to_string()),
        "a retest of another record must not cover this failure: {codes:?}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_qualified_retest_resolves_the_test_and_both_records_stay_retrievable() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let initial = create_source(
        &app,
        "LIMS-RETEST-0003",
        "2026-12-01T08:00:00Z",
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let initial_id = initial["id"].as_str().unwrap().to_string();
    let event = event_from_source(&app, &initial_id).await;
    let event_id = event["id"].as_str().unwrap();

    let retest = create_source(
        &app,
        "LIMS-RETEST-0003-B",
        "2026-12-02T08:00:00Z",
        retest_payload(&initial_id, "复检：培养基污染已排除", "QA-LEAD"),
        Some(event_id),
    )
    .await;

    let codes = blocker_codes(&app, &token, event_id).await;
    assert!(
        !codes.contains(&"ABNORMAL_TEST".to_string()),
        "a qualified retest resolves the required test: {codes:?}"
    );

    // The initial failure and the retest are kept separately, never overwritten.
    let (status, stored_initial) = send(
        &app,
        Req::get(&format!("/api/v1/source-records/{initial_id}")).token(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stored_initial}");
    assert_eq!(
        stored_initial["versions"][0]["payload"]["status"],
        json!("ABNORMAL")
    );

    let (status, stored_retest) = send(
        &app,
        Req::get(&format!(
            "/api/v1/source-records/{}",
            retest["id"].as_str().unwrap()
        ))
        .token(&token),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{stored_retest}");
    assert_eq!(
        stored_retest["versions"][0]["payload"]["status"],
        json!("NORMAL")
    );
    assert_eq!(
        stored_retest["versions"][0]["payload"]["retest_of"],
        json!(initial_id)
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_supplier_coa_never_satisfies_a_required_test() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let initial = create_source(
        &app,
        "LIMS-RETEST-0004",
        "2026-12-01T08:00:00Z",
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let event = event_from_source(&app, initial["id"].as_str().unwrap()).await;
    let event_id = event["id"].as_str().unwrap();

    // A supplier COA for a second test code is not an enterprise test.
    create_source(
        &app,
        "LIMS-RETEST-0004-COA",
        "2026-12-02T08:00:00Z",
        json!({
            "test_code": "MICRO-02",
            "method_version": "M-1",
            "spec_version": "SPEC-1",
            "status": "NORMAL",
            "value": 1,
            "evidence_kind": "SUPPLIER_COA"
        }),
        Some(event_id),
    )
    .await;

    let codes = blocker_codes(&app, &token, event_id).await;
    assert!(
        codes.contains(&"MISSING_TEST".to_string()),
        "a supplier COA must not satisfy a required test: {codes:?}"
    );

    app.cleanup().await;
}
