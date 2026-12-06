//! Final plan section 8 against real PostgreSQL: versioned retention rules,
//! legal holds and disposal approval.
//!
//! A record may only be disposed of when every applicable rule is satisfied and
//! no hold is open; approving a disposal records the approval and never deletes
//! evidence.

mod common;

use common::*;
use serde_json::{json, Value};

fn rule_body(category: &str, regulation: &str, version: i64, months: Option<i64>) -> Value {
    json!({
        "record_category": category,
        "regulation_ref": regulation,
        "version": version,
        "months_after_shelf_life": months,
        "minimum_years": serde_json::Value::Null,
        "dry_run": false
    })
}

async fn create_product(app: &TestApp, token: &str, shelf_life_end: &str) -> String {
    let (status, body) = send(
        app,
        Req::post("/api/v1/objects/RiskItem/records")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "title": "Retention test record",
                "category": "QUALITY",
                "severity": "MEDIUM",
                "record_category": "INCOMING_INSPECTION",
                "product_ref": "PROD-RET-1",
                "shelf_life_end": shelf_life_end,
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    body["id"].as_str().expect("record id").to_string()
}

async fn register_rule(app: &TestApp, token: &str, body: Value) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/retention/rules")
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn evaluate(
    app: &TestApp,
    token: &str,
    object_type: &str,
    object_id: &str,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::get(&format!(
            "/api/v1/retention/objects/{object_type}/{object_id}"
        ))
        .token(token),
    )
    .await
}

