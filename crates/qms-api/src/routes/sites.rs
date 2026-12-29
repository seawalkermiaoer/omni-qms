//! First-class multi-factory `sites` master table routes.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams};
use crate::error::{ApiError, ApiResult};
use crate::routes::admin::require_tenant_admin;
use crate::routes::{json_response, opt_str, parse_body, parse_uuid, req_str, ReqCtx};
use crate::state::AppState;

/// Validates a factory/site code: 1..=64 ASCII alphanumerics, underscore or hyphen
/// (commas are forbidden because `qms_site_allowed` splits `app.allowed_sites` on `,`).
pub fn validate_site_code(raw: &str) -> ApiResult<String> {
    let code = raw.trim();
    if code.is_empty()
        || code.len() > 64
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
    {
        return Err(ApiError::validation(
            "`code` must be 1-64 characters using only A-Z, a-z, 0-9, `_`, or `-`",
        ));
    }
    Ok(code.to_string())
}

fn site_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "code": row.get::<String, _>("code"),
        "name": row.get::<String, _>("name"),
        "short_name": row.get::<Option<String>, _>("short_name"),
        "status": row.get::<String, _>("status"),
        "metadata": row.get::<Value, _>("metadata"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
        "updated_at": row.get::<DateTime<Utc>, _>("updated_at"),
    })
}

/// `GET /api/v1/sites` — active sites visible to the authenticated user's `site_scope`.
pub async fn list_visible_sites(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = if ctx.auth.site_scope.is_empty() {
        sqlx::query(
            "SELECT * FROM sites
              WHERE tenant_id = $1 AND status = 'ACTIVE'
              ORDER BY code ASC",
        )
        .bind(ctx.tenant_id())
        .fetch_all(&mut *tx)
        .await?
    } else {
        sqlx::query(
            "SELECT * FROM sites
              WHERE tenant_id = $1 AND status = 'ACTIVE' AND code = ANY($2)
              ORDER BY code ASC",
        )
        .bind(ctx.tenant_id())
        .bind(&ctx.auth.site_scope)
        .fetch_all(&mut *tx)
        .await?
    };
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(site_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({
            "items": items,
            "total": items.len(),
            "all_sites_allowed": ctx.auth.site_scope.is_empty(),
            "site_scope": ctx.auth.site_scope,
        }),
    ))
}

/// `GET /api/v1/admin/sites` — all sites (active and inactive) for tenant admins.
pub async fn list_admin_sites(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "SITE").await?;
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows =
        sqlx::query("SELECT * FROM sites WHERE tenant_id = $1 ORDER BY status ASC, code ASC")
            .bind(ctx.tenant_id())
            .fetch_all(&mut *tx)
            .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(site_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `POST /api/v1/admin/sites`
pub async fn create_site(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "SITE").await?;
    let payload = parse_body(&body)?;
    let code = validate_site_code(&req_str(&payload, "code")?)?;
    let name = req_str(&payload, "name")?;
    let name = name.trim();
    if name.is_empty() || name.len() > 256 {
        return Err(ApiError::validation("`name` must be 1-256 characters"));
    }
    let short_name = opt_str(&payload, "short_name")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let metadata = payload
        .get("metadata")
        .cloned()
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));

    let id = Uuid::new_v4();
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let inserted = sqlx::query(
        "INSERT INTO sites (id, tenant_id, code, name, short_name, status, metadata)
         VALUES ($1, $2, $3, $4, $5, 'ACTIVE', $6)
         RETURNING *",
    )
    .bind(id)
    .bind(ctx.tenant_id())
    .bind(&code)
    .bind(name)
    .bind(&short_name)
    .bind(&metadata)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| {
        if err
            .as_database_error()
            .is_some_and(|e| e.is_unique_violation())
        {
            ApiError::conflict(
                "SITE_CODE_EXISTS",
                format!("site code `{code}` already exists in this tenant"),
            )
        } else {
            ApiError::from(err)
        }
    })?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SITE_CREATED",
            "SECURITY",
            json!({ "code": code, "name": name, "short_name": short_name }),
        )
        .object("SITE", id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, site_json(&inserted)))
}

/// `PATCH /api/v1/admin/sites/{id}`
pub async fn update_site(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "SITE").await?;
    let site_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let existing = sqlx::query("SELECT * FROM sites WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
        .bind(ctx.tenant_id())
        .bind(site_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| ApiError::not_found("SITE_NOT_FOUND", "the site does not exist"))?;

    let mut name: String = existing.get("name");
    let mut short_name: Option<String> = existing.get("short_name");
    let mut status: String = existing.get("status");
    let mut metadata: Value = existing.get("metadata");

    if let Some(next_name) = opt_str(&payload, "name") {
        let trimmed = next_name.trim();
        if trimmed.is_empty() || trimmed.len() > 256 {
            return Err(ApiError::validation("`name` must be 1-256 characters"));
        }
        name = trimmed.to_string();
    }
    if payload.get("short_name").is_some() {
        short_name = opt_str(&payload, "short_name")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
    if let Some(next_status) = opt_str(&payload, "status") {
        let upper = next_status.trim().to_ascii_uppercase();
        if !matches!(upper.as_str(), "ACTIVE" | "INACTIVE") {
            return Err(ApiError::validation("`status` must be ACTIVE or INACTIVE"));
        }
        status = upper;
    }
    if let Some(next_meta) = payload.get("metadata") {
        if !next_meta.is_object() {
            return Err(ApiError::validation("`metadata` must be a JSON object"));
        }
        metadata = next_meta.clone();
    }

    let updated = sqlx::query(
        "UPDATE sites
            SET name = $3, short_name = $4, status = $5, metadata = $6, updated_at = now()
          WHERE tenant_id = $1 AND id = $2
          RETURNING *",
    )
    .bind(ctx.tenant_id())
    .bind(site_id)
    .bind(&name)
    .bind(&short_name)
    .bind(&status)
    .bind(&metadata)
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SITE_UPDATED",
            "SECURITY",
            json!({
                "code": updated.get::<String, _>("code"),
                "name": name,
                "short_name": short_name,
                "status": status,
            }),
        )
        .object("SITE", site_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::OK, site_json(&updated)))
}
