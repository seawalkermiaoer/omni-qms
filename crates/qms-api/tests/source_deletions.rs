//! Real PostgreSQL tests: deletion markers and the inbound dead letter.
//!
//! Final plan section 3 item 6: a source system may delete a fact and the
//! platform records a marker version instead of erasing history; an ingest that
//! keeps failing is dead-lettered after a bounded number of attempts and only a
//! human may replay it.

mod common;

use common::*;
use serde_json::json;

fn ingest_body(record_id: &str) -> serde_json::Value {
    json!({
        "source_system": "LIMS",
        "source_record_id": record_id,
        "source_version": "1",
        "site_id": "SITE-A",
        "occurred_at": "2026-12-01T08:00:00Z",
        "unit": "cfu_per_25g",
        "payload": {"test_code": "MICRO-01", "status": "ABNORMAL", "value": 42},
        "sync_run_id": "SYNC-DEL-001",
        "dry_run": false
    })
}

fn deletion_body() -> serde_json::Value {
    json!({
        "source_version": "2",
        "occurred_at": "2026-12-02T08:00:00Z",
        "unit": "cfu_per_25g",
        "sync_run_id": "SYNC-DEL-002",
        "reason": "the laboratory voided the sample",
        "impact_summary": "re-evaluate the release decision that used this result",
        "requires_re_review": true,
        "requires_resign": true,
        "dry_run": false
    })
}

#[tokio::test]
async fn a_deletion_appends_a_marker_version_and_keeps_the_earlier_payload() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = create_source_record(
        &app,
        "LIMS-DEL-0001",
        json!({"test_code": "MICRO-01", "status": "ABNORMAL", "value": 42}),
    )
    .await;
    let record_id = record["id"].as_str().expect("record id").to_string();

    let (status, deleted) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/deletions"))
            .token(&token)
            .idem(&idem_key())
            .body(deletion_body()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{deleted}");
    assert_eq!(deleted["deletion_marker"], json!(true));
    assert_eq!(deleted["version"], json!(2));
    assert_eq!(deleted["superseded_version"], json!(1));
    assert_eq!(
        deleted["deletion_reason"],
        json!("the laboratory voided the sample")
    );

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/source-records/{record_id}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert!(
        detail["deleted_at"].is_string(),
        "the record is deleted: {detail}"
    );
    let versions = detail["versions"].as_array().expect("versions");
    assert_eq!(versions.len(), 2, "history is kept: {detail}");
    assert_eq!(versions[0]["version"], json!(1));
    assert_eq!(versions[0]["payload"]["value"], json!(42));
    assert_eq!(versions[0]["deletion_marker"], json!(false));
    assert_eq!(versions[1]["version"], json!(2));
    assert_eq!(versions[1]["deletion_marker"], json!(true));

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{audit}");
    assert!(
        audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|entry| entry["action"] == "SOURCE_RECORD_DELETED"),
        "a deletion is audited: {audit}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_second_deletion_is_refused() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = create_source_record(
        &app,
        "LIMS-DEL-0002",
        json!({"test_code": "MICRO-01", "status": "ABNORMAL", "value": 42}),
    )
    .await;
    let record_id = record["id"].as_str().expect("record id").to_string();

    let (status, _) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/deletions"))
            .token(&token)
            .idem(&idem_key())
            .body(deletion_body()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED);

    let mut second = deletion_body();
    second["source_version"] = json!("3");
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/deletions"))
            .token(&token)
            .idem(&idem_key())
            .body(second),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "SOURCE_RECORD_ALREADY_DELETED");
    assert_error_shape(&body);

    app.cleanup().await;
}

