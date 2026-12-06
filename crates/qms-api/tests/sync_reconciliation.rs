//! Final plan section 3 items 7 and 8, section 9 gate 1: sync run declarations,
//! reconciliation against what was actually ingested, named explanations and
//! evidence freshness, driven through the real router and the real database.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{json, Value};

const RUN_WINDOW_START: &str = "2026-12-01T00:00:00Z";
const RUN_WINDOW_END: &str = "2026-12-02T00:00:00Z";
/// The business quantity every ingested fact of these runs carries.
const RECORD_QUANTITY: i64 = 480;

async fn ingest(
    app: &TestApp,
    system: &str,
    record_id: &str,
    sync_run_id: &str,
    unit: &str,
    occurred_at: &str,
    payload: Value,
) -> Value {
    ingest_with_quantity(
        app,
        system,
        record_id,
        sync_run_id,
        unit,
        occurred_at,
        payload,
        Some(RECORD_QUANTITY),
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn ingest_with_quantity(
    app: &TestApp,
    system: &str,
    record_id: &str,
    sync_run_id: &str,
    unit: &str,
    occurred_at: &str,
    payload: Value,
    quantity: Option<i64>,
) -> Value {
    let (status, body) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": system,
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": occurred_at,
                "unit": unit,
                "quantity": quantity,
                "payload": payload,
                "sync_run_id": sync_run_id,
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "ingest failed: {body}");
    body
}

fn inspection_payload() -> Value {
    json!({
        "test_code": "MICRO-01",
        "method_version": "M-1",
        "spec_version": "SPEC-1",
        "status": "ABNORMAL",
        "value": 480
    })
}

#[allow(clippy::too_many_arguments)]
async fn declare(
    app: &TestApp,
    token: &str,
    system: &str,
    run_id: &str,
    count: i64,
    unit: &str,
    window_start: &str,
    window_end: &str,
) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/sync-runs")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "source_system": system,
                "sync_run_id": run_id,
                "declared_record_count": count,
                "declared_quantity": count * RECORD_QUANTITY,
                "unit": unit,
                "window_start": window_start,
                "window_end": window_end,
                "dry_run": false
            })),
    )
    .await
}

