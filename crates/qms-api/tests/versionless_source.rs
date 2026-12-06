//! Real PostgreSQL tests: a source system that reports no version.
//!
//! Final plan section 2: when the source version is missing the platform
//! identifies a change in an auditable way and never fabricates a version or a
//! collection time.

mod common;

use common::*;
use serde_json::{json, Value};

fn inspection_payload(value: i64) -> Value {
    json!({
        "test_code": "MICRO-01",
        "result": "ABNORMAL",
        "value": value
    })
}

async fn declare_contract(app: &TestApp, token: &str, scheme: Option<&str>) -> Value {
    let mut body = json!({
        "dataset": "microbiological inspection results",
        "risk_level": "HIGH",
        "required_fields": [{ "path": "test_code", "kind": "TEXT" }],
        "mapped_fields": ["test_code", "result", "value"],
        "denominator": "DECLARED_RECORDS",
        "minimum_completeness_bps": 9000,
        "max_age_seconds": 86400,
        "history_from": "2026-01-01T00:00:00Z",
        "dry_run": false
    });
    if let Some(scheme) = scheme {
        body["version_scheme"] = json!(scheme);
    }

    let (status, rendered) = send(
        app,
        Req::put("/api/v1/source-contracts/LIMS")
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{rendered}");
    rendered
}

async fn ingest(
    app: &TestApp,
    record_id: &str,
    version: Option<&str>,
    value: i64,
) -> (axum::http::StatusCode, Value) {
    let mut body = json!({
        "source_system": "LIMS",
        "source_record_id": record_id,
        "site_id": "SITE-A",
        "occurred_at": "2026-12-01T08:00:00Z",
        "unit": "cfu_per_25g",
        "payload": inspection_payload(value),
        "sync_run_id": "SYNC-VERSIONLESS-001",
        "dry_run": false
    });
    if let Some(version) = version {
        body["source_version"] = json!(version);
    }

    send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

#[tokio::test]
async fn a_record_without_a_version_is_refused_until_the_scheme_is_declared() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, body) = ingest(&app, "LIMS-NOVER-0001", None, 42).await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "SOURCE_VERSION_REQUIRED");
    assert_error_shape(&body);

    // A contract that keeps the default scheme does not authorise a versionless
    // record either.
    let contract = declare_contract(&app, &token, None).await;
    assert_eq!(contract["version_scheme"], "SOURCE_VERSION");

    let (status, body) = ingest(&app, "LIMS-NOVER-0002", None, 42).await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "SOURCE_VERSION_REQUIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_declared_digest_scheme_identifies_the_change_and_stays_auditable() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let contract = declare_contract(&app, &token, Some("PAYLOAD_DIGEST")).await;
    assert_eq!(contract["version_scheme"], "PAYLOAD_DIGEST");

    let (status, created) = ingest(&app, "LIMS-DIGEST-0001", None, 42).await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{created}");
    assert!(created["source_version"].is_null(), "{created}");
    assert_eq!(created["change_scheme"], "PAYLOAD_DIGEST");
    assert_eq!(created["change_key"], created["payload_hash"]);
    // The collection time is the one the source reported, never an invented one.
    assert_eq!(created["occurred_at"], "2026-12-01T08:00:00Z");

    let record_id = created["id"].as_str().unwrap().to_string();
    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/source-records/{record_id}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    let version = &detail["versions"][0];
    assert!(version["source_version"].is_null(), "{detail}");
    assert_eq!(version["change_scheme"], "PAYLOAD_DIGEST");
    assert_eq!(version["change_key"], version["payload_hash"]);

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{audit}");
    let entry = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| {
            item["action"] == "SOURCE_RECORD_INGESTED" && item["object_id"] == json!(record_id)
        })
        .expect("the ingest is audited");
    assert!(entry["payload"]["source_version"].is_null(), "{entry}");
    assert_eq!(entry["payload"]["change_scheme"], "PAYLOAD_DIGEST");
    assert_eq!(
        entry["payload"]["change_key"],
        entry["payload"]["payload_hash"]
    );

    let (status, verified) = send(&app, Req::get("/api/v1/audit/verify").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{verified}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_versionless_record_is_corrected_and_deleted_without_inventing_a_version() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    declare_contract(&app, &token, Some("PAYLOAD_DIGEST")).await;

    let (_, created) = ingest(&app, "LIMS-DIGEST-0002", None, 42).await;
    let record_id = created["id"].as_str().unwrap().to_string();

    let (status, corrected) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/corrections"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "occurred_at": "2026-12-02T09:00:00Z",
                "unit": "cfu_per_25g",
                "quantity": 120,
                "payload": inspection_payload(3),
                "sync_run_id": "SYNC-VERSIONLESS-002",
                "reason": "the source system re-sent the record with a corrected value",
                "impact_assessment": {
                    "summary": "no signed evidence depends on this record",
                    "affected_objects": [],
                    "requires_re_review": false,
                    "requires_resign": false
                },
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{corrected}");
    assert_eq!(corrected["version"], 2);
    assert!(corrected["source_version"].is_null(), "{corrected}");
    assert_eq!(corrected["change_scheme"], "PAYLOAD_DIGEST");
    assert_eq!(corrected["change_key"], corrected["payload_hash"]);

    let (status, deleted) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/deletions"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "occurred_at": "2026-12-03T09:00:00Z",
                "unit": "cfu_per_25g",
                "sync_run_id": "SYNC-VERSIONLESS-003",
                "reason": "the source system withdrew the record",
                "impact_summary": "no quality event depends on this record",
                "requires_re_review": false,
                "requires_resign": false,
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{deleted}");
    assert_eq!(deleted["version"], 3);
    assert!(deleted["source_version"].is_null(), "{deleted}");
    assert_eq!(deleted["change_scheme"], "PAYLOAD_DIGEST");

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/source-records/{record_id}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    for version in detail["versions"].as_array().unwrap() {
        assert!(version["source_version"].is_null(), "{version}");
        assert_eq!(version["change_scheme"], "PAYLOAD_DIGEST");
    }

    app.cleanup().await;
}

#[tokio::test]
async fn a_versioned_record_still_has_to_report_its_version() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, created) = ingest(&app, "LIMS-VERSIONED-0001", Some("1"), 42).await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{created}");
    assert_eq!(created["change_scheme"], "SOURCE_VERSION");
    assert_eq!(created["change_key"], "1");

    let record_id = created["id"].as_str().unwrap().to_string();
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/corrections"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "occurred_at": "2026-12-02T09:00:00Z",
                "unit": "cfu_per_25g",
                "payload": inspection_payload(3),
                "sync_run_id": "SYNC-VERSIONLESS-004",
                "reason": "a versioned system may not drop its version",
                "impact_assessment": {
                    "summary": "no signed evidence depends on this record",
                    "affected_objects": [],
                    "requires_re_review": false,
                    "requires_resign": false
                },
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "SOURCE_VERSION_REQUIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn an_unknown_version_scheme_is_refused() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, body) = send(
        &app,
        Req::put("/api/v1/source-contracts/LIMS")
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "dataset": "microbiological inspection results",
                "risk_level": "HIGH",
                "required_fields": [{ "path": "test_code", "kind": "TEXT" }],
                "mapped_fields": ["test_code"],
                "denominator": "DECLARED_RECORDS",
                "minimum_completeness_bps": 9000,
                "max_age_seconds": 86400,
                "version_scheme": "TIMESTAMP",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "CONTRACT_VERSION_SCHEME_INVALID");

    app.cleanup().await;
}
