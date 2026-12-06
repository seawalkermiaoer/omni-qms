//! Real PostgreSQL tests: G1 citations, G3 human-only signing, revision audit,
//! signature transaction and Outbox.

mod common;

use common::*;
use serde_json::json;
use sqlx::Row;

fn draft_body(citations: serde_json::Value) -> serde_json::Value {
    json!({
        "title": "Synthetic temperature excursion draft",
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

fn valid_citation() -> serde_json::Value {
    json!([{
        "ref_type": "CONTROLLED_DOCUMENT",
        "ref_id": DOC_EFFECTIVE_ID.to_string(),
        "version": "1.0",
        "quote": "clause 4.2 cold chain limit"
    }])
}

#[tokio::test]
async fn agent_draft_without_citations_is_rejected() {
    let app = create_app().await;

    let (status, body) = send(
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
        "{body}"
    );
    assert_eq!(error_code(&body), "CITATION_REQUIRED");
    assert_error_shape(&body);

    app.cleanup().await;
}

#[tokio::test]
async fn agent_draft_with_unresolvable_citation_is_rejected() {
    let app = create_app().await;

    let (status, body) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(json!([{
                "ref_type": "CONTROLLED_DOCUMENT",
                "ref_id": uuid::Uuid::new_v4().to_string(),
                "version": "1.0"
            }]))),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "CITATION_NOT_FOUND");

    app.cleanup().await;
}

#[tokio::test]
async fn agent_draft_citing_a_non_applicable_version_is_rejected() {
    let app = create_app().await;

    let (status, body) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(json!([{
                "ref_type": "CONTROLLED_DOCUMENT",
                "ref_id": DOC_SUPERSEDED_ID.to_string(),
                "version": "0.9"
            }]))),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "CITATION_VERSION_NOT_APPLICABLE");

    app.cleanup().await;
}

#[tokio::test]
async fn agent_draft_citing_another_tenants_document_is_rejected() {
    let app = create_app().await;

    let (status, body) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(json!([{
                "ref_type": "CONTROLLED_DOCUMENT",
                "ref_id": DOC_TENANT_B_ID.to_string(),
                "version": "1.0"
            }]))),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "CITATION_NOT_FOUND");

    app.cleanup().await;
}

#[tokio::test]
async fn agent_draft_with_applicable_citations_creates_an_ai_drafted_record() {
    let app = create_app().await;

    let (status, body) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(valid_citation())),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{body}");
    assert_eq!(body["status"], "AI_DRAFTED");
    assert_eq!(body["origin"], "AI_DRAFTED");
    assert_eq!(body["created_by_kind"], "AGENT");
    assert_eq!(body["version"], json!(1));
    assert_eq!(body["citations"].as_array().unwrap().len(), 1);

    app.cleanup().await;
}

#[tokio::test]
async fn agent_may_not_create_a_draft_with_an_invalid_trait_payload() {
    let app = create_app().await;
    let mut body = draft_body(valid_citation());
    body["trait_payload"]["unit"] = json!("kelvin");
    body["trait_payload"]["measured_value"] = json!("hot");

    let (status, error) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(body),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{error}"
    );
    assert_eq!(error_code(&error), "TRAIT_PAYLOAD_INVALID");

    app.cleanup().await;
}

#[tokio::test]
async fn agent_g3_signing_is_rejected_and_security_audited() {
    let app = create_app().await;

    let (status, draft) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(valid_citation())),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{draft}");
    let event_id = draft["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(json!({"password": "irrelevant", "signing_meaning": "CLOSE", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_G3_REJECTED");
    assert_error_shape(&body);

    // The rejection must be recorded in the tenant audit chain even though the
    // request itself failed.
    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(AGENT_TOKEN)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let security = audit["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|r| r["action"] == "SECURITY_AGENT_G3_REJECTED");
    assert!(
        security.is_some(),
        "agent G3 rejection must be security audited: {audit}"
    );
    let security = security.unwrap();
    assert_eq!(security["category"], "SECURITY");
    assert_eq!(security["actor_kind"], "AGENT");
    assert_eq!(security["object_id"], json!(event_id));

    app.cleanup().await;
}