fn blocker_codes(body: &Value) -> Vec<String> {
    body["closure_assessment"]["blockers"]
        .as_array()
        .map(|items| {
            items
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
async fn a_declared_run_is_reconciled_against_what_was_actually_ingested() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    ingest(
        &app,
        "LIMS",
        "REC-SYNC-A-1",
        "SYNC-A",
        "cfu_per_25g",
        "2026-12-01T08:00:00Z",
        inspection_payload(),
    )
    .await;
    ingest(
        &app,
        "LIMS",
        "REC-SYNC-A-2",
        "SYNC-A",
        "cfu_per_25g",
        "2026-12-01T09:00:00Z",
        inspection_payload(),
    )
    .await;

    let (status, declared) = declare(
        &app,
        SOURCE_TOKEN,
        "LIMS",
        "SYNC-A",
        2,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");
    assert_eq!(declared["reconciliation"]["status"], "MATCHED");
    assert_eq!(declared["reconciliation"]["difference"], 0);
    assert_eq!(declared["reconciliation"]["ingested_record_count"], 2);
    assert_eq!(declared["reconciliation"]["reconciled"], true);

    let run_id = declared["id"].as_str().expect("run id").to_string();
    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/sync-runs/{run_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["reconciliation"]["status"], "MATCHED");
    assert_eq!(detail["explanations"].as_array().map(Vec::len), Some(0));

    let (status, listed) = send(&app, Req::get("/api/v1/sync-runs").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let items = listed["items"].as_array().expect("items");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["sync_run_id"], "SYNC-A");

    app.cleanup().await;
}

#[tokio::test]
async fn a_missing_record_is_never_reconciled_until_a_named_owner_explains_it() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    ingest(
        &app,
        "LIMS",
        "REC-SYNC-B-1",
        "SYNC-B",
        "cfu_per_25g",
        "2026-12-01T08:00:00Z",
        inspection_payload(),
    )
    .await;
    ingest(
        &app,
        "LIMS",
        "REC-SYNC-B-2",
        "SYNC-B",
        "cfu_per_25g",
        "2026-12-01T09:00:00Z",
        inspection_payload(),
    )
    .await;

    let (status, declared) = declare(
        &app,
        SOURCE_TOKEN,
        "LIMS",
        "SYNC-B",
        3,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");
    let run_id = declared["id"].as_str().expect("run id").to_string();
    assert_eq!(
        declared["reconciliation"]["status"],
        "DIFFERENCE_UNEXPLAINED"
    );
    assert_eq!(declared["reconciliation"]["difference"], 1);
    assert_eq!(declared["reconciliation"]["reconciled"], false);

    // An agent may never sign off on why a source system delivered less.
    let (status, refused) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "dimension": "RECORD_COUNT",
                "difference": 1,
                "reason": "the agent thinks this is fine",
                "named_owner": "nobody@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_EXPLANATION_HUMAN_ONLY");
    assert_error_shape(&refused);
    assert!(audit_actions(&app, &qa)
        .await
        .contains(&"SECURITY_SYNC_EXPLANATION_REJECTED".to_string()));

    // A dimension that does not exist is refused.
    let (status, refused) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "SOMETHING_ELSE",
                "difference": 1,
                "reason": "sample cancelled",
                "named_owner": "owner@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_EXPLANATION_DIMENSION_INVALID");

    // An explanation without a reason or without a named owner is refused.
    let (status, refused) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "RECORD_COUNT",
                "difference": 1,
                "reason": "  ",
                "named_owner": "owner@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_EXPLANATION_REASON_REQUIRED");

    let (status, refused) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "RECORD_COUNT",
                "difference": 1,
                "reason": "sample cancelled",
                "named_owner": ""
            })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_EXPLANATION_OWNER_REQUIRED");

    // A zero difference may not be explained at all.
    let (status, refused) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "RECORD_COUNT",
                "difference": 0,
                "reason": "nothing",
                "named_owner": "owner@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_EXPLANATION_WITHOUT_DIFFERENCE");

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
    assert_eq!(explained["reconciliation"]["explained_difference"], 1);
    // The business quantity of the missing sample is a separate difference.
    assert_eq!(
        explained["reconciliation"]["status"],
        "DIFFERENCE_UNEXPLAINED"
    );
    assert_eq!(explained["reconciliation"]["reconciled"], false);
    assert_eq!(
        explained["explanation"]["named_owner"],
        "lims-data-owner@example.test"
    );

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
    assert_eq!(explained["reconciliation"]["status"], "EXPLAINED");
    assert_eq!(
        explained["reconciliation"]["explained_quantity_difference"],
        RECORD_QUANTITY
    );
    assert_eq!(explained["reconciliation"]["reconciled"], true);

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/sync-runs/{run_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let explanations = detail["explanations"].as_array().expect("explanations");
    assert_eq!(explanations.len(), 2);
    assert_eq!(explanations[0]["dimension"], "RECORD_COUNT");
    assert_eq!(explanations[1]["dimension"], "QUANTITY");
    assert_eq!(
        explanations[0]["reason"],
        "one sample was cancelled by the lab before analysis"
    );
    assert!(audit_actions(&app, &qa)
        .await
        .contains(&"SYNC_EXPLANATION_RECORDED".to_string()));

    // Once the run is reconciled there is nothing left to explain.
    let (status, refused) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "RECORD_COUNT",
                "difference": 1,
                "reason": "another",
                "named_owner": "owner@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_EXPLANATION_WITHOUT_DIFFERENCE");

    app.cleanup().await;
}

