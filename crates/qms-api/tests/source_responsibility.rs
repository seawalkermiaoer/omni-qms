//! Final plan section 3 item 1 and section 9 gate 1: the data source
//! responsibility matrix and the escalation of a broken feed to its named
//! owners, driven through the real router and the real database.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{json, Value};

const RUN_WINDOW_START: &str = "2026-12-01T00:00:00Z";
const RUN_WINDOW_END: &str = "2026-12-02T00:00:00Z";
/// The business quantity every ingested fact of these runs carries.
const RECORD_QUANTITY: i64 = 480;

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

async fn set_matrix(app: &TestApp, token: &str, system: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Req::new(
            Method::PUT,
            &format!("/api/v1/source-responsibilities/{system}"),
        )
        .token(token)
        .idem(&idem_key())
        .body(body),
    )
    .await
}

async fn ingest(app: &TestApp, record_id: &str, sync_run_id: &str) -> Value {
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
                "payload": {
                    "test_code": "MICRO-01",
                    "method_version": "M-1",
                    "spec_version": "SPEC-1",
                    "status": "ABNORMAL",
                    "value": 480
                },
                "sync_run_id": sync_run_id,
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "ingest failed: {body}");
    body
}

async fn lims_freshness(app: &TestApp, token: &str) -> Value {
    let (status, body) = send(app, Req::get("/api/v1/source-freshness").token(token)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["source_system"] == "LIMS")
        .cloned()
        .expect("LIMS freshness")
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
async fn only_a_human_may_register_who_answers_for_a_source_system() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let other = tenant_b_token(&app).await;

    // An agent may never declare who is accountable for a dataset.
    let (status, refused) = set_matrix(&app, AGENT_TOKEN, "LIMS", matrix_body()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(error_code(&refused), "RESPONSIBILITY_HUMAN_ONLY");
    assert_error_shape(&refused);
    assert!(audit_actions(&app, &qa)
        .await
        .contains(&"SECURITY_RESPONSIBILITY_REJECTED".to_string()));

    // An entry without a named owner is not a responsibility matrix entry.
    let mut missing_owner = matrix_body();
    missing_owner["business_owner"] = json!("  ");
    let (status, refused) = set_matrix(&app, &qa, "LIMS", missing_owner).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(
        error_code(&refused),
        "RESPONSIBILITY_BUSINESS_OWNER_REQUIRED"
    );

    let mut missing_retention = matrix_body();
    missing_retention["retention_requirement"] = json!("");
    let (status, refused) = set_matrix(&app, &qa, "LIMS", missing_retention).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(
        error_code(&refused),
        "RESPONSIBILITY_RETENTION_REQUIREMENT_REQUIRED"
    );

    let mut unknown_risk = matrix_body();
    unknown_risk["risk_level"] = json!("EXTREME");
    let (status, refused) = set_matrix(&app, &qa, "LIMS", unknown_risk).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "RESPONSIBILITY_RISK_LEVEL_INVALID");

    let (status, registered) = set_matrix(&app, &qa, "LIMS", matrix_body()).await;
    assert_eq!(status, StatusCode::OK, "{registered}");
    assert_eq!(registered["source_system"], "LIMS");
    assert_eq!(registered["business_owner"], "qa-lims-owner@example.test");
    assert_eq!(
        registered["interface_owner"],
        "lims-data-owner@example.test"
    );
    assert_eq!(registered["risk_level"], "HIGH");

    let (status, listed) = send(&app, Req::get("/api/v1/source-responsibilities").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let items = listed["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["dataset"], "microbiological inspection results");

    // A second tenant never sees the matrix of the first one.
    let (status, listed) = send(
        &app,
        Req::get("/api/v1/source-responsibilities").token(&other),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["items"].as_array().map(Vec::len), Some(0));

    assert!(audit_actions(&app, &qa)
        .await
        .contains(&"SOURCE_RESPONSIBILITY_SET".to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn a_broken_feed_is_escalated_to_the_named_owners_and_a_healthy_one_is_not() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    ingest(&app, "REC-RESP-1", "SYNC-RESP").await;

    // One record was declared as two: the run stays unreconciled.
    let (status, declared) = send(
        &app,
        Req::post("/api/v1/sync-runs")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "sync_run_id": "SYNC-RESP",
                "declared_record_count": 2,
                "declared_quantity": RECORD_QUANTITY * 2,
                "unit": "cfu_per_25g",
                "window_start": RUN_WINDOW_START,
                "window_end": RUN_WINDOW_END,
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");
    let run_id = declared["id"].as_str().expect("run id").to_string();

    // Without a matrix entry the platform cannot name anybody.
    let lims = lims_freshness(&app, &qa).await;
    assert!(lims["responsibility"].is_null(), "{lims}");
    assert!(lims["escalation"].is_null(), "{lims}");
    assert_eq!(lims["freshness_limit_agreed"], false);

    let (status, registered) = set_matrix(&app, &qa, "LIMS", matrix_body()).await;
    assert_eq!(status, StatusCode::OK, "{registered}");

    let lims = lims_freshness(&app, &qa).await;
    assert_eq!(lims["responsibility"]["risk_level"], "HIGH");
    assert_eq!(lims["responsibility"]["master_system"], "LIMS");
    let escalation = &lims["escalation"];
    assert_eq!(escalation["business_owner"], "qa-lims-owner@example.test");
    assert_eq!(
        escalation["interface_owner"],
        "lims-data-owner@example.test"
    );
    assert_eq!(escalation["risk_level"], "HIGH");
    let reasons = escalation["reasons"].as_array().expect("reasons");
    assert_eq!(reasons.len(), 1);
    assert_eq!(reasons[0]["reason"], "UNRECONCILED_RUN");
    assert_eq!(reasons[0]["sync_run_id"], "SYNC-RESP");

    // The named explanations clear the escalation.
    let (status, explained) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "RECORD_COUNT",
                "difference": 1,
                "reason": "one sample was cancelled by the lab before analysis",
                "named_owner": "lims-data-owner@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{explained}");

    let (status, explained) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "QUANTITY",
                "difference": RECORD_QUANTITY,
                "reason": "the cancelled sample carried 480 cfu_per_25g",
                "named_owner": "lims-data-owner@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{explained}");

    let lims = lims_freshness(&app, &qa).await;
    assert!(lims["escalation"].is_null(), "{lims}");

    // A feed that stops delivering is escalated as stale evidence.
    let (status, policy) = send(
        &app,
        Req::new(Method::PUT, "/api/v1/source-freshness/LIMS")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({"max_age_seconds": 1})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{policy}");

    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    let lims = lims_freshness(&app, &qa).await;
    assert_eq!(lims["status"], "STALE");
    assert_eq!(lims["freshness_limit_agreed"], true);
    let reasons = lims["escalation"]["reasons"]
        .as_array()
        .expect("reasons")
        .clone();
    assert_eq!(reasons.len(), 1);
    assert_eq!(reasons[0]["reason"], "EVIDENCE_STALE");
    assert!(reasons[0]["age_seconds"].as_i64().expect("age") > 1);

    app.cleanup().await;
}