fn blocker_codes(body: &Value) -> Vec<String> {
    body["decision"]["blockers"]
        .as_array()
        .expect("blockers")
        .iter()
        .map(|blocker| blocker["code"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test]
async fn only_a_human_may_configure_retention_and_a_version_is_registered_once() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = register_rule(
        &app,
        AGENT_TOKEN,
        rule_body("INCOMING_INSPECTION", "S3-50-51", 1, Some(6)),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_G3_REJECTED");
    assert_error_shape(&body);

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=200").token(&qa)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(
        audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["action"] == "SECURITY_AGENT_G3_REJECTED"),
        "an agent trying to configure retention must be security audited: {audit}"
    );

    let (status, created) = register_rule(
        &app,
        &qa,
        rule_body("INCOMING_INSPECTION", "S3-50-51", 1, Some(6)),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{created}");
    assert_eq!(created["record_category"], "INCOMING_INSPECTION");
    assert_eq!(created["version"], 1);
    assert_eq!(created["months_after_shelf_life"], 6);

    let (status, duplicate) = register_rule(
        &app,
        &qa,
        rule_body("INCOMING_INSPECTION", "S3-50-51", 1, Some(12)),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{duplicate}");
    assert_eq!(error_code(&duplicate), "RETENTION_RULE_VERSION_EXISTS");

    let (status, invalid) = register_rule(
        &app,
        &qa,
        json!({
            "record_category": "INCOMING_INSPECTION",
            "regulation_ref": "S3-50-51",
            "version": 2,
            "dry_run": false
        }),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{invalid}"
    );
    assert_eq!(error_code(&invalid), "RETENTION_RULE_INVALID");

    app.cleanup().await;
}

#[tokio::test]
async fn disposal_is_blocked_while_retention_has_not_elapsed() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let record_id = create_product(&app, &qa, "2099-01-01T00:00:00Z").await;
    let (status, _) = register_rule(
        &app,
        &qa,
        rule_body("INCOMING_INSPECTION", "S3-50-51", 1, Some(6)),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED);

    let (status, evaluation) = evaluate(&app, &qa, "OBJECT_RECORD", &record_id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{evaluation}");
    assert_eq!(evaluation["decision"]["disposable"], false);
    assert_eq!(blocker_codes(&evaluation), vec!["RETENTION_NOT_ELAPSED"]);
    assert_eq!(
        evaluation["decision"]["retain_until"],
        "2099-07-01T00:00:00Z"
    );

    let (status, blocked) = send(
        &app,
        Req::post("/api/v1/retention/disposals")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "object_type": "OBJECT_RECORD",
                "object_id": record_id,
                "reason": "尝试提前处置",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{blocked}");
    assert_eq!(error_code(&blocked), "RETENTION_DISPOSAL_BLOCKED");
    let codes = blocked["details"]["blockers"]
        .as_array()
        .expect("blocker details")
        .iter()
        .map(|blocker| blocker["code"].as_str().unwrap_or_default().to_string())
        .collect::<Vec<_>>();
    assert_eq!(codes, vec!["RETENTION_NOT_ELAPSED"]);

    app.cleanup().await;
}

#[tokio::test]
async fn a_legal_hold_blocks_disposal_and_release_allows_an_approved_disposal() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let record_id = create_product(&app, &qa, "2020-01-01T00:00:00Z").await;
    let (status, _) = register_rule(
        &app,
        &qa,
        rule_body("INCOMING_INSPECTION", "S3-50-51", 1, Some(6)),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED);

    let (status, evaluation) = evaluate(&app, &qa, "OBJECT_RECORD", &record_id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{evaluation}");
    assert_eq!(evaluation["decision"]["disposable"], true);

    let (status, hold) = send(
        &app,
        Req::post("/api/v1/retention/holds")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "object_type": "OBJECT_RECORD",
                "object_id": record_id,
                "hold_kind": "LEGAL_HOLD",
                "reason": "监管调查未结",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{hold}");
    let hold_id = hold["id"].as_str().expect("hold id").to_string();

    let (status, evaluation) = evaluate(&app, &qa, "OBJECT_RECORD", &record_id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{evaluation}");
    assert_eq!(evaluation["decision"]["disposable"], false);
    assert_eq!(blocker_codes(&evaluation), vec!["RETENTION_LEGAL_HOLD"]);
    assert_eq!(evaluation["holds"].as_array().expect("holds").len(), 1);

    let (status, blocked) = send(
        &app,
        Req::post("/api/v1/retention/disposals")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "object_type": "OBJECT_RECORD",
                "object_id": record_id,
                "reason": "尝试处置",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{blocked}");
    assert_eq!(error_code(&blocked), "RETENTION_DISPOSAL_BLOCKED");

    let (status, released) = send(
        &app,
        Req::post(&format!("/api/v1/retention/holds/{hold_id}/release"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({"reason": "调查结案", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{released}");
    assert!(released["released_at"].is_string());

    let (status, approved) = send(
        &app,
        Req::post("/api/v1/retention/disposals")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "object_type": "OBJECT_RECORD",
                "object_id": record_id,
                "reason": "保存期届满，批准处置",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{approved}");
    assert_eq!(approved["retain_until"], "2020-07-01T00:00:00Z");
    assert_eq!(approved["applied_rules"][0]["regulation_ref"], "S3-50-51");

    // Approving a disposal never deletes evidence.
    let (status, record) = send(
        &app,
        Req::get(&format!("/api/v1/objects/RiskItem/records/{record_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{record}");

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=200").token(&qa)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let entry = audit["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| {
            item["action"] == "RETENTION_DISPOSAL_APPROVED"
                && item["payload"]["object_id"] == record_id.as_str()
        })
        .expect("the disposal approval must be audited");
    assert_eq!(entry["actor_kind"], "HUMAN");

    app.cleanup().await;
}

#[tokio::test]
async fn retention_facts_come_from_the_record_and_never_from_the_request() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let record_id = create_product(&app, &qa, "2099-01-01T00:00:00Z").await;
    let (status, _) = register_rule(
        &app,
        &qa,
        rule_body("INCOMING_INSPECTION", "S3-50-51", 1, Some(6)),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED);

    // The caller claims a shorter shelf life and another category; the stored
    // record decides.
    let (status, blocked) = send(
        &app,
        Req::post("/api/v1/retention/disposals")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "object_type": "OBJECT_RECORD",
                "object_id": record_id,
                "reason": "试图缩短保存期",
                "record_category": "NO_RULE_CATEGORY",
                "shelf_life_end": "2020-01-01T00:00:00Z",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{blocked}");
    assert_eq!(error_code(&blocked), "RETENTION_DISPOSAL_BLOCKED");

    let (status, evaluation) = evaluate(&app, &qa, "OBJECT_RECORD", &record_id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{evaluation}");
    assert_eq!(
        evaluation["facts"]["record_category"],
        "INCOMING_INSPECTION"
    );
    assert_eq!(
        evaluation["facts"]["shelf_life_end"],
        "2099-01-01T00:00:00Z"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn an_agent_and_a_source_system_may_never_approve_a_disposal() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let record_id = create_product(&app, &qa, "2020-01-01T00:00:00Z").await;
    let (status, _) = register_rule(
        &app,
        &qa,
        rule_body("INCOMING_INSPECTION", "S3-50-51", 1, Some(6)),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED);

    for (token, code) in [
        (AGENT_TOKEN, "AGENT_G3_REJECTED"),
        (SOURCE_TOKEN, "SYSTEM_NOT_PERMITTED"),
    ] {
        let (status, body) = send(
            &app,
            Req::post("/api/v1/retention/disposals")
                .token(token)
                .idem(&idem_key())
                .body(json!({
                    "object_type": "OBJECT_RECORD",
                    "object_id": record_id,
                    "reason": "非人工审批",
                    "dry_run": false
                })),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
        assert_eq!(error_code(&body), code);
        assert_error_shape(&body);
    }

    app.cleanup().await;
}

#[tokio::test]
async fn a_source_record_is_evaluated_from_its_stored_versions() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let created = create_source_record(
        &app,
        "SRC-RET-1",
        json!({
            "record_category": "LIMS_RESULT",
            "product_ref": "PROD-RET-1",
            "shelf_life_end": "2020-01-01T00:00:00Z"
        }),
    )
    .await;
    let record_id = created["id"]
        .as_str()
        .expect("source record id")
        .to_string();

    let (status, _) =
        register_rule(&app, &qa, rule_body("LIMS_RESULT", "S3-50-51", 1, Some(6))).await;
    assert_eq!(status, axum::http::StatusCode::CREATED);

    let (status, evaluation) = evaluate(&app, &qa, "SOURCE_RECORD", &record_id).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{evaluation}");
    assert_eq!(evaluation["facts"]["record_category"], "LIMS_RESULT");
    assert_eq!(evaluation["facts"]["recorded_at"], "2026-12-01T08:00:00Z");
    assert_eq!(evaluation["decision"]["disposable"], true);
    assert_eq!(
        evaluation["decision"]["retain_until"],
        "2020-07-01T00:00:00Z"
    );

    let (status, unsupported) = evaluate(&app, &qa, "QUALITY_EVENT", &record_id).await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{unsupported}");
    assert_eq!(
        error_code(&unsupported),
        "RETENTION_OBJECT_TYPE_UNSUPPORTED"
    );

    app.cleanup().await;
}
