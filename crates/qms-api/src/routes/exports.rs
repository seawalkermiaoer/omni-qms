//! Final plan sections 5 and 9: a tenant's records can be carried out of the
//! platform, an export never crosses a tenant boundary and every export —
//! allowed or refused — leaves an audit trail.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use chrono::Utc;
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{json_response, security_audit, AuthorizeExt, ReqCtx};
use crate::state::AppState;
use crate::storage::ObjectStore;
use qms_kernel::attachment::verify_content;
use qms_kernel::gate::{Action, IdentityKind};

/// The record families a tenant may carry out.
pub(crate) const EXPORT_OBJECT_TYPES: [&str; 4] = [
    "QUALITY_EVENT",
    "SOURCE_RECORD",
    "OBJECT_RECORD",
    "ATTACHMENT",
];

/// Carrying records out is a human act; an agent or a connector never may.
pub(crate) const EXPORT_HUMAN_ONLY: bool = true;

/// Every export, allowed or refused, leaves an audit entry.
pub(crate) const EXPORT_AUDITED: bool = true;

/// How a tenant carries its records out, as the delivery package reports it.
///
/// The flags are the ones the handler enforces, so the package cannot claim a
/// data exit that the running service does not actually offer.
pub(crate) fn data_exit() -> qms_kernel::delivery::DataExit {
    qms_kernel::delivery::DataExit {
        object_types: EXPORT_OBJECT_TYPES
            .iter()
            .map(|object_type| object_type.to_string())
            .collect(),
        human_only: EXPORT_HUMAN_ONLY,
        audited: EXPORT_AUDITED,
    }
}

const QUALITY_EVENT_SQL: &str = "SELECT row_to_json(exported) AS doc FROM (
     SELECT id, tenant_id, event_no, title, description, severity, status, origin, site_id,
            trait_ref, trait_payload, rule_id, citations, source_refs, created_by_actor_id,
            created_by_kind, version, closed_at, created_at, updated_at
       FROM quality_events WHERE tenant_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2
 ) AS exported";

const SOURCE_RECORD_SQL: &str = "SELECT row_to_json(exported) AS doc FROM (
     SELECT id, tenant_id, source_system, source_record_id, current_version, site_id, object_type,
            object_id, latest_payload_hash, created_at, updated_at
       FROM source_records WHERE tenant_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2
 ) AS exported";

const OBJECT_RECORD_SQL: &str = "SELECT row_to_json(exported) AS doc FROM (
     SELECT id, tenant_id, object_type, status, version, payload, linked_refs, source_system,
            source_record_ref, created_by_actor_id, created_by_kind, created_at, updated_at
       FROM object_records WHERE tenant_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2
 ) AS exported";

const ATTACHMENT_SQL: &str = "SELECT row_to_json(exported) AS doc FROM (
     SELECT id, tenant_id, object_type, object_id, kind, file_name, content_type, size_bytes,
            content_hash, captured_by_actor_id, captured_at
       FROM attachments WHERE tenant_id = $1 ORDER BY captured_at DESC, id DESC LIMIT $2
 ) AS exported";

/// The export request.
#[derive(Debug, Deserialize)]
pub struct ExportQuery {
    pub object_type: Option<String>,
    pub limit: Option<i64>,
}

async fn export_rows(tx: &mut Tx, sql: &str, tenant_id: Uuid, limit: i64) -> ApiResult<Vec<Value>> {
    let rows = sqlx::query(sql)
        .bind(tenant_id)
        .bind(limit)
        .fetch_all(&mut **tx)
        .await?;
    Ok(rows.iter().map(|row| row.get::<Value, _>("doc")).collect())
}

