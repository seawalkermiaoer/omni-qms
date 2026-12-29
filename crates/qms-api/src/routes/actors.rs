//! Final plan section 5 and gate 4: an actor's site scope is tenant
//! configuration. Only a human authority that itself covers the whole tenant
//! may change it, a caller may never widen its own scope, and every change is
//! recorded on the audit chain.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{json, Value};
use sqlx::Row;

use crate::db::{append_audit, begin_tenant, AuditParams};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    dry_run, json_response, parse_body, parse_uuid, req_str, security_audit, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::gate::IdentityKind;

/// The roles that may configure site scope inside a tenant.
const SCOPE_ADMIN_ROLES: [&str; 2] = ["QUALITY_DIRECTOR", "TENANT_ADMIN"];

fn requested_scope(payload: &Value) -> ApiResult<Vec<String>> {
    let raw = payload
        .get("site_scope")
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::validation("`site_scope` is required and must be an array"))?;
    let mut scope: Vec<String> = Vec::with_capacity(raw.len());
    for entry in raw {
        let site = entry
            .as_str()
            .ok_or_else(|| ApiError::validation("`site_scope` must contain only strings"))?
            .trim();
        if site.is_empty() || site.contains(',') {
            return Err(ApiError::validation(
                "`site_scope` must not contain an empty site or commas",
            ));
        }
        if !scope.iter().any(|existing| existing == site) {
            scope.push(site.to_string());
        }
    }
    Ok(scope)
}

/// `POST /api/v1/actors/{id}/site-scope`
pub async fn set_site_scope(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let actor_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;
    let reason = req_str(&payload, "reason")?;
    if reason.trim().is_empty() {
        return Err(ApiError::validation("`reason` must not be empty"));
    }
    let scope = requested_scope(&payload)?;

    let refusal = if ctx.actor().kind != IdentityKind::Human {
        Some((
            "SITE_SCOPE_HUMAN_ONLY",
            "only a human identity may configure a site scope",
        ))
    } else if !ctx
        .actor()
        .roles
        .iter()
        .any(|role| SCOPE_ADMIN_ROLES.contains(&role.as_str()))
    {
        Some((
            "SITE_SCOPE_ADMIN_ONLY",
            "only the tenant quality authority may configure a site scope",
        ))
    } else if !ctx.auth.site_scope.is_empty() {
        Some((
            "SITE_SCOPE_CALLER_SCOPED",
            "a site scoped actor may not configure site scope",
        ))
    } else if actor_id == ctx.actor_id() {
        Some((
            "SITE_SCOPE_SELF_CHANGE_REFUSED",
            "an actor may not change its own site scope",
        ))
    } else {
        None
    };

    if let Some((code, message)) = refusal {
        security_audit(
            &state,
            &ctx,
            "SECURITY_SITE_SCOPE_REJECTED",
            Some("ACTOR"),
            Some(actor_id),
            json!({ "code": code, "requested_scope": scope }),
        )
        .await;
        return Err(ApiError::forbidden(code, message));
    }

    if dry_run(&payload) {
        return Ok(json_response(
            StatusCode::OK,
            json!({ "actor_id": actor_id, "site_scope": scope, "dry_run": true }),
        ));
    }

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let previous: Vec<String> =
        sqlx::query("SELECT site_scope FROM actors WHERE id = $1 AND tenant_id = $2 FOR UPDATE")
            .bind(actor_id)
            .bind(ctx.tenant_id())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                ApiError::not_found("ACTOR_NOT_FOUND", "the actor does not exist in this tenant")
            })?
            .get("site_scope");

    sqlx::query("UPDATE actors SET site_scope = $1 WHERE id = $2 AND tenant_id = $3")
        .bind(&scope)
        .bind(actor_id)
        .bind(ctx.tenant_id())
        .execute(&mut *tx)
        .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ACTOR_SITE_SCOPE_SET",
            "SECURITY",
            json!({
                "previous_scope": previous,
                "site_scope": scope,
                "reason": reason,
            }),
        )
        .object("ACTOR", actor_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({ "actor_id": actor_id, "site_scope": scope, "reason": reason }),
    ))
}
