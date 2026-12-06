//! Final plan section 3 item 12: the delivery package, driven through the real
//! router and the real database.
//!
//! The package is only worth handing over when it tells the truth about what
//! the tenant holds, so every one of the six deliverables is asserted against
//! real rows: an unmapped source, an unexplained difference, a gate without
//! evidence, an unapproved SOP and a broken feed nobody is named for all have
//! to show up as blockers instead of being quietly omitted.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{json, Value};

const RUN_WINDOW_START: &str = "2026-12-01T00:00:00Z";
const RUN_WINDOW_END: &str = "2026-12-02T00:00:00Z";
const RECORD_QUANTITY: i64 = 480;

const GATES: [&str; 5] = [
    "DATA_INGESTION",
    "QUALITY_EXECUTION",
    "BUSINESS_CLOSURE",
    "SECURITY_CONTINUITY",
    "GO_LIVE_SIGNOFF",
];

fn matrix_body() -> Value {
    json!({
        "dataset": "microbiological inspection results",
        "master_system": "LIMS",
        "business_owner": "qa-lims-owner@example.test",
        "interface_owner": "lims-data-owner@example.test",
        "access_scope": "read inspection results for SITE-A",
        "quality_purpose": "release decisions and CAPA evidence",
        "retention_requirement": "keep 3 years after the batch shelf life",
        "risk_level": "HIGH",
        "dry_run": false
    })
}

fn contract_body() -> Value {
    json!({
        "dataset": "microbiological inspection results",
        "risk_level": "HIGH",
        "required_fields": [
            { "path": "sample_id", "kind": "TEXT" },
            { "path": "result_value", "kind": "NUMBER" }
        ],
        "mapped_fields": ["sample_id", "result_value", "method"],
        "denominator": "DECLARED_RECORDS",
        "minimum_completeness_bps": 9000,
        "max_age_seconds": 86400,
        "history_from": "2026-01-01T00:00:00Z",
        "dry_run": false
    })
}

fn inspection_payload() -> Value {
    json!({
        "sample_id": "SAMPLE-1",
        "result_value": 480,
        "test_code": "MICRO-01",
        "method_version": "M-1",
        "spec_version": "SPEC-1",
        "status": "ABNORMAL"
    })
}

fn clean_evidence() -> Value {
    json!([{ "item": "真实批次全链路", "expected": "100%", "actual": "100%" }])
}

async fn package(app: &TestApp, token: &str) -> Value {
    let (status, body) = send(app, Req::get("/api/v1/delivery/package").token(token)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

fn blocker_codes(body: &Value) -> Vec<String> {
    body["blockers"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|blocker| blocker["code"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn deliverable_present(body: &Value, deliverable: &str) -> bool {
    body["deliverables"]
        .as_array()
        .expect("deliverables")
        .iter()
        .find(|item| item["deliverable"] == deliverable)
        .map(|item| item["present"] == json!(true))
        .expect("the deliverable is listed")
}

async fn set_matrix(app: &TestApp, token: &str, system: &str) -> (StatusCode, Value) {
    send(
        app,
        Req::new(
            Method::PUT,
            &format!("/api/v1/source-responsibilities/{system}"),
        )
        .token(token)
        .idem(&idem_key())
        .body(matrix_body()),
    )
    .await
}

async fn set_contract(app: &TestApp, token: &str, system: &str) -> (StatusCode, Value) {
    send(
        app,
        Req::new(Method::PUT, &format!("/api/v1/source-contracts/{system}"))
            .token(token)
            .idem(&idem_key())
            .body(contract_body()),
    )
    .await
}

async fn ingest(app: &TestApp, record_id: &str, run_id: &str) -> Value {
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
                "occurred_at": "2026-12-01T08:00:00Z",
                "unit": "cfu_per_25g",
                "quantity": RECORD_QUANTITY,
                "payload": inspection_payload(),
                "sync_run_id": run_id,
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "ingest failed: {body}");
    body
}

async fn declare_run(
    app: &TestApp,
    token: &str,
    run_id: &str,
    declared_count: i64,
    declared_quantity: i64,
) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/sync-runs")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "sync_run_id": run_id,
                "declared_record_count": declared_count,
                "declared_quantity": declared_quantity,
                "unit": "cfu_per_25g",
                "window_start": RUN_WINDOW_START,
                "window_end": RUN_WINDOW_END,
                "dry_run": false
            })),
    )
    .await
}

