//! Real PostgreSQL tests: the technical golden closed loop A—F.
//!
//! Final plan section 5: "技术黄金闭环A—F验证引用拒收、幂等、G3拒绝、人签事务、
//! 篡改检出及自动测试报告；均待实现，不能替代客户真实数据验收。"
//!
//! The Auto-OQ evidence pack must therefore report all six steps, each with a
//! deterministic self test and live measurements from the acting tenant, and
//! must state that it does not substitute for the five real-data acceptance
//! gates of plan section 9.

mod common;

use common::*;
use serde_json::{json, Value};

fn draft_body(citations: Value) -> Value {
    json!({
        "title": "Golden loop draft",
        "description": "Agent drafted event for human review",
        "severity": "MAJOR",
        "site_id": "SITE-A",
        "trait_ref": "food.temperature_excursion",
        "trait_payload": {
            "product_ref": "PROD-001",
            "lot_ref": "LOT-2026-0001",
            "measured_value": 92,
            "limit_min": 80,
            "limit_max": 90,
            "unit": "celsius",
            "duration_seconds": 180,
            "instrument_ref": "TEMP-01"
        },
        "citations": citations,
        "source_refs": [],
        "ai_generation": {
            "model": "qms-drafter-2026-11",
            "prompt_version": "draft-v3",
            "input": "冷链温度曲线 2026-11-01 至 2026-11-03",
            "rag_slices": [{
                "source": "controlled_document:dddd0000-0000-0000-0000-000000000001@1.0",
                "text": "clause 4.2 cold chain limit"
            }]
        },
        "dry_run": false
    })
}

fn source_body(record_id: &str) -> Value {
    json!({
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
        "sync_run_id": "SYNC-GOLDEN-001",
        "object_type": "QUALITY_EVENT",
        "dry_run": false
    })
}

fn golden_step<'a>(report: &'a Value, step: &str) -> &'a Value {
    report["golden_loop"]
        .as_array()
        .expect("golden_loop array")
        .iter()
        .find(|entry| entry["step"] == json!(step))
        .unwrap_or_else(|| panic!("golden loop step {step} is missing: {report}"))
}

fn measurement(step: &Value, name: &str) -> i64 {
    step["measurements"][name]
        .as_i64()
        .unwrap_or_else(|| panic!("measurement {name} is missing in {step}"))
}

#[tokio::test]
async fn the_auto_oq_report_covers_the_whole_golden_loop_a_to_f() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, report) = send(&app, Req::get("/api/v1/auto-oq/run").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{report}");

    let steps: Vec<String> = report["golden_loop"]
        .as_array()
        .expect("golden_loop array")
        .iter()
        .map(|entry| entry["step"].as_str().expect("step").to_string())
        .collect();
    assert_eq!(steps, vec!["A", "B", "C", "D", "E", "F"], "{report}");

    for step in ["A", "B", "C", "D", "E", "F"] {
        let entry = golden_step(&report, step);
        assert!(
            entry["name"].as_str().is_some_and(|name| !name.is_empty()),
            "step {step} needs a name: {entry}"
        );
        assert!(
            entry["self_test"]
                .as_str()
                .is_some_and(|text| !text.is_empty()),
            "step {step} needs a deterministic self test: {entry}"
        );
        assert!(
            entry["measurements"].is_object(),
            "step {step} needs live measurements: {entry}"
        );
        assert_eq!(
            entry["result"],
            json!("PASS"),
            "step {step} must pass: {entry}"
        );
    }

    assert_eq!(report["golden_loop_total"], json!(6), "{report}");
    assert_eq!(report["golden_loop_passed"], json!(6), "{report}");

    // Technical evidence never substitutes for the customer's real-data gates.
    assert_eq!(
        report["substitutes_for_customer_acceptance"],
        json!(false),
        "{report}"
    );
    let note = report["golden_loop_note"]
        .as_str()
        .expect("golden_loop_note")
        .to_lowercase();
    assert!(note.contains("does not substitute"), "{note}");
    assert!(note.contains("section 9"), "{note}");

    app.cleanup().await;
}

