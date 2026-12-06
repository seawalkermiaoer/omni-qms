//! Final plan sections 5, 8 and 12: evidence attachments.
//!
//! Attachment bytes live in a content-addressed object store; the row records
//! what was captured, for which object, by whom and under which SM3 digest.
//! Capturing evidence is a G2 record write that a source system may never
//! perform, and every read re-verifies the stored bytes against the recorded
//! digest so that altered evidence is detected rather than served.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    json_response, parse_body, parse_uuid, req_str, req_uuid, AuthorizeExt, ReqCtx,
};
use crate::state::AppState;
use crate::storage::ObjectStore;
use qms_kernel::attachment::{
    build_metadata, verify_content, AttachmentError, MAX_ATTACHMENT_BYTES,
};
use qms_kernel::gate::{Action, IdentityKind};

/// The objects that may carry evidence.
const ATTACHMENT_OBJECT_TYPES: [&str; 5] = [
    "SOURCE_RECORD",
    "QUALITY_EVENT",
    "CONTAINMENT_ACTION",
    "RECALL",
    "OBJECT_RECORD",
];

const ATTACHMENT_COLUMNS: &str = "id, tenant_id, object_type, object_id, kind, file_name, \
     content_type, size_bytes, content_hash, captured_by_actor_id, captured_at";

fn attachment_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "object_type": row.get::<String, _>("object_type"),
        "object_id": row.get::<Uuid, _>("object_id"),
        "kind": row.get::<String, _>("kind"),
        "file_name": row.get::<String, _>("file_name"),
        "content_type": row.get::<String, _>("content_type"),
        "size_bytes": row.get::<i64, _>("size_bytes"),
        "content_hash": row.get::<String, _>("content_hash"),
        "captured_by_actor_id": row.get::<Uuid, _>("captured_by_actor_id"),
        "captured_at": row.get::<DateTime<Utc>, _>("captured_at"),
    })
}

fn attachment_error(error: AttachmentError) -> ApiError {
    let status = match &error {
        AttachmentError::HashMismatch { .. } => StatusCode::INTERNAL_SERVER_ERROR,
        _ => StatusCode::UNPROCESSABLE_ENTITY,
    };
    let details = match &error {
        AttachmentError::TooLarge {
            size_bytes,
            max_bytes,
        } => json!({ "size_bytes": size_bytes, "max_bytes": max_bytes }),
        AttachmentError::HashMismatch { expected, actual } => {
            json!({ "expected": expected, "actual": actual })
        }
        AttachmentError::UnknownKind(kind) => json!({ "kind": kind }),
        _ => Value::Null,
    };
    ApiError::new(status, error.code(), error.message()).with_details(details)
}

/// Whether the object exists inside the acting tenant. Row level security
/// hides another tenant's rows, so a cross-tenant object simply does not exist.
async fn object_exists(tx: &mut Tx, object_id: Uuid) -> ApiResult<bool> {
    let row = sqlx::query(
        "SELECT EXISTS (
             SELECT 1 FROM source_records WHERE id = $1
             UNION ALL SELECT 1 FROM quality_events WHERE id = $1
             UNION ALL SELECT 1 FROM containment_actions WHERE id = $1
             UNION ALL SELECT 1 FROM recalls WHERE id = $1
             UNION ALL SELECT 1 FROM object_records WHERE id = $1
         ) AS found",
    )
    .bind(object_id)
    .fetch_one(&mut **tx)
    .await?;
    Ok(row.get::<bool, _>("found"))
}

/// `POST /api/v1/attachments`
pub async fn capture_attachment(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let object_type = req_str(&payload, "object_type")?;
    let object_id = req_uuid(&payload, "object_id")?;

    if !ATTACHMENT_OBJECT_TYPES.contains(&object_type.as_str()) {
        return Err(ApiError::unprocessable(
            "ATTACHMENT_OBJECT_TYPE_UNSUPPORTED",
            format!("evidence may not be attached to a {object_type}"),
        )
        .with_details(json!({ "supported": ATTACHMENT_OBJECT_TYPES })));
    }

    ctx.authorize(
        &state,
        Action::WriteRecord,
        Some(&object_type),
        Some(object_id),
    )
    .await?;

    // A connector records source facts; it never files evidence for a person.
    if ctx.actor().kind == IdentityKind::System {
        return Err(ApiError::forbidden(
            "ATTACHMENT_HUMAN_ONLY",
            "evidence may only be captured by a human identity or by an agent acting under a human delegation",
        ));
    }

    let kind = req_str(&payload, "kind")?;
    let file_name = req_str(&payload, "file_name")?;
    let content_type = req_str(&payload, "content_type")?;
    let encoded = req_str(&payload, "content_base64")?;
    let bytes = STANDARD.decode(encoded.trim()).map_err(|_| {
        ApiError::unprocessable(
            "ATTACHMENT_CONTENT_INVALID",
            "`content_base64` is not valid base64",
        )
    })?;
    let metadata = build_metadata(
        &file_name,
        &content_type,
        &kind,
        &bytes,
        MAX_ATTACHMENT_BYTES,
    )
    .map_err(attachment_error)?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    if !object_exists(&mut tx, object_id).await? {
        return Err(ApiError::not_found(
            "ATTACHMENT_OBJECT_NOT_FOUND",
            "the object this evidence belongs to does not exist in this tenant",
        ));
    }

    ObjectStore::new(state.config().object_store_root.clone()).put(
        ctx.tenant_id(),
        &metadata.content_hash,
        &bytes,
    )?;

    let id = Uuid::new_v4();
    let row = sqlx::query(&format!(
        "INSERT INTO attachments (id, tenant_id, object_type, object_id, kind, file_name,
                                  content_type, size_bytes, content_hash, captured_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         RETURNING {ATTACHMENT_COLUMNS}"
    ))
    .bind(id)
    .bind(ctx.tenant_id())
    .bind(&object_type)
    .bind(object_id)
    .bind(metadata.kind.as_str())
    .bind(&metadata.file_name)
    .bind(&metadata.content_type)
    .bind(metadata.size_bytes)
    .bind(&metadata.content_hash)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ATTACHMENT_CAPTURED",
            "EVIDENCE",
            json!({
                "attachment_id": id.to_string(),
                "object_type": object_type,
                "object_id": object_id.to_string(),
                "kind": metadata.kind.as_str(),
                "file_name": metadata.file_name,
                "content_type": metadata.content_type,
                "size_bytes": metadata.size_bytes,
                "content_hash": metadata.content_hash,
            }),
        )
        .object("ATTACHMENT", id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, attachment_json(&row)))
}

