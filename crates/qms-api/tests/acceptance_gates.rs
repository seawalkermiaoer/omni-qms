//! Final plan section 9 against real PostgreSQL: the five real-data acceptance
//! gates.
//!
//! A gate records version, environment, sample, expected and actual result,
//! defects and the responsible owner. A failure is never silently marked green,
//! a gate only closes after a later verification round, a high-risk gap never
//! disappears through a commercial waiver, the go-live sign-off needs all seven
//! approvals that technical evidence can never substitute, and production
//! release stays refused until all five gates are closed.

mod common;

use common::*;
use serde_json::{json, Value};

fn clean_evidence() -> Value {
    json!([{ "item": "真实批次全链路", "expected": "100%", "actual": "100%" }])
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

async fn record_round(
    app: &TestApp,
    token: &str,
    gate: &str,
    round: i64,
    evidence: Value,
    defects: Value,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/acceptance/rounds")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "gate": gate,
                "round": round,
                "version": "1.0.0",
                "environment": "tenant-a pilot",
                "sample": "batch 2026-11-01",
                "owner": "fde-1",
                "evidence": evidence,
                "defects": defects,
                "dry_run": false
            })),
    )
    .await
}

async fn close_gate(app: &TestApp, token: &str, gate: &str) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!("/api/v1/acceptance/gates/{gate}/close"))
            .token(token)
            .idem(&idem_key())
            .body(json!({ "dry_run": false })),
    )
    .await
}

async fn sign_off(
    app: &TestApp,
    token: &str,
    gate: &str,
    item: &str,
    statement: &str,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!("/api/v1/acceptance/gates/{gate}/sign-off"))
            .token(token)
            .idem(&idem_key())
            .body(json!({ "item": item, "statement": statement, "dry_run": false })),
    )
    .await
}

async fn resolve_defect(
    app: &TestApp,
    token: &str,
    gate: &str,
    defect_ref: &str,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!(
            "/api/v1/acceptance/gates/{gate}/defects/{defect_ref}/resolve"
        ))
        .token(token)
        .idem(&idem_key())
        .body(json!({ "dry_run": false })),
    )
    .await
}

async fn waive_defect(
    app: &TestApp,
    token: &str,
    gate: &str,
    defect_ref: &str,
    reason: &str,
    approver: &str,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!(
            "/api/v1/acceptance/gates/{gate}/defects/{defect_ref}/waive"
        ))
        .token(token)
        .idem(&idem_key())
        .body(json!({ "reason": reason, "approver": approver, "dry_run": false })),
    )
    .await
}

async fn gate_detail(app: &TestApp, token: &str, gate: &str) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::get(&format!("/api/v1/acceptance/gates/{gate}")).token(token),
    )
    .await
}

async fn list_gates(app: &TestApp, token: &str) -> (axum::http::StatusCode, Value) {
    send(app, Req::get("/api/v1/acceptance/gates").token(token)).await
}

const SIGN_OFF_ITEMS: [&str; 7] = [
    "INTENDED_USE",
    "APPLICABLE_REGULATIONS",
    "VALIDATION_SCOPE",
    "OPERATING_SOP",
    "FAILURE_ESCALATION",
    "RETENTION_POLICY",
    "ACCEPTANCE_REPORT",
];