#[tokio::test]
async fn agent_may_not_accept_its_own_draft_or_issue_containment() {
    let app = create_app().await;

    let (status, draft) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(valid_citation())),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{draft}");
    let event_id = draft["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(json!({"to_state": "OPEN", "reason": "agent tries to accept", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");

    let (status, body) = send(
        &app,
        Req::post("/api/v1/containment-actions")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "event_id": event_id,
                "action_type": "LOT_HOLD",
                "hold_reason": "MICROBIOLOGICAL",
                "target_source_system": "WMS",
                "target_ref": "LOT-2026-0001",
                "target_version": "1",
                "authorization_basis": {"kind": "HUMAN_DECISION", "reference": "QA-DECISION-0001"},
                "quantity": 100,
                "unit": "kg",
                "deadline_at": "2026-12-06T00:00:00Z",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_NOT_PERMITTED");

    app.cleanup().await;
}

#[tokio::test]
async fn human_below_g3_cannot_sign() {
    let app = create_app().await;
    let operator = login(&app, OPERATOR_EMAIL, OPERATOR_PASSWORD).await;

    let (status, draft) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(valid_citation())),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{draft}");
    let event_id = draft["id"].as_str().unwrap().to_string();

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(&operator)
            .idem(&idem_key())
            .body(json!({"password": OPERATOR_PASSWORD, "signing_meaning": "REVIEW", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "INSUFFICIENT_GATE");

    app.cleanup().await;
}

#[tokio::test]
async fn human_revision_requires_if_match_and_a_reason_and_audits_the_diff() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, draft) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(valid_citation())),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{draft}");
    let event_id = draft["id"].as_str().unwrap().to_string();

    // Accept the draft first (human).
    let (status, accepted) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"to_state": "OPEN", "reason": "reviewed by QA", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{accepted}");
    let version = accepted["version"].as_i64().expect("version");

    // Missing If-Match.
    let (status, body) = send(
        &app,
        Req::patch(&format!("/api/v1/events/{event_id}"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"changes": {"severity": "CRITICAL"}, "reason_for_change": "escalation"})),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::PRECONDITION_REQUIRED,
        "{body}"
    );
    assert_eq!(error_code(&body), "PRECONDITION_REQUIRED");

    // Stale If-Match.
    let (status, body) = send(
        &app,
        Req::patch(&format!("/api/v1/events/{event_id}"))
            .token(&token)
            .idem(&idem_key())
            .if_match(version - 1)
            .body(json!({"changes": {"severity": "CRITICAL"}, "reason_for_change": "escalation"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "VERSION_CONFLICT");

    // Empty reason for change.
    let (status, body) = send(
        &app,
        Req::patch(&format!("/api/v1/events/{event_id}"))
            .token(&token)
            .idem(&idem_key())
            .if_match(version)
            .body(json!({"changes": {"severity": "CRITICAL"}, "reason_for_change": "   "})),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "REASON_FOR_CHANGE_REQUIRED");

    // Valid revision.
    let (status, revised) = send(
        &app,
        Req::patch(&format!("/api/v1/events/{event_id}"))
            .token(&token)
            .idem(&idem_key())
            .if_match(version)
            .body(json!({
                "changes": {"severity": "CRITICAL", "title": "Revised title"},
                "reason_for_change": "Escalated after confirming excursion duration",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{revised}");
    assert_eq!(revised["version"], json!(version + 1));
    assert_eq!(revised["diff"]["severity"]["from"], "MAJOR");
    assert_eq!(revised["diff"]["severity"]["to"], "CRITICAL");
    assert_eq!(revised["diff"]["title"]["to"], "Revised title");

    // The field diff is in the audit trail.
    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let revision = audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["action"] == "QUALITY_EVENT_REVISED");
    assert!(revision.is_some(), "revision must be audited: {audit}");
    let revision = revision.unwrap();
    assert_eq!(revision["payload"]["diff"]["severity"]["to"], "CRITICAL");
    assert_eq!(
        revision["payload"]["reason_for_change"],
        "Escalated after confirming excursion duration"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn signature_transition_audit_and_outbox_commit_in_one_transaction() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, draft) = send(
        &app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(valid_citation())),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{draft}");
    let event_id = draft["id"].as_str().unwrap().to_string();

    let (status, accepted) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"to_state": "OPEN", "reason": "reviewed", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{accepted}");

    // Wrong password.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"password": "wrong-password", "signing_meaning": "REVIEW", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED, "{body}");
    assert_eq!(error_code(&body), "SIGNATURE_PASSWORD_INVALID");

    // Correct password: signature + audit + outbox in one transaction.
    let (status, signed) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"password": QA_PASSWORD, "signing_meaning": "REVIEW", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{signed}");
    assert_eq!(signed["signature"]["signer_kind"], "HUMAN");
    assert_eq!(signed["signature"]["signing_meaning"], "REVIEW");
    assert_eq!(
        signed["signature"]["object_version"],
        signed["event"]["version"]
    );
    assert!(signed["outbox_message_id"].is_string());

    let signature_id: uuid::Uuid =
        serde_json::from_value(signed["signature"]["id"].clone()).expect("uuid");
    let outbox_id: uuid::Uuid =
        serde_json::from_value(signed["outbox_message_id"].clone()).expect("uuid");

    // Signature row.
    let row = sqlx::query("SELECT object_version, record_digest, signer_kind, audit_record_id FROM signatures WHERE id = $1")
        .bind(signature_id)
        .fetch_one(&app.admin_pool)
        .await
        .expect("signature row");
    let object_version: i32 = row.get("object_version");
    let digest: String = row.get("record_digest");
    let signer_kind: String = row.get("signer_kind");
    let audit_record_id: uuid::Uuid = row.get("audit_record_id");
    assert_eq!(signer_kind, "HUMAN");
    assert_eq!(
        i64::from(object_version),
        signed["event"]["version"].as_i64().unwrap()
    );
    assert_eq!(digest.len(), 64);

    // Audit record exists and is linked.
    let audit_action: String = sqlx::query_scalar("SELECT action FROM audit_records WHERE id = $1")
        .bind(audit_record_id)
        .fetch_one(&app.admin_pool)
        .await
        .expect("audit record");
    assert_eq!(audit_action, "SIGNATURE_RECORDED");

    // Outbox record exists and is a CloudEvent.
    let cloudevent: serde_json::Value =
        sqlx::query_scalar("SELECT cloudevent FROM outbox_messages WHERE id = $1")
            .bind(outbox_id)
            .fetch_one(&app.admin_pool)
            .await
            .expect("outbox row");
    assert_eq!(cloudevent["specversion"], "1.0");
    assert_eq!(cloudevent["type"], "qms.quality_event.signed");
    assert_eq!(cloudevent["tenantid"], json!(TENANT_A.to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn source_system_token_may_not_perform_human_actions() {
    let app = create_app().await;

    let (status, body) = send(
        &app,
        Req::post("/api/v1/recalls")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({"recall_level": "LEVEL_2", "scope": "LOT-1", "started_at": "2026-12-05T00:00:00Z"})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "SYSTEM_NOT_PERMITTED");

    app.cleanup().await;
}

#[tokio::test]
async fn source_system_may_not_ingest_for_an_unauthorized_source_system() {
    let app = create_app().await;

    let mut body = json!({
        "source_system": "ERP",
        "source_record_id": "ERP-0001",
        "source_version": "1",
        "site_id": "SITE-A",
        "occurred_at": "2026-12-01T08:00:00Z",
        "unit": "kg",
        "payload": {"a": 1},
        "sync_run_id": "SYNC-1",
        "object_type": "QUALITY_EVENT",
        "dry_run": false
    });

    let (status, error) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(body.clone()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{error}");
    assert_eq!(error_code(&error), "SOURCE_SYSTEM_NOT_ALLOWED");

    body["source_system"] = json!("LIMS");
    let (status, created) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(body),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{created}");

    app.cleanup().await;
}