/// The object an attachment list is scoped to.
#[derive(Debug, Deserialize)]
pub struct AttachmentQuery {
    pub object_type: Option<String>,
    pub object_id: Option<String>,
}

/// `GET /api/v1/attachments?object_type=..&object_id=..`
pub async fn list_attachments(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<AttachmentQuery>,
) -> ApiResult<Response> {
    let (Some(object_type), Some(object_id)) = (query.object_type, query.object_id) else {
        return Err(ApiError::validation(
            "`object_type` and `object_id` are both required",
        ));
    };
    let object_id = parse_uuid(&object_id, "object_id")?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    // An object outside the caller's tenant or site scope is hidden by row level
    // security, so its evidence rows are filtered out rather than served.
    let rows = sqlx::query(&format!(
        "SELECT {ATTACHMENT_COLUMNS} FROM attachments
          WHERE tenant_id = $1 AND object_type = $2 AND object_id = $3
            AND (
                 (object_type = 'SOURCE_RECORD'
                  AND EXISTS (SELECT 1 FROM source_records r WHERE r.id = attachments.object_id))
              OR (object_type = 'QUALITY_EVENT'
                  AND EXISTS (SELECT 1 FROM quality_events e WHERE e.id = attachments.object_id))
              OR (object_type = 'CONTAINMENT_ACTION'
                  AND EXISTS (SELECT 1 FROM containment_actions a WHERE a.id = attachments.object_id))
              OR (object_type = 'RECALL'
                  AND EXISTS (SELECT 1 FROM recalls c WHERE c.id = attachments.object_id))
              OR (object_type = 'OBJECT_RECORD'
                  AND EXISTS (SELECT 1 FROM object_records o WHERE o.id = attachments.object_id))
            )
          ORDER BY captured_at, id"
    ))
    .bind(ctx.tenant_id())
    .bind(&object_type)
    .bind(object_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(attachment_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

async fn load_attachment(
    state: &AppState,
    ctx: &ReqCtx,
    id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = sqlx::query(&format!(
        "SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE tenant_id = $1 AND id = $2"
    ))
    .bind(ctx.tenant_id())
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        ApiError::not_found(
            "ATTACHMENT_NOT_FOUND",
            "the attachment does not exist in this tenant",
        )
    })?;
    let object_id: Uuid = row.get("object_id");
    if !object_exists(&mut tx, object_id).await? {
        return Err(ApiError::not_found(
            "ATTACHMENT_NOT_FOUND",
            "the attachment does not exist in this tenant",
        ));
    }
    tx.commit().await?;
    Ok(row)
}

/// `GET /api/v1/attachments/{id}`
pub async fn attachment_detail(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = parse_uuid(&id, "id")?;
    let row = load_attachment(&state, &ctx, id).await?;
    Ok(json_response(StatusCode::OK, attachment_json(&row)))
}

/// `GET /api/v1/attachments/{id}/content`
pub async fn attachment_content(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = parse_uuid(&id, "id")?;
    let row = load_attachment(&state, &ctx, id).await?;
    let content_hash = row.get::<String, _>("content_hash");
    let content_type = row.get::<String, _>("content_type");

    let bytes = ObjectStore::new(state.config().object_store_root.clone())
        .get(ctx.tenant_id(), &content_hash)?;
    verify_content(&bytes, &content_hash).map_err(attachment_error)?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "id": id,
            "content_type": content_type,
            "size_bytes": bytes.len() as i64,
            "content_hash": content_hash,
            "content_base64": STANDARD.encode(&bytes),
            "verified": true,
        }),
    ))
}