#[tokio::test]
async fn a_gate_with_an_open_defect_may_not_close_and_only_a_later_round_may_close_it() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, round) = record_round(
        &app,
        &qa,
        "DATA_INGESTION",
        1,
        clean_evidence(),
        json!([{
            "id": "D-1",
            "severity": "MEDIUM",
            "description": "二号仓同步延迟",
            "owner": "source-owner-1"
        }]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{round}");
    assert_eq!(round["passed"], json!(false), "{round}");
    assert_eq!(blocker_codes(&round), vec!["ACCEPTANCE_DEFECT_OPEN"]);

    let (status, refused) = close_gate(&app, &qa, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{refused}");
    assert_eq!(error_code(&refused), "ACCEPTANCE_GATE_NOT_PASSED");
    assert_error_shape(&refused);
    assert!(
        refused["details"]["blockers"]
            .as_array()
            .expect("blockers")
            .iter()
            .any(|blocker| blocker["code"] == "ACCEPTANCE_DEFECT_OPEN"),
        "{refused}"
    );

    // Resolving a gap is not a re-verification.
    let (status, resolved) = resolve_defect(&app, &qa, "DATA_INGESTION", "D-1").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{resolved}");

    let (status, detail) = gate_detail(&app, &qa, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert_eq!(detail["latest_round"]["round"], json!(1), "{detail}");
    assert_eq!(
        detail["verdict"]["passed"],
        json!(false),
        "a failed round may never be silently marked green: {detail}"
    );
    assert_eq!(
        blocker_codes(&detail["verdict"]),
        vec!["ACCEPTANCE_REVERIFICATION_REQUIRED"]
    );

    let (status, still_refused) = close_gate(&app, &qa, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{still_refused}");

    let (status, second) =
        record_round(&app, &qa, "DATA_INGESTION", 2, clean_evidence(), json!([])).await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{second}");
    assert_eq!(second["passed"], json!(true), "{second}");

    let (status, closed) = close_gate(&app, &qa, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{closed}");
    assert_eq!(closed["closed"], json!(true), "{closed}");
    assert_eq!(closed["closed_round"], json!(2), "{closed}");

    let (status, detail) = gate_detail(&app, &qa, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert_eq!(detail["closed"], json!(true), "{detail}");
    assert_eq!(detail["closed_round"], json!(2), "{detail}");

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&qa)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{audit}");
    let actions: Vec<&str> = audit["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|item| item["action"].as_str())
        .collect();
    for action in [
        "ACCEPTANCE_ROUND_RECORDED",
        "ACCEPTANCE_DEFECT_RESOLVED",
        "ACCEPTANCE_GATE_CLOSED",
    ] {
        assert!(
            actions.contains(&action),
            "{action} must be audited: {audit}"
        );
    }

    app.cleanup().await;
}

#[tokio::test]
async fn a_difference_between_expected_and_actual_must_be_explained_with_an_owner() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, round) = record_round(
        &app,
        &qa,
        "DATA_INGESTION",
        1,
        json!([{ "item": "记录数与业务数量", "expected": "1200", "actual": "1187" }]),
        json!([]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{round}");
    assert_eq!(round["passed"], json!(false), "{round}");
    assert_eq!(
        blocker_codes(&round),
        vec!["ACCEPTANCE_DIFFERENCE_UNEXPLAINED"]
    );

    let (status, explained) = record_round(
        &app,
        &qa,
        "DATA_INGESTION",
        2,
        json!([{
            "item": "记录数与业务数量",
            "expected": "1200",
            "actual": "1187",
            "explanation": "13 条来自尚未同步的二号仓",
            "owner": "source-owner-1"
        }]),
        json!([]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{explained}");
    assert_eq!(explained["passed"], json!(true), "{explained}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_high_risk_gap_may_never_disappear_through_a_commercial_waiver() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let director = director_token(&app).await;

    let (status, round) = record_round(
        &app,
        &qa,
        "SECURITY_CONTINUITY",
        1,
        clean_evidence(),
        json!([
            { "id": "D-HIGH", "severity": "HIGH", "description": "跨租户导出未隔离", "owner": "platform-1" },
            { "id": "D-LOW", "severity": "LOW", "description": "报表缺页脚", "owner": "platform-2" },
            { "id": "D-LOW2", "severity": "LOW", "description": "导出列顺序不一致", "owner": "platform-3" }
        ]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{round}");
    assert_eq!(round["passed"], json!(false), "{round}");

    let (status, refused) = waive_defect(
        &app,
        &director,
        "SECURITY_CONTINUITY",
        "D-HIGH",
        "客户接受",
        "commercial-1",
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{refused}"
    );
    assert_eq!(error_code(&refused), "ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE");
    assert_error_shape(&refused);

    let (status, waived) = waive_defect(
        &app,
        &director,
        "SECURITY_CONTINUITY",
        "D-LOW",
        "客户接受",
        "commercial-1",
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{waived}");
    assert_eq!(waived["waived"], json!(true), "{waived}");

    // A waiver needs a reason and an approver.
    let (status, no_reason) = waive_defect(
        &app,
        &director,
        "SECURITY_CONTINUITY",
        "D-LOW2",
        "  ",
        "commercial-1",
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{no_reason}"
    );
    assert_eq!(error_code(&no_reason), "ACCEPTANCE_WAIVER_REASON_REQUIRED");

    let (status, no_approver) = waive_defect(
        &app,
        &director,
        "SECURITY_CONTINUITY",
        "D-LOW2",
        "客户接受",
        "",
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{no_approver}"
    );
    assert_eq!(
        error_code(&no_approver),
        "ACCEPTANCE_WAIVER_APPROVER_REQUIRED"
    );

    // The high risk gap is still open, so even a later round may not close the gate.
    let (status, second) = record_round(
        &app,
        &qa,
        "SECURITY_CONTINUITY",
        2,
        clean_evidence(),
        json!([]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{second}");
    assert_eq!(second["passed"], json!(false), "{second}");
    let codes = blocker_codes(&second);
    assert!(
        codes.contains(&"ACCEPTANCE_HIGH_RISK_DEFECT_OPEN".to_string()),
        "{second}"
    );
    assert!(
        codes.contains(&"ACCEPTANCE_DEFECT_OPEN".to_string()),
        "{second}"
    );

    let (status, refused_close) = close_gate(&app, &director, "SECURITY_CONTINUITY").await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{refused_close}");
    assert_eq!(error_code(&refused_close), "ACCEPTANCE_GATE_NOT_PASSED");

    // Only a human at G3 may waive anything at all.
    let (status, agent) = waive_defect(
        &app,
        AGENT_TOKEN,
        "SECURITY_CONTINUITY",
        "D-LOW2",
        "客户接受",
        "commercial-1",
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{agent}");
    assert_eq!(error_code(&agent), "AGENT_G3_REJECTED");

    app.cleanup().await;
}

#[tokio::test]
async fn the_go_live_sign_off_needs_all_seven_approvals_and_technical_evidence_never_substitutes() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let director = director_token(&app).await;

    let technical = json!([
        { "item": "A 数据接入", "expected": "通过", "actual": "通过" },
        { "item": "B 质量执行", "expected": "通过", "actual": "通过" },
        { "item": "C 业务闭环", "expected": "通过", "actual": "通过" },
        { "item": "D 安全连续性", "expected": "通过", "actual": "通过" }
    ]);

    let (status, round) = record_round(
        &app,
        &qa,
        "GO_LIVE_SIGNOFF",
        1,
        technical.clone(),
        json!([]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{round}");
    assert_eq!(round["passed"], json!(false), "{round}");
    let codes = blocker_codes(&round);
    assert_eq!(codes.len(), 7, "{round}");
    assert!(
        codes
            .iter()
            .all(|code| code == "ACCEPTANCE_SIGNOFF_MISSING"),
        "{round}"
    );

    let (status, refused) = close_gate(&app, &director, "GO_LIVE_SIGNOFF").await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{refused}");

    // A sign-off belongs to the go-live gate only.
    let (status, not_applicable) =
        sign_off(&app, &director, "DATA_INGESTION", "INTENDED_USE", "批准").await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{not_applicable}"
    );
    assert_eq!(
        error_code(&not_applicable),
        "ACCEPTANCE_SIGNOFF_NOT_APPLICABLE"
    );

    let (status, unknown) =
        sign_off(&app, &director, "GO_LIVE_SIGNOFF", "NOT_AN_ITEM", "批准").await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{unknown}"
    );
    assert_eq!(error_code(&unknown), "ACCEPTANCE_SIGNOFF_ITEM_UNKNOWN");

    for item in SIGN_OFF_ITEMS {
        let (status, body) = sign_off(
            &app,
            &director,
            "GO_LIVE_SIGNOFF",
            item,
            "客户授权负责人批准",
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    }

    // Approvals alone never turn a failed round green.
    let (status, detail) = gate_detail(&app, &qa, "GO_LIVE_SIGNOFF").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert_eq!(detail["verdict"]["passed"], json!(false), "{detail}");
    assert_eq!(
        blocker_codes(&detail["verdict"]),
        vec!["ACCEPTANCE_REVERIFICATION_REQUIRED"]
    );

    let (status, second) =
        record_round(&app, &qa, "GO_LIVE_SIGNOFF", 2, technical, json!([])).await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{second}");
    assert_eq!(second["passed"], json!(true), "{second}");

    let (status, closed) = close_gate(&app, &director, "GO_LIVE_SIGNOFF").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{closed}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_agent_or_a_source_system_may_never_sign_off_or_close_an_acceptance_gate() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = record_round(
        &app,
        AGENT_TOKEN,
        "DATA_INGESTION",
        1,
        clean_evidence(),
        json!([]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_NOT_PERMITTED");
    assert_error_shape(&body);

    let (status, body) =
        sign_off(&app, AGENT_TOKEN, "GO_LIVE_SIGNOFF", "INTENDED_USE", "批准").await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_G3_REJECTED");

    let (status, body) = close_gate(&app, AGENT_TOKEN, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_G3_REJECTED");

    let (status, body) = close_gate(&app, SOURCE_TOKEN, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "SYSTEM_NOT_PERMITTED");

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&qa)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{audit}");
    assert!(
        audit["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|item| item["action"] == "SECURITY_AGENT_G3_REJECTED"),
        "an agent trying to sign off must be security audited: {audit}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn acceptance_gates_are_isolated_between_tenants() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let other = tenant_b_token(&app).await;

    let (status, round) = record_round(
        &app,
        &qa,
        "DATA_INGESTION",
        1,
        clean_evidence(),
        json!([{ "id": "D-1", "severity": "MEDIUM", "description": "x", "owner": "o" }]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{round}");

    let (status, theirs) = gate_detail(&app, &other, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{theirs}");
    assert_eq!(theirs["latest_round"], json!(null), "{theirs}");
    assert_eq!(theirs["defects"].as_array().expect("defects").len(), 0);
    assert_eq!(theirs["verdict"]["passed"], json!(false), "{theirs}");
    assert!(
        blocker_codes(&theirs["verdict"]).contains(&"ACCEPTANCE_NO_EVIDENCE".to_string()),
        "a gate that recorded nothing may never look green: {theirs}"
    );

    let (status, refused) = resolve_defect(&app, &other, "DATA_INGESTION", "D-1").await;
    assert_eq!(status, axum::http::StatusCode::NOT_FOUND, "{refused}");
    assert_eq!(error_code(&refused), "ACCEPTANCE_DEFECT_NOT_FOUND");
    assert_error_shape(&refused);

    // The other tenant may record its own round for the same gate.
    let (status, their_round) = record_round(
        &app,
        &other,
        "DATA_INGESTION",
        1,
        clean_evidence(),
        json!([]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{their_round}");
    assert_eq!(their_round["passed"], json!(true), "{their_round}");

    let (status, mine) = gate_detail(&app, &qa, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{mine}");
    assert_eq!(mine["verdict"]["passed"], json!(false), "{mine}");
    assert_eq!(mine["defects"].as_array().expect("defects").len(), 1);

    app.cleanup().await;
}

#[tokio::test]
async fn a_dry_run_round_records_nothing_and_an_unknown_gate_is_refused() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = send(
        &app,
        Req::post("/api/v1/acceptance/rounds")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "gate": "DATA_INGESTION",
                "round": 1,
                "version": "1.0.0",
                "environment": "tenant-a pilot",
                "sample": "batch 2026-11-01",
                "owner": "fde-1",
                "evidence": clean_evidence(),
                "defects": [],
                "dry_run": true
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["dry_run"], json!(true), "{body}");

    let (status, detail) = gate_detail(&app, &qa, "DATA_INGESTION").await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert_eq!(detail["latest_round"], json!(null), "{detail}");

    let (status, unknown) =
        record_round(&app, &qa, "NOT_A_GATE", 1, clean_evidence(), json!([])).await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{unknown}"
    );
    assert_eq!(error_code(&unknown), "ACCEPTANCE_GATE_UNKNOWN");
    assert_error_shape(&unknown);

    // A round number is registered once per gate.
    let (status, first) =
        record_round(&app, &qa, "DATA_INGESTION", 1, clean_evidence(), json!([])).await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{first}");
    let (status, duplicate) =
        record_round(&app, &qa, "DATA_INGESTION", 1, clean_evidence(), json!([])).await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{duplicate}");
    assert_eq!(error_code(&duplicate), "ACCEPTANCE_ROUND_EXISTS");

    app.cleanup().await;
}

#[tokio::test]
async fn an_improvement_ratio_is_never_claimed_without_a_denominator_and_an_observation_period() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = send(
        &app,
        Req::post("/api/v1/acceptance/baselines")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "metric_name": "来源完整率",
                "numerator": 950,
                "denominator": null,
                "observation_days": null,
                "baseline_rate": null,
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    assert_eq!(body["improvement_claim_permitted"], json!(false), "{body}");
    assert_eq!(body["claim_blocker"], "DENOMINATOR_MISSING", "{body}");

    let (status, measured) = send(
        &app,
        Req::post("/api/v1/acceptance/baselines")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "metric_name": "来源完整率",
                "numerator": 950,
                "denominator": 1000,
                "observation_days": 30,
                "baseline_rate": 0.9,
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{measured}");
    assert_eq!(
        measured["improvement_claim_permitted"],
        json!(true),
        "{measured}"
    );
    assert_eq!(measured["claim_blocker"], json!(null), "{measured}");
    let delta = measured["claim"]["delta"].as_f64().expect("delta");
    assert!((delta - 0.05).abs() < 1e-9, "{measured}");

    let (status, listed) = send(&app, Req::get("/api/v1/acceptance/baselines").token(&qa)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{listed}");
    assert_eq!(listed["items"].as_array().expect("items").len(), 1);

    app.cleanup().await;
}

#[tokio::test]
async fn production_release_is_not_permitted_until_all_five_gates_are_closed() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let director = director_token(&app).await;

    let (status, gates) = list_gates(&app, &qa).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{gates}");
    assert_eq!(gates["items"].as_array().expect("items").len(), 5);
    assert_eq!(
        gates["production_release_permitted"],
        json!(false),
        "{gates}"
    );

    for gate in [
        "DATA_INGESTION",
        "QUALITY_EXECUTION",
        "BUSINESS_CLOSURE",
        "SECURITY_CONTINUITY",
        "GO_LIVE_SIGNOFF",
    ] {
        let (status, round) = record_round(&app, &qa, gate, 1, clean_evidence(), json!([])).await;
        assert_eq!(status, axum::http::StatusCode::CREATED, "{round}");
        if gate == "GO_LIVE_SIGNOFF" {
            for item in SIGN_OFF_ITEMS {
                let (status, body) =
                    sign_off(&app, &director, gate, item, "客户授权负责人批准").await;
                assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
            }
            // An approval is not a re-verification: the round that lacked the
            // sign-off failed, so the gate is verified again before it closes.
            let (status, second) =
                record_round(&app, &qa, gate, 2, clean_evidence(), json!([])).await;
            assert_eq!(status, axum::http::StatusCode::CREATED, "{second}");
            assert_eq!(second["passed"], json!(true), "{second}");
        }
        let (status, closed) = close_gate(&app, &director, gate).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{closed}");

        let (status, gates) = list_gates(&app, &qa).await;
        assert_eq!(status, axum::http::StatusCode::OK, "{gates}");
        assert_eq!(
            gates["production_release_permitted"],
            json!(gate == "GO_LIVE_SIGNOFF"),
            "{gates}"
        );
    }

    app.cleanup().await;
}
