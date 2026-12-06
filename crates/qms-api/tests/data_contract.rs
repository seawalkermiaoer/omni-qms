//! Final plan section 3 items 3 and 8: the source data contract and the
//! readiness diagnostic, driven through the real router and the real database.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{json, Value};

const RECORD_QUANTITY: i64 = 480;
const RUN_WINDOW_START: &str = "2026-12-01T00:00:00Z";
const RUN_WINDOW_END: &str = "2026-12-02T00:00:00Z";

fn contract_body() -> Value {
    json!({
        "dataset": "microbiological inspection results",
        "risk_level": "HIGH",
        "required_fields": [
            { "path": "sample_id", "kind": "TEXT" },
            { "path": "result_value", "kind": "NUMBER" },
            { "path": "tested_at", "kind": "TIMESTAMP" }
        ],
        "mapped_fields": ["sample_id", "result_value", "tested_at", "method"],
        "denominator": "DECLARED_RECORDS",
        "minimum_completeness_bps": 9000,
        "max_age_seconds": 86400,
        "history_from": "2026-01-01T00:00:00Z",
        "dry_run": false
    })
}

async fn set_contract(
    app: &TestApp,
    token: &str,
    system: &str,
    body: Value,
) -> (StatusCode, Value) {
    send(
        app,
        Req::new(Method::PUT, &format!("/api/v1/source-contracts/{system}"))
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn ingest(
    app: &TestApp,
    record_id: &str,
    run_id: &str,
    occurred_at: &str,
    payload: Value,
) -> Value {
    let (status, body) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": occurred_at,
                "unit": "cfu_per_25g",
                "quantity": RECORD_QUANTITY,
                "payload": payload,
                "sync_run_id": run_id,
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "ingest failed: {body}");
    body
}

async fn declare(app: &TestApp, token: &str, run_id: &str, count: i64) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/sync-runs")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "sync_run_id": run_id,
                "declared_record_count": count,
                "declared_quantity": count * RECORD_QUANTITY,
                "unit": "cfu_per_25g",
                "window_start": RUN_WINDOW_START,
                "window_end": RUN_WINDOW_END,
                "dry_run": false
            })),
    )
    .await
}