#[tokio::test]
async fn a_business_quantity_gap_alone_keeps_the_run_unreconciled() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    ingest(
        &app,
        "LIMS",
        "REC-SYNC-Q-1",
        "SYNC-Q",
        "cfu_per_25g",
        "2026-12-01T08:00:00Z",
        inspection_payload(),
    )
    .await;

    // One record arrived, but the source system declared twice the quantity.
    let (status, declared) = send(
        &app,
        Req::post("/api/v1/sync-runs")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "sync_run_id": "SYNC-Q",
                "declared_record_count": 1,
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
    assert_eq!(declared["reconciliation"]["difference"], 0);
    assert_eq!(
        declared["reconciliation"]["quantity_difference"],
        RECORD_QUANTITY
    );
    assert_eq!(
        declared["reconciliation"]["status"],
        "DIFFERENCE_UNEXPLAINED"
    );

    // Explaining the record count would be an explanation for a dimension that
    // has no difference.
    let (status, refused) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "RECORD_COUNT",
                "difference": 1,
                "reason": "the record count is fine",
                "named_owner": "lims-data-owner@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_EXPLANATION_WITHOUT_DIFFERENCE");

    let (status, explained) = send(
        &app,
        Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "dimension": "QUANTITY",
                "difference": RECORD_QUANTITY,
                "reason": "the lab re-tested the sample and reported half the count",
                "named_owner": "lims-data-owner@example.test"
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{explained}");
    assert_eq!(explained["reconciliation"]["status"], "EXPLAINED");
    assert_eq!(explained["reconciliation"]["reconciled"], true);

    app.cleanup().await;
}

