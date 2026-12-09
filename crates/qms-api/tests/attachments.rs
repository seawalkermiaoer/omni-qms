//! Final plan sections 5, 8 and 12: evidence attachments are stored in a
//! content-addressed object store, are isolated per tenant, may never be
//! captured by an agent or a source system, and are re-verified on every read.

mod common;

use axum::http::StatusCode;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use common::*;
use qms_kernel::attachment::{content_hash, MAX_ATTACHMENT_BYTES};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

async fn source_record_id(app: &TestApp, record_ref: &str) -> String {
    let created = create_source_record(
        app,
        record_ref,
        json!({"record_category": "LIMS_RESULT", "product_ref": "PROD-ATT-1"}),
    )
    .await;
    created["id"]
        .as_str()
        .expect("source record id")
        .to_string()
}

fn upload_body(object_id: &str, file_name: &str, kind: &str, bytes: &[u8]) -> Value {
    json!({
        "object_type": "SOURCE_RECORD",
        "object_id": object_id,
        "kind": kind,
        "file_name": file_name,
        "content_type": "image/png",
        "content_base64": STANDARD.encode(bytes),
    })
}

async fn upload(app: &TestApp, token: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/attachments")
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

#[tokio::test]
async fn an_uploaded_attachment_reads_back_byte_identical_and_is_audited() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let object_id = source_record_id(&app, "SRC-ATT-1").await;

    let bytes = b"\x89PNG\r\n\x1a\ndisposal evidence photo".to_vec();
    let (status, created) = upload(
        &app,
        &qa,
        upload_body(&object_id, "disposal-photo.png", "IMAGE", &bytes),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["object_type"], "SOURCE_RECORD");
    assert_eq!(created["object_id"], object_id);
    assert_eq!(created["kind"], "IMAGE");
    assert_eq!(created["file_name"], "disposal-photo.png");
    assert_eq!(created["size_bytes"], bytes.len() as i64);
    assert_eq!(created["content_hash"], content_hash(&bytes));
    assert_eq!(created["captured_by_actor_id"], QA_ACTOR_ID.to_string());

    let id = created["id"].as_str().expect("attachment id").to_string();

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/attachments/{id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["content_hash"], created["content_hash"]);
    assert_eq!(detail["object_id"], object_id);

    let (status, content) = send(
        &app,
        Req::get(&format!("/api/v1/attachments/{id}/content")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{content}");
    assert_eq!(content["verified"], true);
    assert_eq!(content["content_hash"], content_hash(&bytes));
    let decoded = STANDARD
        .decode(content["content_base64"].as_str().expect("base64 body"))
        .expect("decodable base64");
    assert_eq!(decoded, bytes);

    let (status, list) = send(
        &app,
        Req::get(&format!(
            "/api/v1/attachments?object_type=SOURCE_RECORD&object_id={object_id}"
        ))
        .token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert_eq!(list["items"].as_array().expect("items").len(), 1);
    assert_eq!(list["items"][0]["id"], id);

    // Capturing evidence is part of the tenant's SM3 audit chain.
    let audited: i64 = sqlx::query(
        "SELECT count(*)::bigint AS n FROM audit_records
          WHERE tenant_id = $1 AND action = 'ATTACHMENT_CAPTURED' AND object_id = $2",
    )
    .bind(TENANT_A)
    .bind(Uuid::parse_str(&id).expect("uuid"))
    .fetch_one(&app.admin_pool)
    .await
    .expect("audit query")
    .get("n");
    assert_eq!(audited, 1);

    app.cleanup().await;
}

#[tokio::test]
async fn an_attachment_is_invisible_to_another_tenant() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let other = tenant_b_token(&app).await;
    let object_id = source_record_id(&app, "SRC-ATT-2").await;

    let (status, created) = upload(
        &app,
        &qa,
        upload_body(&object_id, "photo.png", "IMAGE", b"tenant a evidence"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().expect("attachment id").to_string();

    let (status, detail) = send(
        &app,
        Req::get(&format!("/api/v1/attachments/{id}")).token(&other),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{detail}");
    assert_eq!(error_code(&detail), "ATTACHMENT_NOT_FOUND");
    assert_error_shape(&detail);

    let (status, content) = send(
        &app,
        Req::get(&format!("/api/v1/attachments/{id}/content")).token(&other),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{content}");
    assert_eq!(error_code(&content), "ATTACHMENT_NOT_FOUND");

    let (status, list) = send(
        &app,
        Req::get(&format!(
            "/api/v1/attachments?object_type=SOURCE_RECORD&object_id={object_id}"
        ))
        .token(&other),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    assert!(list["items"].as_array().expect("items").is_empty());

    // And tenant B may not attach its own evidence to tenant A's object.
    let (status, refused) = upload(
        &app,
        &other,
        upload_body(&object_id, "intruder.png", "IMAGE", b"tenant b evidence"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    assert_eq!(error_code(&refused), "ATTACHMENT_OBJECT_NOT_FOUND");

    app.cleanup().await;
}

#[tokio::test]
async fn an_agent_or_a_source_system_may_never_capture_evidence() {
    let app = create_app().await;
    let object_id = source_record_id(&app, "SRC-ATT-3").await;

    let (status, agent) = upload(
        &app,
        AGENT_TOKEN,
        upload_body(&object_id, "agent.png", "IMAGE", b"agent evidence"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{agent}");
    assert_eq!(error_code(&agent), "AGENT_NOT_PERMITTED");
    assert_error_shape(&agent);

    let (status, source) = upload(
        &app,
        SOURCE_TOKEN,
        upload_body(&object_id, "lims.png", "IMAGE", b"source evidence"),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{source}");
    assert_eq!(error_code(&source), "ATTACHMENT_HUMAN_ONLY");
    assert_error_shape(&source);

    // Nothing was stored for either refused identity.
    let stored: i64 = sqlx::query("SELECT count(*)::bigint AS n FROM attachments")
        .fetch_one(&app.admin_pool)
        .await
        .expect("count attachments")
        .get("n");
    assert_eq!(stored, 0);

    app.cleanup().await;
}

#[tokio::test]
async fn evidence_may_only_be_attached_to_an_object_that_exists_in_the_tenant() {
    let app = create_app().await;
    let qa = qa_token(&app).await;

    let missing = Uuid::new_v4().to_string();
    let (status, body) = upload(
        &app,
        &qa,
        upload_body(&missing, "orphan.png", "IMAGE", b"orphan evidence"),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "ATTACHMENT_OBJECT_NOT_FOUND");

    let mut unsupported = upload_body(&missing, "orphan.png", "IMAGE", b"orphan evidence");
    unsupported["object_type"] = json!("BOGUS_OBJECT");
    let (status, body) = upload(&app, &qa, unsupported).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "ATTACHMENT_OBJECT_TYPE_UNSUPPORTED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_malformed_or_oversized_attachment_is_refused_before_anything_is_stored() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let object_id = source_record_id(&app, "SRC-ATT-4").await;

    let (status, body) = upload(
        &app,
        &qa,
        upload_body(&object_id, "   ", "IMAGE", b"named evidence"),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "ATTACHMENT_FILENAME_REQUIRED");

    let (status, body) = upload(
        &app,
        &qa,
        upload_body(&object_id, "empty.png", "IMAGE", b""),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "ATTACHMENT_EMPTY");

    let (status, body) = upload(
        &app,
        &qa,
        upload_body(&object_id, "audio.mp3", "AUDIO", b"audio evidence"),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "ATTACHMENT_KIND_UNKNOWN");

    let mut not_base64 = upload_body(&object_id, "broken.png", "IMAGE", b"unused");
    not_base64["content_base64"] = json!("!!! not base64 !!!");
    let (status, body) = upload(&app, &qa, not_base64).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "ATTACHMENT_CONTENT_INVALID");

    let oversized = vec![3u8; MAX_ATTACHMENT_BYTES as usize + 1];
    let (status, body) = upload(
        &app,
        &qa,
        upload_body(&object_id, "huge.png", "IMAGE", &oversized),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "ATTACHMENT_TOO_LARGE");
    assert_eq!(
        body["details"]["max_bytes"],
        json!(MAX_ATTACHMENT_BYTES),
        "{body}"
    );

    let stored: i64 = sqlx::query("SELECT count(*)::bigint AS n FROM attachments")
        .fetch_one(&app.admin_pool)
        .await
        .expect("count attachments")
        .get("n");
    assert_eq!(stored, 0);

    app.cleanup().await;
}

#[tokio::test]
async fn a_tampered_stored_body_is_detected_on_read() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let object_id = source_record_id(&app, "SRC-ATT-5").await;

    let bytes = b"disposal photo bytes";
    let (status, created) = upload(
        &app,
        &qa,
        upload_body(&object_id, "disposal.png", "IMAGE", bytes),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = created["id"].as_str().expect("attachment id").to_string();
    let hash = created["content_hash"].as_str().expect("hash").to_string();

    let stored_path = app.object_store_root.join(TENANT_A.to_string()).join(&hash);
    std::fs::write(&stored_path, b"tampered bytes").expect("tamper with the stored object");

    let (status, body) = send(
        &app,
        Req::get(&format!("/api/v1/attachments/{id}/content")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR, "{body}");
    assert_eq!(error_code(&body), "ATTACHMENT_HASH_MISMATCH");
    assert_eq!(body["details"]["expected"], hash);

    app.cleanup().await;
}

#[tokio::test]
async fn stored_evidence_bytes_can_never_be_replaced() {
    use qms_api::storage::filesystem::FilesystemBackend;
    use qms_api::storage::ObjectBackend;

    let app = create_app().await;
    let store = FilesystemBackend::new(app.object_store_root.clone());
    let hash = content_hash(b"original evidence bytes");

    store
        .put(TENANT_A, &hash, b"original evidence bytes")
        .await
        .expect("first store");
    store
        .put(TENANT_A, &hash, b"original evidence bytes")
        .await
        .expect("storing the same bytes again is a no-op");

    let refusal = store
        .put(TENANT_A, &hash, b"replacement bytes")
        .await
        .expect_err("stored evidence must be immutable");
    assert_eq!(refusal.status, StatusCode::CONFLICT);
    assert_eq!(refusal.code, "ATTACHMENT_CONTENT_IMMUTABLE");
    assert_eq!(
        store.get(TENANT_A, &hash).await.expect("read"),
        b"original evidence bytes".to_vec()
    );

    app.cleanup().await;
}

#[tokio::test]
async fn captured_evidence_rows_can_never_be_deleted_or_rewritten() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let object_id = source_record_id(&app, "SRC-ATT-6").await;

    let (status, created) = upload(
        &app,
        &qa,
        upload_body(&object_id, "disposal.png", "IMAGE", b"evidence bytes"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = Uuid::parse_str(created["id"].as_str().expect("attachment id")).expect("uuid");

    let deleted = sqlx::query("DELETE FROM attachments WHERE id = $1")
        .bind(id)
        .execute(&app.admin_pool)
        .await;
    assert!(deleted.is_err(), "evidence rows must be append-only");

    let rewritten = sqlx::query("UPDATE attachments SET file_name = 'other.png' WHERE id = $1")
        .bind(id)
        .execute(&app.admin_pool)
        .await;
    assert!(rewritten.is_err(), "evidence rows must be append-only");

    app.cleanup().await;
}