#[tokio::test]
async fn the_golden_loop_measures_live_evidence_from_the_acting_tenant() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    // A. An agent draft that cites an effective document version.
    let (status, draft) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(json!([{
                "ref_type": "CONTROLLED_DOCUMENT",
                "ref_id": DOC_EFFECTIVE_ID.to_string(),
                "version": "1.0",
                "quote": "clause 4.2 cold chain limit"
            }]))),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{draft}");
    let draft_id = draft["id"].as_str().expect("draft id").to_string();

    // A. A draft without citations is refused.
    let (status, refused) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(json!([]))),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{refused}"
    );
    assert_eq!(error_code(&refused), "CITATION_REQUIRED");

    // B. The same key with the same payload replays without a second write.
    let key = idem_key();
    let body = source_body("LIMS-GOLDEN-0001");
    let (status, first) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(body.clone()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{first}");
    let (status, replay) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(body.clone()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{replay}");
    assert_eq!(first["id"], replay["id"], "replay must not create a row");

    // B. The same key with a different payload is refused.
    let mut conflicting = body.clone();
    conflicting["source_record_id"] = json!("LIMS-GOLDEN-0002");
    let (status, conflict) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&key)
            .body(conflicting),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{conflict}");
    assert_eq!(error_code(&conflict), "IDEMPOTENCY_KEY_CONFLICT");

    // C. An agent may never sign, and the refusal is audited.
    let (status, agent_sign) = send(
        &app,
        Req::post(&format!("/api/v1/events/{draft_id}/esign"))
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(json!({"password": "irrelevant", "signing_meaning": "REVIEW", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{agent_sign}");
    assert_eq!(error_code(&agent_sign), "AGENT_G3_REJECTED");

    // D. A human signs, which writes the signature and its audit record in one
    // transaction.
    let (status, signed) = send(
        &app,
        Req::post(&format!("/api/v1/events/{draft_id}/esign"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"password": QA_PASSWORD, "signing_meaning": "REVIEW", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{signed}");

    let (status, report) = send(&app, Req::get("/api/v1/auto-oq/run").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{report}");

    let step_a = golden_step(&report, "A");
    assert!(measurement(step_a, "ai_drafted_events") >= 1, "{step_a}");
    assert_eq!(measurement(step_a, "uncited_ai_drafts"), 0, "{step_a}");

    let step_b = golden_step(&report, "B");
    assert!(measurement(step_b, "idempotency_keys") >= 1, "{step_b}");
    assert_eq!(measurement(step_b, "unsettled_keys"), 0, "{step_b}");
    assert_eq!(measurement(step_b, "malformed_fingerprints"), 0, "{step_b}");

    let step_c = golden_step(&report, "C");
    assert!(measurement(step_c, "agent_g3_rejections") >= 1, "{step_c}");

    let step_d = golden_step(&report, "D");
    assert!(measurement(step_d, "signatures") >= 1, "{step_d}");
    assert_eq!(measurement(step_d, "non_human_signatures"), 0, "{step_d}");
    assert_eq!(measurement(step_d, "unbound_signatures"), 0, "{step_d}");
    assert_eq!(measurement(step_d, "orphan_signatures"), 0, "{step_d}");

    let step_e = golden_step(&report, "E");
    assert_eq!(
        step_e["measurements"]["tampered_probe_detected"],
        json!(true),
        "{step_e}"
    );

    let step_f = golden_step(&report, "F");
    assert!(measurement(step_f, "checks_total") >= 5, "{step_f}");
    assert_eq!(
        measurement(step_f, "checks_passed"),
        measurement(step_f, "checks_total"),
        "{step_f}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_golden_loop_step_fails_when_the_tenant_data_violates_the_invariant() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    // A privileged write forges a non-human signature. The golden loop must
    // report the violation instead of claiming the loop is closed.
    let event_id: uuid::Uuid = sqlx::query_scalar(
        "INSERT INTO quality_events
            (id, tenant_id, event_no, title, severity, status, origin, site_id, created_by_actor_id, created_by_kind)
         VALUES (gen_random_uuid(), $1, 'GOLDEN-FORGED-1', 'forged', 'MAJOR', 'OPEN', 'HUMAN', 'SITE-A', $2, 'HUMAN')
         RETURNING id",
    )
    .bind(TENANT_A)
    .bind(uuid::Uuid::nil())
    .fetch_one(&app.admin_pool)
    .await
    .expect("insert event");

    let audit_id: uuid::Uuid = sqlx::query_scalar(
        "SELECT id FROM audit_records WHERE tenant_id = $1 ORDER BY seq LIMIT 1",
    )
    .bind(TENANT_A)
    .fetch_one(&app.admin_pool)
    .await
    .expect("audit record");

    sqlx::query(
        "INSERT INTO signatures
            (id, tenant_id, object_type, object_id, object_version, signer_actor_id, signer_kind,
             signing_meaning, record_digest, audit_record_id)
         VALUES (gen_random_uuid(), $1, 'QUALITY_EVENT', $2, 1, $3, 'AGENT', 'REVIEW', '', $4)",
    )
    .bind(TENANT_A)
    .bind(event_id)
    .bind(uuid::Uuid::nil())
    .bind(audit_id)
    .execute(&app.admin_pool)
    .await
    .expect("insert forged signature");

    let (status, report) = send(&app, Req::get("/api/v1/auto-oq/run").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{report}");

    let step_d = golden_step(&report, "D");
    assert_eq!(step_d["result"], json!("FAIL"), "{step_d}");
    assert_eq!(measurement(step_d, "non_human_signatures"), 1, "{step_d}");
    assert_eq!(measurement(step_d, "unbound_signatures"), 1, "{step_d}");
    assert!(
        report["golden_loop_passed"].as_i64().unwrap() < 6,
        "{report}"
    );

    app.cleanup().await;
}