#[tokio::test]
async fn a_declared_quantity_the_ingested_facts_cannot_prove_keeps_the_run_unreconciled() {
    let app = create_app().await;

    ingest_with_quantity(
        &app,
        "LIMS",
        "REC-SYNC-U-1",
        "SYNC-U",
        "cfu_per_25g",
        "2026-12-01T08:00:00Z",
        inspection_payload(),
        None,
    )
    .await;

    let (status, declared) = send(
        &app,
        Req::post("/api/v1/sync-runs")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "sync_run_id": "SYNC-U",
                "declared_record_count": 1,
                "declared_quantity": RECORD_QUANTITY,
                "unit": "cfu_per_25g",
                "window_start": RUN_WINDOW_START,
                "window_end": RUN_WINDOW_END,
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");
    assert_eq!(
        declared["reconciliation"]["status"],
        "QUANTITY_UNVERIFIABLE"
    );
    assert_eq!(declared["reconciliation"]["quantity_missing_records"], 1);
    assert_eq!(declared["reconciliation"]["reconciled"], false);

    app.cleanup().await;
}

#[tokio::test]
async fn a_unit_the_declaration_never_announced_and_a_fact_outside_the_window_keep_a_run_unreconciled(
) {
    let app = create_app().await;

    ingest(
        &app,
        "LIMS",
        "REC-SYNC-C-1",
        "SYNC-C",
        "cfu_per_g",
        "2026-12-01T08:00:00Z",
        inspection_payload(),
    )
    .await;
    let (status, declared) = declare(
        &app,
        SOURCE_TOKEN,
        "LIMS",
        "SYNC-C",
        1,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");
    assert_eq!(declared["reconciliation"]["status"], "UNIT_MISMATCH");
    assert_eq!(
        declared["reconciliation"]["unit_mismatches"][0],
        "cfu_per_g"
    );
    assert_eq!(declared["reconciliation"]["reconciled"], false);

    ingest(
        &app,
        "LIMS",
        "REC-SYNC-D-1",
        "SYNC-D",
        "cfu_per_25g",
        "2026-11-30T08:00:00Z",
        inspection_payload(),
    )
    .await;
    let (status, declared) = declare(
        &app,
        SOURCE_TOKEN,
        "LIMS",
        "SYNC-D",
        1,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");
    assert_eq!(declared["reconciliation"]["status"], "WINDOW_MISMATCH");
    assert_eq!(declared["reconciliation"]["out_of_window_records"], 1);
    assert_eq!(declared["reconciliation"]["reconciled"], false);

    app.cleanup().await;
}

#[tokio::test]
async fn a_source_system_may_only_declare_its_own_runs_and_a_redeclaration_must_match() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let other = tenant_b_token(&app).await;

    // The connector bound to other systems may not speak for LIMS.
    let (status, refused) = declare(
        &app,
        SOURCE_B_TOKEN,
        "LIMS",
        "SYNC-E",
        1,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(error_code(&refused), "SOURCE_SYSTEM_NOT_ALLOWED");

    // Neither may an agent declare on behalf of a source system.
    let (status, refused) = declare(
        &app,
        AGENT_TOKEN,
        "LIMS",
        "SYNC-E",
        1,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(error_code(&refused), "AGENT_NOT_PERMITTED");

    let (status, declared) = declare(
        &app,
        SOURCE_TOKEN,
        "LIMS",
        "SYNC-E",
        1,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");
    let run_id = declared["id"].as_str().expect("run id").to_string();

    let (status, listed) = send(&app, Req::get("/api/v1/sync-runs").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["items"].as_array().map(Vec::len), Some(1));

    // Repeating the identical declaration is idempotent.
    let (status, repeated) = declare(
        &app,
        SOURCE_TOKEN,
        "LIMS",
        "SYNC-E",
        1,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{repeated}");
    assert_eq!(repeated["id"], declared["id"]);

    // A different count for the same run is a conflict, never a silent rewrite.
    let (status, conflict) = declare(
        &app,
        SOURCE_TOKEN,
        "LIMS",
        "SYNC-E",
        5,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(error_code(&conflict), "SYNC_RUN_DECLARATION_CONFLICT");

    // Declarations never cross a tenant boundary.
    let (status, listed) = send(&app, Req::get("/api/v1/sync-runs").token(&other)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["items"].as_array().map(Vec::len), Some(0));

    let (status, missing) = send(
        &app,
        Req::get(&format!("/api/v1/sync-runs/{run_id}")).token(&other),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{missing}");
    assert_eq!(error_code(&missing), "SYNC_RUN_NOT_FOUND");

    app.cleanup().await;
}

#[tokio::test]
async fn an_unreconciled_run_and_a_silent_feed_both_block_closing_the_event() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let director = director_token(&app).await;

    let record = ingest(
        &app,
        "LIMS",
        "REC-SYNC-F-1",
        "SYNC-F",
        "cfu_per_25g",
        "2026-12-01T08:00:00Z",
        inspection_payload(),
    )
    .await;
    let record_id = record["id"].as_str().expect("record id").to_string();

    let (status, event) = send(
        &app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": record_id,
                "rule_id": "RULE_INSPECTION_ABNORMAL",
                "severity": "MAJOR",
                "title": "abnormal inspection result",
                "description": "gate 1 evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{event}");
    let event_id = event["id"].as_str().expect("event id").to_string();

    // Two records were declared, one arrived.
    let (status, declared) = declare(
        &app,
        SOURCE_TOKEN,
        "LIMS",
        "SYNC-F",
        2,
        "cfu_per_25g",
        RUN_WINDOW_START,
        RUN_WINDOW_END,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");
    let run_id = declared["id"].as_str().expect("run id").to_string();

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    let codes = blocker_codes(&detail);
    assert!(
        codes.contains(&"SOURCE_SYNC_UNRECONCILED".to_string()),
        "{codes:?}"
    );
    let blocker = detail["closure_assessment"]["blockers"]
        .as_array()
        .expect("blockers")
        .iter()
        .find(|blocker| blocker["code"] == "SOURCE_SYNC_UNRECONCILED")
        .expect("the sync blocker");
    assert_eq!(blocker["source_system"], "LIMS");
    assert_eq!(blocker["sync_run_id"], "SYNC-F");

    // Signing the event closed is refused while the run is unreconciled.
    let (status, refused) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(&director)
            .idem(&idem_key())
            .body(json!({
                "password": DIRECTOR_PASSWORD,
                "signing_meaning": "CLOSE",
                "to_state": "CLOSED",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(error_code(&refused), "CLOSURE_BLOCKED");
    let refused_codes: Vec<String> = refused["details"]["blockers"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .map(|blocker| blocker["code"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default();
    assert!(
        refused_codes.contains(&"SOURCE_SYNC_UNRECONCILED".to_string()),
        "{refused_codes:?}"
    );

    // The named explanations clear the reconciliation blocker.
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
    assert_eq!(explained["reconciliation"]["reconciled"], false);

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
    assert_eq!(explained["reconciliation"]["reconciled"], true);

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert!(
        !blocker_codes(&detail).contains(&"SOURCE_SYNC_UNRECONCILED".to_string()),
        "{:?}",
        blocker_codes(&detail)
    );

    // A silent feed is visible and blocks closure as well.
    let (status, refused) = send(
        &app,
        Req::new(Method::PUT, "/api/v1/source-freshness/LIMS")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(json!({"max_age_seconds": 1})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(error_code(&refused), "FRESHNESS_POLICY_HUMAN_ONLY");

    let (status, policy) = send(
        &app,
        Req::new(Method::PUT, "/api/v1/source-freshness/LIMS")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({"max_age_seconds": 1})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{policy}");

    // The feed stops delivering: the newest record ages past the agreed limit.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;

    let (status, freshness) = send(&app, Req::get("/api/v1/source-freshness").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{freshness}");
    let lims = freshness["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["source_system"] == "LIMS")
        .expect("LIMS freshness");
    assert_eq!(lims["status"], "STALE");
    assert_eq!(lims["max_age_seconds"], 1);
    assert_eq!(lims["declared_run_count"], 1);
    assert_eq!(lims["unreconciled_runs"].as_array().map(Vec::len), Some(0));
    assert!(lims["age_seconds"].as_i64().expect("age") > 1);

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert!(
        blocker_codes(&detail).contains(&"SOURCE_EVIDENCE_STALE".to_string()),
        "{:?}",
        blocker_codes(&detail)
    );

    app.cleanup().await;
}

#[allow(clippy::too_many_arguments)]
async fn declare_import(
    app: &TestApp,
    system: &str,
    run_id: &str,
    count: i64,
    unit: &str,
    window_start: &str,
    window_end: &str,
    snapshot_boundary: Option<&str>,
) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/sync-runs")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": system,
                "sync_run_id": run_id,
                "declared_record_count": count,
                "declared_quantity": count * RECORD_QUANTITY,
                "unit": unit,
                "window_start": window_start,
                "window_end": window_end,
                "run_kind": "HISTORICAL_IMPORT",
                "snapshot_boundary": snapshot_boundary,
                "dry_run": false
            })),
    )
    .await
}

async fn mes_checkpoint(app: &TestApp, token: &str) -> Value {
    let (status, freshness) = send(app, Req::get("/api/v1/source-freshness").token(token)).await;
    assert_eq!(status, StatusCode::OK, "{freshness}");
    freshness["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["source_system"] == "MES")
        .expect("MES freshness")["checkpoint"]
        .clone()
}

#[tokio::test]
async fn a_historical_import_is_reconciled_once_and_its_snapshot_boundary_becomes_the_checkpoint() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    ingest(
        &app,
        "MES",
        "REC-IMPORT-1",
        "IMPORT-1",
        "kg",
        "2026-11-01T08:00:00Z",
        inspection_payload(),
    )
    .await;

    // An import that does not say where its snapshot ends cannot be reconciled.
    let (status, refused) = declare_import(
        &app,
        "MES",
        "IMPORT-1",
        1,
        "kg",
        "2026-11-01T00:00:00Z",
        "2026-12-01T00:00:00Z",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_IMPORT_BOUNDARY_REQUIRED");

    let (status, declared) = declare_import(
        &app,
        "MES",
        "IMPORT-1",
        1,
        "kg",
        "2026-11-01T00:00:00Z",
        "2026-12-01T00:00:00Z",
        Some("2026-11-15T00:00:00Z"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{declared}");
    assert_eq!(declared["run_kind"], "HISTORICAL_IMPORT");
    assert_eq!(declared["snapshot_boundary"], "2026-11-15T00:00:00Z");
    assert_eq!(declared["covered_through"], Value::Null);
    assert_eq!(declared["reconciliation"]["status"], "MATCHED");
    assert_eq!(
        declared["reconciliation"]["effective_window_end"],
        "2026-11-15T00:00:00Z"
    );

    // The snapshot boundary is the checkpoint the next run has to continue from.
    let checkpoint = mes_checkpoint(&app, &qa).await;
    assert_eq!(checkpoint["covered_through"], "2026-11-15T00:00:00Z");
    assert_eq!(checkpoint["last_sync_run_id"], "IMPORT-1");

    // A second import may not count again what the checkpoint already covers.
    let (status, refused) = declare_import(
        &app,
        "MES",
        "IMPORT-2",
        1,
        "kg",
        "2026-11-01T00:00:00Z",
        "2026-12-01T00:00:00Z",
        Some("2026-11-10T00:00:00Z"),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_IMPORT_BOUNDARY_NOT_ADVANCING");

    assert!(audit_actions(&app, &qa)
        .await
        .contains(&"SOURCE_SYNC_CHECKPOINT_ADVANCED".to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn an_incremental_run_crossing_the_import_window_neither_loses_nor_double_counts() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    ingest(
        &app,
        "MES",
        "REC-CROSS-IMPORT",
        "IMPORT-CROSS",
        "kg",
        "2026-11-01T08:00:00Z",
        inspection_payload(),
    )
    .await;
    let (status, import) = declare_import(
        &app,
        "MES",
        "IMPORT-CROSS",
        1,
        "kg",
        "2026-11-01T00:00:00Z",
        "2026-11-15T00:00:00Z",
        Some("2026-11-15T00:00:00Z"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{import}");
    assert_eq!(import["reconciliation"]["status"], "MATCHED");
    let import_id = import["id"].as_str().expect("import id").to_string();

    // The incremental run starts before the boundary and delivers one record in
    // the covered range and one after it.
    ingest(
        &app,
        "MES",
        "REC-CROSS-COVERED",
        "INC-CROSS",
        "kg",
        "2026-11-10T08:00:00Z",
        inspection_payload(),
    )
    .await;
    ingest(
        &app,
        "MES",
        "REC-CROSS-NEW",
        "INC-CROSS",
        "kg",
        "2026-11-20T08:00:00Z",
        inspection_payload(),
    )
    .await;

    let (status, run) = declare(
        &app,
        SOURCE_TOKEN,
        "MES",
        "INC-CROSS",
        2,
        "kg",
        "2026-11-01T00:00:00Z",
        "2026-12-01T00:00:00Z",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    assert_eq!(run["run_kind"], "INCREMENTAL");
    assert_eq!(run["covered_through"], "2026-11-15T00:00:00Z");
    let reconciliation = &run["reconciliation"];
    assert_eq!(
        reconciliation["effective_window_start"],
        "2026-11-15T00:00:00Z"
    );
    // The record in the covered range is reported, never counted a second time.
    assert_eq!(reconciliation["ingested_record_count"], 1);
    assert_eq!(reconciliation["already_covered_records"], 1);
    assert_eq!(reconciliation["difference"], 1);
    assert_eq!(reconciliation["status"], "DIFFERENCE_UNEXPLAINED");
    let run_id = run["id"].as_str().expect("run id").to_string();

    // The import is untouched by the run that crossed it.
    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/sync-runs/{import_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["reconciliation"]["ingested_record_count"], 1);
    assert_eq!(detail["reconciliation"]["status"], "MATCHED");

    // The covered record is retained as evidence, not dropped.
    let (status, records) = send(&app, Req::get("/api/v1/source-records").token(&qa)).await;
    assert_eq!(status, StatusCode::OK, "{records}");
    assert!(records["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|item| item["source_record_id"] == "REC-CROSS-COVERED"));

    for (dimension, difference) in [("RECORD_COUNT", 1), ("QUANTITY", RECORD_QUANTITY)] {
        let (status, explained) = send(
            &app,
            Req::post(&format!("/api/v1/sync-runs/{run_id}/explanations"))
                .token(&qa)
                .idem(&idem_key())
                .body(json!({
                    "dimension": dimension,
                    "difference": difference,
                    "reason": "the record belongs to the imported snapshot",
                    "named_owner": "mes-data-owner@example.test"
                })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{explained}");
    }

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/sync-runs/{run_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["reconciliation"]["status"], "EXPLAINED");

    // The reconciled run moved the checkpoint to the end of the window it covered.
    let checkpoint = mes_checkpoint(&app, &qa).await;
    assert_eq!(checkpoint["covered_through"], "2026-12-01T00:00:00Z");
    assert_eq!(checkpoint["last_sync_run_id"], "INC-CROSS");

    // A run that starts after the checkpoint would leave a gap and is refused.
    let (status, refused) = declare(
        &app,
        SOURCE_TOKEN,
        "MES",
        "INC-GAP",
        1,
        "kg",
        "2026-12-02T00:00:00Z",
        "2026-12-03T00:00:00Z",
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "SYNC_RUN_WINDOW_GAP");

    app.cleanup().await;
}
