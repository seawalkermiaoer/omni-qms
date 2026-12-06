//! Final plan sections 5 and 9: a tenant's records and evidence can be carried
//! out, the export never crosses a tenant boundary, and every export — allowed
//! or refused — leaves an audit trail.

mod common;

use axum::http::StatusCode;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use common::*;
use serde_json::json;
use sqlx::Row;

async fn export(app: &TestApp, token: &str, object_type: &str) -> (StatusCode, serde_json::Value) {
    send(
        app,
        Req::get(&format!("/api/v1/exports?object_type={object_type}")).token(token),
    )
    .await
}

async fn audit_count(app: &TestApp, action: &str) -> i64 {
    sqlx::query("SELECT count(*)::bigint AS n FROM audit_records WHERE action = $1")
        .bind(action)
        .fetch_one(&app.admin_pool)
        .await
        .expect("audit count")
        .get("n")
}

#[tokio::test]
async fn a_human_export_carries_the_tenant_records_and_is_audited() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    create_source_record(
        &app,
        "SRC-EXP-1",
        json!({"record_category": "LIMS_RESULT", "product_ref": "PROD-EXP-1"}),
    )
    .await;

    let (status, body) = export(&app, &qa, "SOURCE_RECORD").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["object_type"], "SOURCE_RECORD");
    assert!(body["export_id"].is_string(), "{body}");
    assert!(body["exported_at"].is_string(), "{body}");

    let items = body["items"].as_array().expect("items");
    assert_eq!(body["record_count"], json!(items.len()));
    assert!(
        items
            .iter()
            .any(|item| item["source_record_id"] == "SRC-EXP-1"),
        "the exported records must contain the tenant's own source record: {body}"
    );
    assert!(items
        .iter()
        .all(|item| item["tenant_id"] == TENANT_A.to_string()));

    let export_id = body["export_id"].as_str().expect("export id").to_string();
    let audited: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM audit_records
          WHERE action = 'EXPORT_CREATED' AND payload->>'export_id' = $1",
    )
    .bind(&export_id)
    .fetch_one(&app.admin_pool)
    .await
    .expect("audit query")
    .get("n");
    assert_eq!(audited, 1);

    // The other exportable record families answer as well.
    for object_type in ["QUALITY_EVENT", "OBJECT_RECORD"] {
        let (status, body) = export(&app, &qa, object_type).await;
        assert_eq!(status, StatusCode::OK, "{object_type}: {body}");
        assert!(body["items"].is_array(), "{object_type}: {body}");
    }

    app.cleanup().await;
}

#[tokio::test]
async fn an_export_never_carries_another_tenants_records() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let other = tenant_b_token(&app).await;

    create_source_record(&app, "SRC-EXP-2", json!({"record_category": "LIMS_RESULT"})).await;

    let (status, own) = export(&app, &qa, "SOURCE_RECORD").await;
    assert_eq!(status, StatusCode::OK, "{own}");
    assert!(own["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|item| item["source_record_id"] == "SRC-EXP-2"));

    let (status, body) = export(&app, &other, "SOURCE_RECORD").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let items = body["items"].as_array().expect("items");
    assert!(
        items
            .iter()
            .all(|item| item["source_record_id"] != "SRC-EXP-2"),
        "tenant B must never receive tenant A's records: {body}"
    );
    assert!(items
        .iter()
        .all(|item| item["tenant_id"] == TENANT_B.to_string()));

    app.cleanup().await;
}

#[tokio::test]
async fn an_agent_or_a_source_system_may_never_export_and_the_refusal_is_audited() {
    let app = create_app().await;

    let (status, agent) = export(&app, AGENT_TOKEN, "SOURCE_RECORD").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{agent}");
    assert_eq!(error_code(&agent), "EXPORT_HUMAN_ONLY");
    assert_error_shape(&agent);

    let (status, source) = export(&app, SOURCE_TOKEN, "QUALITY_EVENT").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{source}");
    assert_eq!(error_code(&source), "EXPORT_HUMAN_ONLY");
    assert_error_shape(&source);

    assert_eq!(audit_count(&app, "EXPORT_CREATED").await, 0);
    assert_eq!(audit_count(&app, "SECURITY_EXPORT_REJECTED").await, 2);

    app.cleanup().await;
}

#[tokio::test]
async fn an_unsupported_export_object_type_is_refused() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let (status, body) = export(&app, &qa, "AUDIT_RECORD").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "EXPORT_OBJECT_TYPE_UNSUPPORTED");
    assert!(body["details"]["supported"].is_array(), "{body}");

    let (status, body) = send(&app, Req::get("/api/v1/exports").token(&qa)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "VALIDATION_FAILED");

    assert_eq!(audit_count(&app, "EXPORT_CREATED").await, 0);

    app.cleanup().await;
}

#[tokio::test]
async fn a_bounded_export_never_pretends_to_be_complete() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    create_source_record(&app, "SRC-EXP-3", json!({"record_category": "LIMS_RESULT"})).await;
    create_source_record(&app, "SRC-EXP-4", json!({"record_category": "LIMS_RESULT"})).await;

    let (status, body) = send(
        &app,
        Req::get("/api/v1/exports?object_type=SOURCE_RECORD&limit=1").token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["items"].as_array().expect("items").len(), 1);
    assert_eq!(body["record_count"], json!(1));
    assert_eq!(body["truncated"], json!(true), "{body}");

    let (status, body) = export(&app, &qa, "SOURCE_RECORD").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["truncated"], json!(false), "{body}");

    app.cleanup().await;
}