async fn record_round(app: &TestApp, token: &str, gate: &str) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/acceptance/rounds")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "gate": gate,
                "round": 1,
                "version": "1.0.0",
                "environment": "tenant-a pilot",
                "sample": "batch 2026-11-01",
                "owner": "fde-1",
                "evidence": clean_evidence(),
                "defects": [],
                "dry_run": false
            })),
    )
    .await
}

async fn sign_off_sop(app: &TestApp, token: &str) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/acceptance/gates/GO_LIVE_SIGNOFF/sign-off")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "item": "OPERATING_SOP",
                "statement": "运行SOP已由客户授权负责人批准",
                "dry_run": false
            })),
    )
    .await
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
async fn a_tenant_that_handed_nothing_over_is_missing_the_evidence_and_the_sop() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let body = package(&app, &qa).await;
    assert_eq!(body["complete"], json!(false), "{body}");

    // Every gate has to carry test evidence, and the SOP has to be approved.
    for gate in GATES {
        assert!(
            blocker_codes(&body).contains(&"DELIVERY_TEST_EVIDENCE_MISSING".to_string()),
            "gate {gate} without evidence must block: {body}"
        );
    }
    assert!(blocker_codes(&body).contains(&"DELIVERY_RUN_SOP_NOT_APPROVED".to_string()));
    assert!(!deliverable_present(&body, "TEST_EVIDENCE"));
    assert!(!deliverable_present(&body, "RUN_SOP"));

    // The data exit is always offered, and it is human-only and audited.
    assert!(deliverable_present(&body, "DATA_EXIT"), "{body}");
    assert_eq!(body["data_exit"]["human_only"], json!(true));
    assert_eq!(body["data_exit"]["audited"], json!(true));
    assert!(body["data_exit"]["object_types"]
        .as_array()
        .is_some_and(|types| types.iter().any(|item| item == "ATTACHMENT")));

    assert!(audit_actions(&app, &qa)
        .await
        .contains(&"DELIVERY_PACKAGE_ISSUED".to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn an_unmapped_source_and_an_unexplained_difference_block_the_package() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    ingest(&app, "REC-DELIVERY-1", "SYNC-DELIVERY-1").await;
    // One record is missing, so the record count has to be explained.
    let (status, declared) = declare_run(&app, &qa, "SYNC-DELIVERY-1", 2, RECORD_QUANTITY).await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");

    let body = package(&app, &qa).await;
    let codes = blocker_codes(&body);
    assert!(
        codes.contains(&"DELIVERY_SOURCE_MAPPING_MISSING".to_string()),
        "{body}"
    );
    assert!(
        codes.contains(&"DELIVERY_RECONCILIATION_UNEXPLAINED".to_string()),
        "{body}"
    );
    // A broken feed nobody is named for may not be escalated into silence.
    assert!(
        codes.contains(&"DELIVERY_ALERT_OWNER_MISSING".to_string()),
        "{body}"
    );
    assert!(!deliverable_present(&body, "SOURCE_MAPPING"));
    assert!(!deliverable_present(&body, "RECONCILIATION_REPORT"));
    assert!(!deliverable_present(&body, "ALERT_OWNERS"));

    let mapping = body["source_mapping"].as_array().expect("source_mapping");
    assert!(mapping.is_empty(), "nothing was mapped yet: {body}");
    let report = body["reconciliation_report"]
        .as_array()
        .expect("reconciliation_report");
    assert_eq!(report.len(), 1, "{body}");
    assert_eq!(report[0]["sync_run_id"], "SYNC-DELIVERY-1");
    assert_eq!(report[0]["difference"], json!(1));
    assert_eq!(report[0]["reconciled"], json!(false));
    let run_pk = report[0]["id"].as_str().expect("run id").to_string();

    // Naming the owners turns the silent escalation into one that reaches them.
    let (status, matrix) = set_matrix(&app, &qa, "LIMS").await;
    assert_eq!(status, StatusCode::OK, "{matrix}");
    let (status, contract) = set_contract(&app, &qa, "LIMS").await;
    assert_eq!(status, StatusCode::OK, "{contract}");

    let body = package(&app, &qa).await;
    let codes = blocker_codes(&body);
    assert!(
        !codes.contains(&"DELIVERY_SOURCE_MAPPING_MISSING".to_string()),
        "{body}"
    );
    assert!(
        !codes.contains(&"DELIVERY_ALERT_OWNER_MISSING".to_string()),
        "{body}"
    );
    assert!(
        codes.contains(&"DELIVERY_RECONCILIATION_UNEXPLAINED".to_string()),
        "the difference is still unexplained: {body}"
    );
    assert!(deliverable_present(&body, "SOURCE_MAPPING"), "{body}");
    assert!(deliverable_present(&body, "ALERT_OWNERS"), "{body}");

    let owners = body["alert_owners"].as_array().expect("alert_owners");
    assert_eq!(owners.len(), 1, "{body}");
    assert_eq!(owners[0]["source_system"], "LIMS");
    assert_eq!(owners[0]["business_owner"], "qa-lims-owner@example.test");
    assert_eq!(owners[0]["interface_owner"], "lims-data-owner@example.test");
    assert!(owners[0]["reasons"]
        .as_array()
        .is_some_and(|reasons| reasons.iter().any(|reason| reason == "UNRECONCILED_RUN")));

    // Only a named explanation closes the difference.
    let (status, explained) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_pk}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "RECORD_COUNT",
                "difference": 1,
                "reason": "源系统在窗口内撤回了该记录",
                "named_owner": "lims-data-owner@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{explained}");

    let body = package(&app, &qa).await;
    assert!(
        !blocker_codes(&body).contains(&"DELIVERY_RECONCILIATION_UNEXPLAINED".to_string()),
        "{body}"
    );
    assert!(
        deliverable_present(&body, "RECONCILIATION_REPORT"),
        "{body}"
    );
    assert_eq!(body["reconciliation_report"][0]["reconciled"], json!(true));
    assert_eq!(
        body["reconciliation_report"][0]["explanations"][0]["named_owner"],
        "lims-data-owner@example.test"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_proven_connection_hands_over_all_six_deliverables() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let director = director_token(&app).await;

    let (status, matrix) = set_matrix(&app, &qa, "LIMS").await;
    assert_eq!(status, StatusCode::OK, "{matrix}");
    let (status, contract) = set_contract(&app, &qa, "LIMS").await;
    assert_eq!(status, StatusCode::OK, "{contract}");

    ingest(&app, "REC-DELIVERY-2", "SYNC-DELIVERY-2").await;
    let (status, declared) = declare_run(&app, &qa, "SYNC-DELIVERY-2", 1, RECORD_QUANTITY).await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");

    for gate in GATES {
        let (status, round) = record_round(&app, &qa, gate).await;
        assert_eq!(status, StatusCode::CREATED, "round for {gate}: {round}");
    }
    let (status, sop) = sign_off_sop(&app, &director).await;
    assert_eq!(status, StatusCode::CREATED, "{sop}");

    let body = package(&app, &qa).await;
    assert_eq!(body["complete"], json!(true), "unexpected blockers: {body}");
    assert!(blocker_codes(&body).is_empty(), "{body}");
    for deliverable in [
        "SOURCE_MAPPING",
        "TEST_EVIDENCE",
        "RECONCILIATION_REPORT",
        "RUN_SOP",
        "ALERT_OWNERS",
        "DATA_EXIT",
    ] {
        assert!(
            deliverable_present(&body, deliverable),
            "{deliverable} must be present: {body}"
        );
    }

    let mapping = &body["source_mapping"][0];
    assert_eq!(mapping["source_system"], "LIMS");
    assert_eq!(mapping["business_owner"], "qa-lims-owner@example.test");
    assert_eq!(mapping["interface_owner"], "lims-data-owner@example.test");
    assert_eq!(mapping["master_system"], "LIMS");
    assert!(mapping["mapped_fields"]
        .as_array()
        .is_some_and(|fields| fields.iter().any(|field| field == "sample_id")));
    assert_eq!(mapping["denominator"], "DECLARED_RECORDS");

    assert_eq!(body["test_evidence"].as_array().map(Vec::len), Some(5));
    assert_eq!(body["reconciliation_report"][0]["status"], "MATCHED");
    assert_eq!(body["reconciliation_report"][0]["reconciled"], json!(true));
    assert_eq!(body["run_sop"]["approved"], json!(true));
    assert!(body["run_sop"]["statement"]
        .as_str()
        .is_some_and(|statement| statement.contains("运行SOP")));

    app.cleanup().await;
}