/// Attaches the stored bytes to every exported evidence row.
///
/// An evidence export that silently dropped the bytes would let a tenant
/// believe it had carried its evidence out, so a missing or altered object
/// refuses the whole export and says which attachment could not be carried.
async fn carry_evidence(state: &AppState, ctx: &ReqCtx, items: &mut [Value]) -> ApiResult<()> {
    let store = ObjectStore::new(state.config().object_store_root.clone());
    let mut reason = "MISSING";
    let mut unavailable: Vec<Value> = Vec::new();

    for item in items.iter_mut() {
        let content_hash = item["content_hash"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        match store.get(ctx.tenant_id(), &content_hash) {
            Ok(bytes) => match verify_content(&bytes, &content_hash) {
                Ok(()) => {
                    item["content_base64"] = json!(STANDARD.encode(&bytes));
                    item["verified"] = json!(true);
                }
                Err(_) => {
                    reason = "DIGEST_MISMATCH";
                    unavailable.push(item["id"].clone());
                }
            },
            Err(_) => unavailable.push(item["id"].clone()),
        }
    }

    if unavailable.is_empty() {
        return Ok(());
    }

    security_audit(
        state,
        ctx,
        "SECURITY_EXPORT_REJECTED",
        Some("ATTACHMENT"),
        None,
        json!({
            "reason": reason,
            "attachment_ids": unavailable,
        }),
    )
    .await;

    Err(ApiError::conflict(
        "EXPORT_ATTACHMENT_CONTENT_UNAVAILABLE",
        "an evidence export may never be produced without the stored bytes",
    )
    .with_details(json!({
        "reason": reason,
        "attachment_ids": unavailable,
    })))
}

/// `GET /api/v1/exports?object_type=..&limit=N`
pub async fn export_records(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<ExportQuery>,
) -> ApiResult<Response> {
    let Some(object_type) = query.object_type else {
        return Err(ApiError::validation("`object_type` is required"));
    };
    let limit = query.limit.unwrap_or(200).clamp(1, 5000);

    if !EXPORT_OBJECT_TYPES.contains(&object_type.as_str()) {
        return Err(ApiError::unprocessable(
            "EXPORT_OBJECT_TYPE_UNSUPPORTED",
            format!("{object_type} records cannot be exported"),
        )
        .with_details(json!({ "supported": EXPORT_OBJECT_TYPES })));
    }

    // Bulk export is a human act: an agent or a connector must never be able to
    // carry a tenant's records out of the platform.
    if EXPORT_HUMAN_ONLY && ctx.actor().kind != IdentityKind::Human {
        security_audit(
            &state,
            &ctx,
            "SECURITY_EXPORT_REJECTED",
            Some(&object_type),
            None,
            json!({
                "actor_kind": ctx.actor_kind(),
                "limit": limit,
            }),
        )
        .await;
        return Err(ApiError::forbidden(
            "EXPORT_HUMAN_ONLY",
            "only a human identity may export tenant records",
        ));
    }

    ctx.authorize(&state, Action::Read, Some(&object_type), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    // One row beyond the limit is fetched so a partial export can say so.
    let sql = match object_type.as_str() {
        "QUALITY_EVENT" => QUALITY_EVENT_SQL,
        "SOURCE_RECORD" => SOURCE_RECORD_SQL,
        "ATTACHMENT" => ATTACHMENT_SQL,
        _ => OBJECT_RECORD_SQL,
    };
    let mut items = export_rows(&mut tx, sql, ctx.tenant_id(), limit + 1).await?;
    let truncated = items.len() as i64 > limit;
    items.truncate(limit as usize);

    if object_type == "ATTACHMENT" {
        carry_evidence(&state, &ctx, &mut items).await?;
    }

    let export_id = Uuid::new_v4();
    let exported_at = Utc::now();
    if EXPORT_AUDITED {
        append_audit(
            &mut tx,
            AuditParams::new(
                ctx.tenant_id(),
                ctx.actor_kind(),
                ctx.actor_id(),
                "EXPORT_CREATED",
                "SECURITY",
                json!({
                    "export_id": export_id.to_string(),
                    "object_type": object_type,
                    "record_count": items.len() as i64,
                    "truncated": truncated,
                    "limit": limit,
                }),
            )
            .request(ctx.request_id),
        )
        .await?;
    }
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "export_id": export_id,
            "object_type": object_type,
            "exported_at": exported_at,
            "record_count": items.len(),
            "truncated": truncated,
            "items": items,
        }),
    ))
}