async fn upload_evidence(
    app: &TestApp,
    token: &str,
    object_id: &str,
    bytes: &[u8],
) -> serde_json::Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/attachments")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "object_type": "SOURCE_RECORD",
                "object_id": object_id,
                "kind": "IMAGE",
                "file_name": "disposal-photo.png",
                "content_type": "image/png",
                "content_base64": STANDARD.encode(bytes),
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    created
}

#[tokio::test]
async fn an_attachment_export_carries_the_evidence_bytes_and_stays_inside_the_tenant() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let other = tenant_b_token(&app).await;

    let record = create_source_record(
        &app,
        "SRC-EXP-ATT-1",
        json!({"record_category": "LIMS_RESULT", "product_ref": "PROD-EXP-ATT-1"}),
    )
    .await;
    let object_id = record["id"].as_str().expect("record id").to_string();

    let bytes = b"\x89PNG\r\n\x1a\ndisposal evidence".to_vec();
    let created = upload_evidence(&app, &qa, &object_id, &bytes).await;

    let (status, body) = export(&app, &qa, "ATTACHMENT").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["object_type"], "ATTACHMENT");
    let items = body["items"].as_array().expect("items");
    let carried = items
        .iter()
        .find(|item| item["id"] == created["id"])
        .expect("the export must carry the tenant's own evidence");
    assert_eq!(carried["content_hash"], created["content_hash"]);
    assert_eq!(carried["content_base64"], STANDARD.encode(&bytes));
    assert_eq!(carried["verified"], json!(true), "{carried}");
    assert_eq!(carried["object_id"], object_id);
    assert!(items
        .iter()
        .all(|item| item["tenant_id"] == TENANT_A.to_string()));

    let export_id = body["export_id"].as_str().expect("export id").to_string();
    let audited: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM audit_records
          WHERE action = 'EXPORT_CREATED' AND payload->>'export_id' = $1",
    )
    .bind(&export_id)
    .fetch_one(&app.admin_pool)
    .await
    .expect("audit query")
    .get("n");
    assert_eq!(audited, 1);

    // Evidence may never be carried out by an agent or a source system.
    let (status, agent) = export(&app, AGENT_TOKEN, "ATTACHMENT").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{agent}");
    assert_eq!(error_code(&agent), "EXPORT_HUMAN_ONLY");

    // Another tenant never receives this tenant's evidence.
    let (status, foreign) = export(&app, &other, "ATTACHMENT").await;
    assert_eq!(status, StatusCode::OK, "{foreign}");
    assert!(foreign["items"]
        .as_array()
        .expect("items")
        .iter()
        .all(|item| item["id"] != created["id"]));

    app.cleanup().await;
}

#[tokio::test]
async fn an_attachment_export_is_refused_when_the_stored_evidence_is_missing_or_altered() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let record = create_source_record(
        &app,
        "SRC-EXP-ATT-2",
        json!({"record_category": "LIMS_RESULT", "product_ref": "PROD-EXP-ATT-2"}),
    )
    .await;
    let object_id = record["id"].as_str().expect("record id").to_string();
    let bytes = b"\x89PNG\r\n\x1a\ndisposal evidence".to_vec();
    let created = upload_evidence(&app, &qa, &object_id, &bytes).await;
    let content_hash = created["content_hash"].as_str().expect("hash").to_string();

    let stored = app
        .object_store_root
        .join(TENANT_A.to_string())
        .join(&content_hash);
    std::fs::remove_file(&stored).expect("remove stored evidence");

    let (status, missing) = export(&app, &qa, "ATTACHMENT").await;
    assert_eq!(status, StatusCode::CONFLICT, "{missing}");
    assert_eq!(
        error_code(&missing),
        "EXPORT_ATTACHMENT_CONTENT_UNAVAILABLE"
    );
    assert_eq!(missing["details"]["reason"], json!("MISSING"), "{missing}");
    assert_eq!(missing["details"]["attachment_ids"][0], created["id"]);
    assert_error_shape(&missing);
    assert_eq!(audit_count(&app, "EXPORT_CREATED").await, 0);

    std::fs::write(&stored, b"altered evidence").expect("write altered evidence");
    let (status, altered) = export(&app, &qa, "ATTACHMENT").await;
    assert_eq!(status, StatusCode::CONFLICT, "{altered}");
    assert_eq!(
        error_code(&altered),
        "EXPORT_ATTACHMENT_CONTENT_UNAVAILABLE"
    );
    assert_eq!(
        altered["details"]["reason"],
        json!("DIGEST_MISMATCH"),
        "{altered}"
    );
    assert_eq!(audit_count(&app, "EXPORT_CREATED").await, 0);

    // The evidence itself still refuses to serve altered bytes.
    let id = created["id"].as_str().expect("attachment id");
    let (status, content) = send(
        &app,
        Req::get(&format!("/api/v1/attachments/{id}/content")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{content}");
    assert_eq!(error_code(&content), "ATTACHMENT_HASH_MISMATCH");

    app.cleanup().await;
}