async fn readiness(
    app: &TestApp,
    token: &str,
    system: &str,
    run: Option<&str>,
) -> (StatusCode, Value) {
    let uri = match run {
        Some(run) => format!("/api/v1/source-contracts/{system}/readiness?sync_run_id={run}"),
        None => format!("/api/v1/source-contracts/{system}/readiness"),
    };
    send(app, Req::get(&uri).token(token)).await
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

fn gap_codes(body: &Value) -> Vec<String> {
    body["gaps"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|gap| gap["code"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

#[tokio::test]
async fn a_data_contract_may_only_be_agreed_by_a_human() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = set_contract(&app, AGENT_TOKEN, "LIMS", contract_body()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_HUMAN_ONLY");

    let (status, registered) = set_contract(&app, &qa, "LIMS", contract_body()).await;
    assert_eq!(status, StatusCode::OK, "{registered}");
    assert_eq!(registered["denominator"], "DECLARED_RECORDS");
    assert_eq!(registered["minimum_completeness_bps"], 9000);
    assert_eq!(registered["risk_level"], "HIGH");
    assert_eq!(registered["max_age_seconds"], 86_400);
    assert_eq!(
        registered["required_fields"]
            .as_array()
            .expect("fields")
            .len(),
        3
    );

    let (status, listed) = send(&app, Req::get("/api/v1/source-contracts").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["items"].as_array().expect("items").len(), 1);

    let actions = audit_actions(&app, &qa).await;
    assert!(
        actions.contains(&"SOURCE_CONTRACT_SET".to_string()),
        "{actions:?}"
    );
    assert!(
        actions.contains(&"SECURITY_CONTRACT_REJECTED".to_string()),
        "{actions:?}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_contract_that_does_not_agree_the_essentials_is_refused() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let mut no_required = contract_body();
    no_required["required_fields"] = json!([]);
    let (status, body) = set_contract(&app, &qa, "LIMS", no_required).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_REQUIRED_FIELDS_REQUIRED");

    let mut no_latency = contract_body();
    no_latency
        .as_object_mut()
        .expect("an object")
        .remove("max_age_seconds");
    let (status, body) = set_contract(&app, &qa, "LIMS", no_latency).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_LATENCY_REQUIRED");

    let mut bad_denominator = contract_body();
    bad_denominator["denominator"] = json!("WHATEVER");
    let (status, body) = set_contract(&app, &qa, "LIMS", bad_denominator).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_DENOMINATOR_INVALID");

    let mut bad_kind = contract_body();
    bad_kind["required_fields"][0]["kind"] = json!("DATE");
    let (status, body) = set_contract(&app, &qa, "LIMS", bad_kind).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_FIELD_KIND_INVALID");

    let mut unmapped_requirement = contract_body();
    unmapped_requirement["required_fields"] = json!([{ "path": "reviewer", "kind": "TEXT" }]);
    let (status, body) = set_contract(&app, &qa, "LIMS", unmapped_requirement).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_REQUIRED_FIELD_NOT_MAPPED");

    let mut bad_risk = contract_body();
    bad_risk["risk_level"] = json!("EXTREME");
    let (status, body) = set_contract(&app, &qa, "LIMS", bad_risk).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_RISK_LEVEL_INVALID");

    let mut bad_threshold = contract_body();
    bad_threshold["minimum_completeness_bps"] = json!(0);
    let (status, body) = set_contract(&app, &qa, "LIMS", bad_threshold).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "CONTRACT_COMPLETENESS_THRESHOLD_INVALID");

    app.cleanup().await;
}

#[tokio::test]
async fn field_anomalies_unmapped_fields_and_failure_samples_are_reported() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let run = "SYNC-CONTRACT-01";

    let (status, registered) = set_contract(&app, &qa, "LIMS", contract_body()).await;
    assert_eq!(status, StatusCode::OK, "{registered}");

    ingest(
        &app,
        "REC-OK",
        run,
        "2026-12-01T08:00:00Z",
        json!({
            "sample_id": "S-1",
            "result_value": 12,
            "tested_at": "2026-12-01T08:00:00Z",
            "method": "ISO 6579"
        }),
    )
    .await;
    ingest(
        &app,
        "REC-MISSING",
        run,
        "2026-12-01T08:30:00Z",
        json!({
            "result_value": 13,
            "tested_at": "2026-12-01T08:30:00Z",
            "method": "ISO 6579"
        }),
    )
    .await;
    ingest(
        &app,
        "REC-TYPE",
        run,
        "2026-12-01T09:00:00Z",
        json!({
            "sample_id": "S-3",
            "result_value": "14",
            "tested_at": "2026-12-01T09:00:00Z",
            "method": "ISO 6579",
            "instrument_serial": "SN-99"
        }),
    )
    .await;

    let (status, declared) = declare(&app, &qa, run, 4).await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");

    let (status, body) = readiness(&app, &qa, "LIMS", Some(run)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["denominator_basis"], "DECLARED_RECORDS");
    assert_eq!(body["denominator"], 4);
    assert_eq!(body["assessed_records"], 3);
    assert_eq!(body["complete_records"], 1);
    assert_eq!(body["completeness_bps"], 2_500);
    assert_eq!(body["ready"], false);
    assert_eq!(body["unmapped_fields"], json!(["instrument_serial"]));
    assert_eq!(body["field_anomaly_total"], 2);

    let samples = body["failure_samples"].as_array().expect("failure samples");
    assert_eq!(samples.len(), 2);
    assert!(samples.iter().any(|sample| {
        sample["source_record_id"] == "REC-MISSING"
            && sample["path"] == "sample_id"
            && sample["kind"] == "MISSING"
    }));
    assert!(samples.iter().any(|sample| {
        sample["source_record_id"] == "REC-TYPE"
            && sample["path"] == "result_value"
            && sample["kind"] == "WRONG_TYPE"
    }));

    let codes = gap_codes(&body);
    for expected in [
        "FIELD_ANOMALIES",
        "UNMAPPED_FIELDS",
        "COMPLETENESS_BELOW_MINIMUM",
        "HISTORY_NOT_COVERED",
    ] {
        assert!(
            codes.contains(&expected.to_string()),
            "{expected}: {codes:?}"
        );
    }

    app.cleanup().await;
}

#[tokio::test]
async fn without_a_run_the_declared_denominator_stays_unknown() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, registered) = set_contract(&app, &qa, "LIMS", contract_body()).await;
    assert_eq!(status, StatusCode::OK, "{registered}");

    ingest(
        &app,
        "REC-1",
        "SYNC-CONTRACT-02",
        "2026-12-01T08:00:00Z",
        json!({
            "sample_id": "S-1",
            "result_value": 12,
            "tested_at": "2026-12-01T08:00:00Z",
            "method": "ISO 6579"
        }),
    )
    .await;

    let (status, body) = readiness(&app, &qa, "LIMS", None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["denominator"], Value::Null);
    assert_eq!(body["completeness_bps"], Value::Null);
    assert_eq!(body["ready"], false);
    assert!(gap_codes(&body).contains(&"DENOMINATOR_UNKNOWN".to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn a_ready_dataset_reports_no_gap() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let run = "SYNC-CONTRACT-03";

    let mut body = contract_body();
    body["denominator"] = json!("INGESTED_RECORDS");
    body["minimum_completeness_bps"] = json!(10_000);
    body["history_from"] = json!("2026-12-01T08:00:00Z");
    let (status, registered) = set_contract(&app, &qa, "LIMS", body).await;
    assert_eq!(status, StatusCode::OK, "{registered}");

    for (record_id, occurred_at) in [
        ("REC-1", "2026-12-01T08:00:00Z"),
        ("REC-2", "2026-12-01T09:00:00Z"),
    ] {
        ingest(
            &app,
            record_id,
            run,
            occurred_at,
            json!({
                "sample_id": "S-1",
                "result_value": 12,
                "tested_at": occurred_at,
                "method": "ISO 6579"
            }),
        )
        .await;
    }

    let (status, declared) = declare(&app, &qa, run, 2).await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");

    let (status, assessed) = readiness(&app, &qa, "LIMS", Some(run)).await;
    assert_eq!(status, StatusCode::OK, "{assessed}");
    assert_eq!(assessed["denominator"], 2);
    assert_eq!(assessed["complete_records"], 2);
    assert_eq!(assessed["completeness_bps"], 10_000);
    assert_eq!(assessed["ready"], true, "{assessed}");
    assert!(gap_codes(&assessed).is_empty(), "{assessed}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_missing_contract_or_an_unknown_run_is_reported_and_tenants_stay_isolated() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let other = tenant_b_token(&app).await;

    let (status, body) = readiness(&app, &qa, "LIMS", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "SOURCE_CONTRACT_NOT_FOUND");

    let (status, registered) = set_contract(&app, &qa, "LIMS", contract_body()).await;
    assert_eq!(status, StatusCode::OK, "{registered}");

    let (status, body) = readiness(&app, &qa, "LIMS", Some("SYNC-DOES-NOT-EXIST")).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "SYNC_RUN_NOT_FOUND");

    // The contract of tenant A is invisible to tenant B.
    let (status, listed) = send(&app, Req::get("/api/v1/source-contracts").token(&other)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["items"].as_array().expect("items").len(), 0);

    let (status, body) = readiness(&app, &other, "LIMS", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "SOURCE_CONTRACT_NOT_FOUND");

    app.cleanup().await;
}

#[tokio::test]
async fn a_high_risk_contract_gap_blocks_closure_and_escalates_to_the_named_owners() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, registered) = set_contract(&app, &qa, "LIMS", contract_body()).await;
    assert_eq!(status, StatusCode::OK, "{registered}");

    let (status, matrix) = send(
        &app,
        Req::new(Method::PUT, "/api/v1/source-responsibilities/LIMS")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dataset": "microbiological inspection results",
                "master_system": "LIMS",
                "business_owner": "qa-lims-owner@example.test",
                "interface_owner": "lims-data-owner@example.test",
                "access_scope": "read inspection results for SITE-A",
                "quality_purpose": "release decisions and CAPA evidence",
                "retention_requirement": "keep 3 years after the batch shelf life",
                "risk_level": "HIGH",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{matrix}");

    let record = ingest(
        &app,
        "LIMS-GAP-0001",
        "SYNC-GAP-0001",
        "2026-12-01T08:00:00Z",
        json!({ "test_code": "MICRO-01", "status": "ABNORMAL" }),
    )
    .await;

    let (status, event) = send(
        &app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": record["id"],
                "rule_id": "RULE_INSPECTION_ABNORMAL",
                "severity": "MAJOR",
                "title": "abnormal inspection result",
                "description": "a decision that rests on a dataset which does not meet its contract",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{event}");
    let event_id = event["id"].as_str().expect("event id").to_string();

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let blockers = detail["closure_assessment"]["blockers"]
        .as_array()
        .expect("blockers");
    let contract_blocker = blockers
        .iter()
        .find(|blocker| blocker["code"] == "SOURCE_CONTRACT_NOT_READY")
        .unwrap_or_else(|| panic!("a high risk contract gap must block closure: {blockers:?}"));
    assert_eq!(contract_blocker["source_system"], "LIMS");
    assert!(!contract_blocker["gaps"]
        .as_array()
        .expect("gaps")
        .is_empty());

    let (status, freshness) = send(&app, Req::get("/api/v1/source-freshness").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{freshness}");
    let lims = freshness["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["source_system"] == "LIMS")
        .expect("the LIMS row");
    let escalation = &lims["escalation"];
    assert_eq!(escalation["business_owner"], "qa-lims-owner@example.test");
    let reason = escalation["reasons"]
        .as_array()
        .expect("reasons")
        .iter()
        .find(|reason| reason["reason"] == "CONTRACT_NOT_READY")
        .unwrap_or_else(|| panic!("the owners must be told about the contract gap: {escalation}"));
    assert!(!reason["gaps"].as_array().expect("gaps").is_empty());

    app.cleanup().await;
}
