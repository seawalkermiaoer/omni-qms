//! Platform endpoints: health, standalone bootstrap, authentication, signing
//! password management, the object contract registry and controlled documents.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::auth::{
    actor_json, credential_flags, login_resolving_company, logout, set_signing_password,
};
use crate::db::begin_tenant;
use crate::error::{ApiError, ApiResult};
use crate::routes::admin::is_tenant_admin;
use crate::routes::{opt_str, parse_body, parse_uuid, req_str, ReqCtx};
use crate::sso::SsoProviderKind;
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

/// `GET /api/v1/platform/bootstrap`
///
/// Public pre-login metadata for standalone deployments: whether the instance
/// is single-tenant, its enterprise branding, and the enabled SSO buttons.
pub async fn bootstrap_handler(State(state): State<AppState>) -> ApiResult<Response> {
    let row = sqlx::query("SELECT * FROM qms_platform_bootstrap($1)")
        .bind(state.config().default_tenant_id)
        .fetch_one(state.pool())
        .await?;

    let single_tenant: bool = row.get("single_tenant");
    let tenant_id: Option<Uuid> = row.get("tenant_id");
    let company_name: Option<String> = row.get("company_name");
    let display_name: Option<String> = row.get("display_name");
    let short_name: Option<String> = row.get("short_name");
    let subtitle: Option<String> = row.get("subtitle");
    let logo_badge: Option<String> = row.get("logo_badge");
    let raw_providers: Value = row.get("sso_providers");

    let sso_providers: Vec<Value> = raw_providers
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(|item| {
                    let provider_str = item.get("provider").and_then(Value::as_str)?;
                    let kind = SsoProviderKind::parse(provider_str)?;
                    let label = item
                        .get("display_name")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| kind.default_display_name());
                    Some(json!({
                        "provider": kind.as_db_str(),
                        "display_name": label,
                        "authorize_url": format!("/api/v1/auth/sso/{}/authorize", kind.as_path_slug()),
                    }))
                })
                .collect()
        })
        .unwrap_or_default();

    Ok(Json(json!({
        "single_tenant": single_tenant,
        "tenant_id": tenant_id,
        "company_name": company_name,
        "branding": {
            "display_name": display_name,
            "short_name": short_name,
            "subtitle": subtitle,
            "logo_badge": logo_badge,
        },
        "sso_providers": sso_providers,
        "password_login_enabled": true,
    }))
    .into_response())
}

/// `POST /api/v1/auth/login`
pub async fn login_handler(State(state): State<AppState>, body: Bytes) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let company_name = match payload.get("company_name") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => {
            return Err(ApiError::validation(
                "`company_name` is required and must be a string",
            ));
        }
    };
    let email = req_str(&payload, "email")?;
    let password = req_str(&payload, "password")?;

    let outcome = login_resolving_company(&state, company_name, &email, &password).await?;

    Ok((
        StatusCode::OK,
        Json(json!({
            "token": outcome.token,
            "token_type": "opaque",
            "expires_at": outcome.expires_at.to_rfc3339(),
            "actor": actor_json(&outcome.actor),
            "tenant_id": outcome.actor.tenant_id,
            "auth_method": outcome.auth_method,
            "site_scope": outcome.site_scope,
            "email": outcome.email,
            "has_signing_password": outcome.has_signing_password,
            "has_login_password": outcome.has_login_password,
        })),
    )
        .into_response())
}

/// `POST /api/v1/auth/logout`
pub async fn logout_handler(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    logout(&state, &ctx.auth, ctx.request_id).await?;
    Ok((StatusCode::OK, Json(json!({ "revoked": true }))).into_response())
}

/// `GET /api/v1/auth/me`
pub async fn me(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    let (has_signing_password, has_login_password) =
        credential_flags(&state, ctx.tenant_id(), ctx.actor_id()).await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let company_name: Option<String> = sqlx::query_scalar("SELECT name FROM tenants WHERE id = $1")
        .bind(ctx.tenant_id())
        .fetch_optional(&mut *tx)
        .await?;
    let branding_row = sqlx::query(
        "SELECT display_name, short_name, subtitle, logo_badge
           FROM tenant_branding
          WHERE tenant_id = $1",
    )
    .bind(ctx.tenant_id())
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    let branding = match branding_row {
        Some(row) => json!({
            "display_name": row.get::<Option<String>, _>("display_name"),
            "short_name": row.get::<Option<String>, _>("short_name"),
            "subtitle": row.get::<Option<String>, _>("subtitle"),
            "logo_badge": row.get::<Option<String>, _>("logo_badge"),
        }),
        None => json!({
            "display_name": Value::Null,
            "short_name": Value::Null,
            "subtitle": Value::Null,
            "logo_badge": Value::Null,
        }),
    };

    Ok(Json(json!({
        "actor": actor_json(ctx.actor()),
        "tenant_id": ctx.tenant_id(),
        "authenticated_via": ctx.auth.via,
        "auth_method": ctx.auth.auth_method,
        "session_id": ctx.auth.session_id,
        "site_scope": ctx.auth.site_scope,
        "email": ctx.auth.email,
        "has_signing_password": has_signing_password,
        "has_login_password": has_login_password,
        "is_tenant_admin": is_tenant_admin(&ctx),
        "company_name": company_name,
        "branding": branding,
    }))
    .into_response())
}

/// `PUT /api/v1/auth/signing-password`
pub async fn set_signing_password_handler(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let current_signing = opt_str(&payload, "current_signing_password");
    let current_password = opt_str(&payload, "current_password");
    let new_pw = req_str(&payload, "new_signing_password")?;
    set_signing_password(
        &state,
        &ctx.auth,
        ctx.request_id,
        &new_pw,
        current_signing.as_deref(),
        current_password.as_deref(),
    )
    .await?;
    Ok((
        StatusCode::OK,
        Json(json!({ "has_signing_password": true })),
    )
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
