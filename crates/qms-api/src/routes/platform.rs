//! Platform endpoints: health, authentication, the object contract registry
//! and controlled documents.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::auth::{actor_json, login};
use crate::db::begin_tenant;
use crate::error::{ApiError, ApiResult};
use crate::routes::{parse_body, parse_uuid, req_str, ReqCtx};
use crate::state::AppState;
use qms_kernel::objects;

/// `GET /health`
pub async fn health(State(state): State<AppState>) -> Response {
    let database = match sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(state.pool())
        .await
    {
        Ok(_) => "ok",
        Err(_) => "unavailable",
    };
    let status = if database == "ok" {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    (
        status,
        Json(json!({
            "status": if database == "ok" { "ok" } else { "degraded" },
            "database": database,
            "service": "omni-qms-api",
            "env": state.config().env.as_str(),
        })),
    )
        .into_response()
}

/// `POST /api/v1/auth/login`
pub async fn login_handler(State(state): State<AppState>, body: Bytes) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let company_name = req_str(&payload, "company_name")?;
    let email = req_str(&payload, "email")?;
    let password = req_str(&payload, "password")?;

    let outcome = login(&state, &company_name, &email, &password).await?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "token": outcome.token,
            "token_type": "opaque",
            "expires_at": outcome.expires_at.to_rfc3339(),
            "actor": actor_json(&outcome.actor),
            "tenant_id": outcome.actor.tenant_id,
        })),
    )
        .into_response())
}

/// `GET /api/v1/auth/me`
pub async fn me(ctx: ReqCtx) -> ApiResult<Response> {
    Ok(Json(json!({
        "actor": actor_json(ctx.actor()),
        "tenant_id": ctx.tenant_id(),
        "authenticated_via": ctx.auth.via,
        "session_id": ctx.auth.session_id,
    }))
    .into_response())
}

/// `GET /api/v1/contracts/objects/{name}`
pub async fn object_contract(_ctx: ReqCtx, Path(name): Path<String>) -> ApiResult<Response> {
    let contract = objects::contract(&name).ok_or_else(|| {
        ApiError::not_found(
            "OBJECT_CONTRACT_NOT_FOUND",
            format!("{name} is not one of the fourteen registered objects"),
        )
    })?;

    Ok(Json(json!({
        "name": contract.name,
        "version": contract.version,
        "description": contract.description,
        "workflow_status": contract.workflow_status.as_str(),
        "source_systems": contract.source_systems,
        "states": contract.states,
        "initial_state": contract.initial_state,
        "transitions": contract
            .transitions
            .iter()
            .map(|(from, to)| json!({"from": from, "to": to}))
            .collect::<Vec<_>>(),
        "required_fields": contract.required_fields,
        "traits": contract.traits,
        "schema": (contract.schema)(),
    }))
    .into_response())
}

fn document_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "doc_no": row.get::<String, _>("doc_no"),
        "title": row.get::<String, _>("title"),
        "version": row.get::<String, _>("version"),
        "status": row.get::<String, _>("status"),
        "category": row.get::<String, _>("category"),
        "content_hash": row.get::<String, _>("content_hash"),
        "applicable": row.get::<bool, _>("applicable"),
        "applicable_from": row.get::<Option<DateTime<Utc>>, _>("applicable_from"),
        "applicable_until": row.get::<Option<DateTime<Utc>>, _>("applicable_until"),
        "effective_at": row.get::<Option<DateTime<Utc>>, _>("effective_at"),
        "superseded_by": row.get::<Option<Uuid>, _>("superseded_by"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
        "updated_at": row.get::<DateTime<Utc>, _>("updated_at"),
    })
}

/// `GET /api/v1/documents`
pub async fn list_documents(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM controlled_documents WHERE tenant_id = $1 ORDER BY doc_no, version",
    )
    .bind(ctx.tenant_id())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(document_json).collect();
    Ok(Json(json!({ "items": items, "total": items.len() })).into_response())
}

/// `GET /api/v1/documents/{id}`
pub async fn document_detail(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = parse_uuid(&id, "id")?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = sqlx::query("SELECT * FROM controlled_documents WHERE tenant_id = $1 AND id = $2")
        .bind(ctx.tenant_id())
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?;
    tx.commit().await?;

    let row = row.ok_or_else(|| {
        ApiError::not_found(
            "DOCUMENT_NOT_FOUND",
            "the controlled document does not exist",
        )
    })?;
    Ok(Json(document_json(&row)).into_response())
}