#[tokio::test]
async fn a_deletion_requires_a_reason_and_an_impact_summary() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = create_source_record(
        &app,
        "LIMS-DEL-0003",
        json!({"test_code": "MICRO-01", "status": "ABNORMAL", "value": 42}),
    )
    .await;
    let record_id = record["id"].as_str().expect("record id").to_string();

    let mut no_reason = deletion_body();
    no_reason["reason"] = json!("   ");
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/deletions"))
            .token(&token)
            .idem(&idem_key())
            .body(no_reason),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "SOURCE_DELETION_REASON_REQUIRED");

    let mut no_impact = deletion_body();
    no_impact["impact_summary"] = json!("");
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/deletions"))
            .token(&token)
            .idem(&idem_key())
            .body(no_impact),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "SOURCE_DELETION_IMPACT_REQUIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_deleted_record_can_no_longer_be_corrected() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let record = create_source_record(
        &app,
        "LIMS-DEL-0004",
        json!({"test_code": "MICRO-01", "status": "ABNORMAL", "value": 42}),
    )
    .await;
    let record_id = record["id"].as_str().expect("record id").to_string();

    let (status, _) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/deletions"))
            .token(&token)
            .idem(&idem_key())
            .body(deletion_body()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED);

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{record_id}/corrections"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "source_version": "3",
                "occurred_at": "2026-12-03T08:00:00Z",
                "unit": "cfu_per_25g",
                "quantity": 480,
                "sync_run_id": "SYNC-DEL-003",
                "reason": "the analyst retyped the result",
                "payload": {"test_code": "MICRO-01", "status": "NORMAL", "value": 1},
                "impact_assessment": {
                    "summary": "re-evaluate the release decision",
                    "affected_objects": [],
                    "requires_re_review": true,
                    "requires_resign": true
                },
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "SOURCE_RECORD_DELETED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_deleted_record_is_left_out_of_the_contract_readiness() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, contract) = send(
        &app,
        Req::put("/api/v1/source-contracts/LIMS")
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "dataset": "microbiological inspection results",
                "risk_level": "HIGH",
                "required_fields": [{"path": "test_code", "kind": "TEXT"}],
                "mapped_fields": ["test_code", "status", "value"],
                "denominator": "DECLARED_RECORDS",
                "minimum_completeness_bps": 9000,
                "max_age_seconds": 86400
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{contract}");

    let kept = create_source_record(
        &app,
        "LIMS-DEL-0005",
        json!({"test_code": "MICRO-01", "status": "ABNORMAL", "value": 42}),
    )
    .await;
    let removed = create_source_record(
        &app,
        "LIMS-DEL-0006",
        json!({"test_code": "MICRO-02", "status": "ABNORMAL", "value": 43}),
    )
    .await;
    let removed_id = removed["id"].as_str().expect("record id").to_string();
    assert!(kept["id"].is_string());

    let (status, _) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{removed_id}/deletions"))
            .token(&token)
            .idem(&idem_key())
            .body(deletion_body()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED);

    let (status, readiness) = send(
        &app,
        Req::get("/api/v1/source-contracts/LIMS/readiness").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{readiness}");
    assert_eq!(
        readiness["assessed_records"],
        json!(1),
        "a deleted record is not data: {readiness}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_refused_ingest_is_dead_lettered_after_three_attempts() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let mut broken = ingest_body("LIMS-FAIL-0001");
    broken["unit"] = json!("");

    for attempt in 1..=3 {
        let (status, body) = send(
            &app,
            Req::post("/api/v1/source-records")
                .token(SOURCE_TOKEN)
                .idem(&idem_key())
                .body(broken.clone()),
        )
        .await;
        assert_eq!(
            status,
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "attempt {attempt}: {body}"
        );

        let (status, failures) = send(
            &app,
            Req::get("/api/v1/source-ingest-failures").token(&token),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{failures}");
        let item = &failures["items"][0];
        assert_eq!(item["source_record_id"], json!("LIMS-FAIL-0001"));
        assert_eq!(item["attempt_count"], json!(attempt));
        let expected = if attempt < 3 { "OPEN" } else { "DEAD_LETTER" };
        assert_eq!(item["status"], json!(expected), "{failures}");
    }

    // The budget is spent: an automatic retry is refused instead of looping.
    let (status, body) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(broken.clone()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "SOURCE_INGEST_DEAD_LETTERED");
    assert_error_shape(&body);

    let (status, dead) = send(
        &app,
        Req::get("/api/v1/source-ingest-failures?status=DEAD_LETTER").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{dead}");
    assert_eq!(dead["items"].as_array().expect("items").len(), 1);
    assert_eq!(dead["items"][0]["attempt_count"], json!(3));

    app.cleanup().await;
}

#[tokio::test]
async fn a_duplicate_ingest_is_not_recorded_as_a_failure() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, _) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(ingest_body("LIMS-DUP-0001")),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED);

    let (status, body) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(ingest_body("LIMS-DUP-0001")),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "SOURCE_RECORD_ALREADY_EXISTS");

    let (status, failures) = send(
        &app,
        Req::get("/api/v1/source-ingest-failures").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{failures}");
    assert_eq!(
        failures["items"].as_array().expect("items").len(),
        0,
        "a duplicate is an answer, not a failure to retry: {failures}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn only_a_human_may_replay_a_dead_lettered_ingest() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let mut broken = ingest_body("LIMS-REPLAY-0001");
    broken["unit"] = json!("");
    for _ in 1..=3 {
        let (status, _) = send(
            &app,
            Req::post("/api/v1/source-records")
                .token(SOURCE_TOKEN)
                .idem(&idem_key())
                .body(broken.clone()),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    }

    let (status, failures) = send(
        &app,
        Req::get("/api/v1/source-ingest-failures").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{failures}");
    let failure_id = failures["items"][0]["id"]
        .as_str()
        .expect("failure id")
        .to_string();

    let (status, body) = send(
        &app,
        Req::post(&format!(
            "/api/v1/source-ingest-failures/{failure_id}/replay"
        ))
        .token(AGENT_TOKEN)
        .idem(&idem_key())
        .body(ingest_body("LIMS-REPLAY-0001")),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "INGEST_REPLAY_HUMAN_ONLY");

    // The human corrects the payload the dead letter stored and replays it.
    let (status, replayed) = send(
        &app,
        Req::post(&format!(
            "/api/v1/source-ingest-failures/{failure_id}/replay"
        ))
        .token(&token)
        .idem(&idem_key())
        .body(ingest_body("LIMS-REPLAY-0001")),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{replayed}");
    assert_eq!(replayed["source_record_id"], json!("LIMS-REPLAY-0001"));
    assert_eq!(replayed["replayed_failure_id"], json!(failure_id));

    let (status, failures) = send(
        &app,
        Req::get("/api/v1/source-ingest-failures").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{failures}");
    assert_eq!(failures["items"][0]["status"], json!("REPLAYED"));
    assert!(failures["items"][0]["replayed_at"].is_string());

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{audit}");
    let actions: Vec<String> = audit["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|entry| entry["action"].as_str().unwrap_or_default().to_string())
        .collect();
    assert!(
        actions.iter().any(|a| a == "SOURCE_INGEST_REPLAYED"),
        "{actions:?}"
    );
    assert!(
        actions
            .iter()
            .any(|a| a == "SECURITY_INGEST_REPLAY_REJECTED"),
        "{actions:?}"
    );

    // A replayed failure may not be replayed again.
    let (status, body) = send(
        &app,
        Req::post(&format!(
            "/api/v1/source-ingest-failures/{failure_id}/replay"
        ))
        .token(&token)
        .idem(&idem_key())
        .body(ingest_body("LIMS-REPLAY-0001")),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "SOURCE_INGEST_ALREADY_REPLAYED");

    app.cleanup().await;
}
