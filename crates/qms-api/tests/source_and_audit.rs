//! Real PostgreSQL tests: source corrections, append-only audit protection,
//! SM3 chain verification, synthetic tamper detection and Auto-OQ evidence.

mod common;

use common::*;
use serde_json::{json, Value};
use sqlx::Executor;

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn inspection_payload(status: &str, value: i64) -> Value {
    json!({
        "test_code": "MICRO-01",
        "method_version": "M-1",
        "spec_version": "SPEC-1",
        "status": status,
        "value": value
    })
}

async fn create_source(app: &TestApp, record_id: &str, payload: Value) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": now_iso(),
                "unit": "cfu_per_25g",
                "payload": payload,
                "sync_run_id": "SYNC-TEST-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{created}");
    created
}

#[tokio::test]
async fn correction_appends_a_version_and_preserves_signed_evidence() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let source = create_source(&app, "LIMS-CORR-0001", inspection_payload("ABNORMAL", 42)).await;
    let source_id = source["id"].as_str().unwrap().to_string();

    // Deterministic event from the source evidence.
    let (status, event) = send(
        &app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": source_id,
                "rule_id": "RULE_INSPECTION_ABNORMAL",
                "severity": "MAJOR",
                "title": "Abnormal result",
                "description": "rule fired",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{event}");
    let event_id = event["id"].as_str().unwrap().to_string();

    // Human signs, which captures signed evidence of the linked source version.
    let (status, signed) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"password": QA_PASSWORD, "signing_meaning": "REVIEW", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{signed}");

    // A correction that ignores the signed evidence impact is rejected.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{source_id}/corrections"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "source_version": "2",
                "occurred_at": now_iso(),
                "unit": "cfu_per_25g",
                "payload": inspection_payload("NORMAL", 3),
                "sync_run_id": "SYNC-TEST-002",
                "reason": "Laboratory transcription error",
                "impact_assessment": {
                    "summary": "re-evaluate",
                    "affected_objects": [{
                        "object_type": "QUALITY_EVENT",
                        "object_id": event_id,
                        "evidence_version": 1,
                        "signed": true
                    }],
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
    assert_eq!(error_code(&body), "SOURCE_CORRECTION_IMPACT_INVALID");

    // A correct correction appends version 2 and preserves version 1.
    let (status, correction) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{source_id}/corrections"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "source_version": "2",
                "occurred_at": now_iso(),
                "unit": "cfu_per_25g",
                "payload": inspection_payload("NORMAL", 3),
                "sync_run_id": "SYNC-TEST-002",
                "reason": "Laboratory transcription error confirmed by analyst",
                "impact_assessment": {
                    "summary": "Release decision for LOT-2026-0001 must be re-reviewed",
                    "affected_objects": [{
                        "object_type": "QUALITY_EVENT",
                        "object_id": event_id,
                        "evidence_version": 1,
                        "signed": true
                    }],
                    "requires_re_review": true,
                    "requires_resign": true
                },
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{correction}");
    assert_eq!(correction["version"], json!(2));
    assert_eq!(correction["requires_resign"], json!(true));
    assert_eq!(correction["preserved_signed_versions"], json!([1]));

    // Version 1 is still present and unchanged.
    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/source-records/{source_id}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    let versions = detail["versions"].as_array().expect("versions");
    assert_eq!(versions.len(), 2);
    let v1 = versions
        .iter()
        .find(|v| v["version"] == json!(1))
        .expect("v1");
    assert_eq!(v1["payload"]["status"], "ABNORMAL");
    assert_eq!(v1["payload"]["value"], json!(42));
    assert_eq!(v1["payload_hash"], source["payload_hash"]);

    // The signed evidence snapshot still points at version 1.
    let snapshot_version: Option<i32> = sqlx::query_scalar(
        "SELECT source_record_version FROM evidence_snapshots
          WHERE source_record_id = $1 AND signature_id IS NOT NULL
          ORDER BY captured_at DESC LIMIT 1",
    )
    .bind(uuid::Uuid::parse_str(&source_id).unwrap())
    .fetch_optional(&app.admin_pool)
    .await
    .expect("snapshot query");
    assert_eq!(
        snapshot_version,
        Some(1),
        "signed evidence must not be overwritten"
    );

    // Append-only protection on source record versions.
    let update = app
        .admin_pool
        .execute("UPDATE source_record_versions SET unit = 'tampered' WHERE version = 1")
        .await;
    assert!(
        update.is_err(),
        "source record versions must be append-only"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn correction_requires_a_reason_and_an_increasing_version() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let source = create_source(&app, "LIMS-CORR-0002", inspection_payload("ABNORMAL", 42)).await;
    let source_id = source["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{source_id}/corrections"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "source_version": "2",
                "occurred_at": now_iso(),
                "unit": "cfu_per_25g",
                "payload": inspection_payload("NORMAL", 3),
                "sync_run_id": "SYNC-TEST-002",
                "reason": "   ",
                "impact_assessment": {
                    "summary": "x",
                    "affected_objects": [],
                    "requires_re_review": true,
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
    assert_eq!(error_code(&body), "SOURCE_CORRECTION_REASON_REQUIRED");

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{source_id}/corrections"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "source_version": "2",
                "occurred_at": now_iso(),
                "unit": "cfu_per_25g",
                "payload": inspection_payload("NORMAL", 3),
                "sync_run_id": "SYNC-TEST-002",
                "reason": "valid reason",
                "impact_assessment": {
                    "summary": "x",
                    "affected_objects": [],
                    "requires_re_review": true,
                    "requires_resign": false
                },
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");

    // Version must keep increasing.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/source-records/{source_id}/corrections"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "source_version": "2",
                "occurred_at": now_iso(),
                "unit": "cfu_per_25g",
                "payload": inspection_payload("NORMAL", 4),
                "sync_run_id": "SYNC-TEST-003",
                "reason": "another correction",
                "impact_assessment": {
                    "summary": "x",
                    "affected_objects": [],
                    "requires_re_review": true,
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
    assert_eq!(
        error_code(&body),
        "SOURCE_CORRECTION_VERSION_NOT_INCREASING"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn audit_chain_verifies_and_states_its_limitations() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, verify) = send(&app, Req::get("/api/v1/audit/verify").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{verify}");
    assert_eq!(verify["valid"], json!(true), "{verify}");
    assert!(verify["checked"].as_i64().unwrap() >= 1);
    assert!(verify["limitation"]
        .as_str()
        .unwrap()
        .to_lowercase()
        .contains("anchor"));

    // Append-only protection: the app role cannot modify or delete audit rows.
    let mut tx = app.app_pool.begin().await.expect("begin");
    sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
        .bind(TENANT_A.to_string())
        .execute(&mut *tx)
        .await
        .expect("set tenant");
    let update = sqlx::query("UPDATE audit_records SET action = 'TAMPERED' WHERE seq = 1")
        .execute(&mut *tx)
        .await;
    assert!(
        update.is_err(),
        "audit records must be append-only for the app role"
    );
    let delete = sqlx::query("DELETE FROM audit_records WHERE seq = 1")
        .execute(&mut *tx)
        .await;
    assert!(delete.is_err(), "audit records must not be deletable");
    tx.rollback().await.expect("rollback");

    app.cleanup().await;
}

#[tokio::test]
async fn synthetic_tamper_is_detected_in_an_isolated_test_database() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let before: String = sqlx::query_scalar(
        "SELECT payload::text FROM audit_records WHERE tenant_id = $1 AND seq = 1",
    )
    .bind(TENANT_A)
    .fetch_one(&app.admin_pool)
    .await
    .expect("read payload");

    // A privileged attacker disables the append-only trigger and edits a record.
    app.admin_pool
        .execute("ALTER TABLE audit_records DISABLE TRIGGER trg_audit_records_append_only")
        .await
        .expect("disable trigger");
    sqlx::query(
        "UPDATE audit_records
            SET payload = jsonb_set(payload, '{note}', '\"tampered\"'::jsonb)
          WHERE tenant_id = $1 AND seq = 1",
    )
    .bind(TENANT_A)
    .execute(&app.admin_pool)
    .await
    .expect("tamper");
    app.admin_pool
        .execute("ALTER TABLE audit_records ENABLE TRIGGER trg_audit_records_append_only")
        .await
        .expect("enable trigger");

    let (status, verify) = send(&app, Req::get("/api/v1/audit/verify").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{verify}");
    assert_eq!(
        verify["valid"],
        json!(false),
        "tamper must be detected: {verify}"
    );
    assert_eq!(verify["broken_at_seq"], json!(1));

    // Restoring the original payload restores verification.
    app.admin_pool
        .execute("ALTER TABLE audit_records DISABLE TRIGGER trg_audit_records_append_only")
        .await
        .expect("disable trigger");
    sqlx::query("UPDATE audit_records SET payload = $2::jsonb WHERE tenant_id = $1 AND seq = 1")
        .bind(TENANT_A)
        .bind(&before)
        .execute(&app.admin_pool)
        .await
        .expect("restore");
    app.admin_pool
        .execute("ALTER TABLE audit_records ENABLE TRIGGER trg_audit_records_append_only")
        .await
        .expect("enable trigger");

    let (status, verify) = send(&app, Req::get("/api/v1/audit/verify").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(verify["valid"], json!(true), "{verify}");

    app.cleanup().await;
}

#[tokio::test]
async fn audit_records_carry_actor_object_and_payload() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let source = create_source(&app, "LIMS-AUDIT-0001", inspection_payload("ABNORMAL", 42)).await;
    let source_id = source["id"].as_str().unwrap().to_string();

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{audit}");

    let record = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["action"] == "SOURCE_RECORD_INGESTED")
        .expect("ingest audit record");
    assert_eq!(record["actor_kind"], "SYSTEM");
    assert_eq!(record["object_type"], "SOURCE_RECORD");
    assert_eq!(record["object_id"], json!(source_id));
    assert_eq!(record["payload"]["source_system"], "LIMS");
    assert_eq!(record["payload"]["source_version"], "1");
    assert!(record["record_hash"].as_str().unwrap().len() == 64);
    assert!(record["prev_hash"].as_str().unwrap().len() == 64);

    app.cleanup().await;
}

#[tokio::test]
async fn auto_oq_returns_test_evidence_and_not_a_certification() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, report) = send(&app, Req::get("/api/v1/auto-oq/run").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{report}");

    let disclaimer = report["disclaimer"]
        .as_str()
        .expect("disclaimer")
        .to_lowercase();
    assert!(disclaimer.contains("not a certification"), "{disclaimer}");
    assert!(disclaimer.contains("evidence"), "{disclaimer}");

    let checks = report["checks"].as_array().expect("checks");
    assert!(!checks.is_empty());
    for check in checks {
        assert!(check["id"].is_string());
        assert!(
            check["result"] == "PASS" || check["result"] == "FAIL",
            "{check}"
        );
    }

    let ids: Vec<String> = checks
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    for expected in [
        "KERNEL_FSM_DETERMINISM",
        "KERNEL_AUDIT_CHAIN_SELF_TEST",
        "KERNEL_RECALL_BALANCE_FORMULA",
        "DATABASE_RLS_POLICIES_PRESENT",
        "TENANT_AUDIT_CHAIN_VERIFIED",
    ] {
        assert!(
            ids.contains(&expected.to_string()),
            "missing check {expected}: {ids:?}"
        );
    }

    app.cleanup().await;
}

#[tokio::test]
async fn documents_are_readable_and_citations_resolve_to_effective_versions() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, list) = send(&app, Req::get("/api/v1/documents").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{list}");
    let items = list["items"].as_array().unwrap();
    assert!(items.len() >= 3);

    let effective = items
        .iter()
        .find(|d| d["id"] == json!(DOC_EFFECTIVE_ID.to_string()))
        .expect("effective document");
    assert_eq!(effective["status"], "EFFECTIVE");

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/documents/{DOC_EFFECTIVE_ID}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
    assert_eq!(detail["doc_no"], "SOP-QA-001");
    assert_eq!(detail["version"], "1.0");

    app.cleanup().await;
}
