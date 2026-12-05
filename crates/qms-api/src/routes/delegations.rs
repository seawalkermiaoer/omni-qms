//! Act-As delegation (final plan section 4, permission contract).
//!
//! A delegation is a server-side grant from a human principal to an NHI agent.
//! It is referenced by id only, so it can never assert an identity. Only
//! bounded G2 record writing is delegable; G3 signing, protective actions and
//! source-system facts stay outside any delegation.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::auth::build_actor;
use crate::db::{append_audit, begin_tenant, AuditParams};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    denial_error, dry_run, field, json_response, opt_str, parse_body, parse_uuid, req_datetime,
    req_str, req_uuid, AuthorizeExt, LimitQuery, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::gate::{delegable, Action, Delegation, Denial, IdentityKind};

/// The header an agent uses to reference a server-side grant.
pub const DELEGATION_HEADER: &str = "x-act-as-delegation";

const SELECT_COLUMNS: &str = "d.id, d.tenant_id, d.delegator_actor_id, d.delegate_actor_id,
            d.actions, d.object_types, d.reason, d.created_at, d.expires_at, d.revoked_at,
            a.tenant_id AS delegator_tenant_id, a.kind AS delegator_kind,
            a.display_name AS delegator_display_name, a.max_gate AS delegator_max_gate,
            a.roles AS delegator_roles,
            a.allowed_source_systems AS delegator_source_systems";

const SELECT_ONE: &str = "SELECT d.id, d.tenant_id, d.delegator_actor_id, d.delegate_actor_id,
            d.actions, d.object_types, d.reason, d.created_at, d.expires_at, d.revoked_at,
            a.tenant_id AS delegator_tenant_id, a.kind AS delegator_kind,
            a.display_name AS delegator_display_name, a.max_gate AS delegator_max_gate,
            a.roles AS delegator_roles,
            a.allowed_source_systems AS delegator_source_systems
           FROM act_as_delegations d
           JOIN actors a ON a.id = d.delegator_actor_id AND a.tenant_id = d.tenant_id
          WHERE d.id = $1 AND d.tenant_id = $2";

async fn fetch_delegation_row(
    tx: &mut crate::db::Tx,
    tenant_id: Uuid,
    id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    Ok(sqlx::query(SELECT_ONE)
        .bind(id)
        .bind(tenant_id)
        .fetch_one(&mut **tx)
        .await?)
}

fn parse_action(raw: &str) -> Option<Action> {
    serde_json::from_value::<Action>(Value::String(raw.to_string())).ok()
}

fn delegation_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "delegator_actor_id": row.get::<Uuid, _>("delegator_actor_id"),
        "delegate_actor_id": row.get::<Uuid, _>("delegate_actor_id"),
        "actions": row.get::<Vec<String>, _>("actions"),
        "object_types": row.get::<Vec<String>, _>("object_types"),
        "reason": row.get::<String, _>("reason"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
        "expires_at": row.get::<DateTime<Utc>, _>("expires_at"),
        "revoked_at": row.get::<Option<DateTime<Utc>>, _>("revoked_at"),
    })
}

/// Loads one delegation with its delegator, inside the caller's tenant.
pub async fn load_delegation(
    pool: &PgPool,
    tenant_id: Uuid,
    id: Uuid,
) -> ApiResult<Option<Delegation>> {
    let mut tx = begin_tenant(pool, tenant_id).await?;
    let row = sqlx::query(SELECT_ONE)
        .bind(id)
        .bind(tenant_id)
        .fetch_optional(&mut *tx)
        .await?;
    tx.commit().await?;

    let Some(row) = row else {
        return Ok(None);
    };

    // An action that cannot be parsed can never match a request, so dropping it
    // can only ever narrow the grant.
    let actions: Vec<Action> = row
        .get::<Vec<String>, _>("actions")
        .iter()
        .filter_map(|name| parse_action(name))
        .collect();

    let delegator = build_actor(
        row.get("delegator_actor_id"),
        row.get("delegator_tenant_id"),
        &row.get::<String, _>("delegator_kind"),
        row.get("delegator_display_name"),
        &row.get::<String, _>("delegator_max_gate"),
        row.get("delegator_roles"),
        row.get("delegator_source_systems"),
    )?;

    Ok(Some(Delegation {
        id: row.get("id"),
        delegator,
        delegate_actor_id: row.get("delegate_actor_id"),
        actions,
        object_types: row.get("object_types"),
        expires_at: row.get("expires_at"),
        revoked: row.get::<Option<DateTime<Utc>>, _>("revoked_at").is_some(),
    }))
}

fn parse_actions(payload: &Value) -> ApiResult<Vec<Action>> {
    let raw = field(payload, "actions")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ApiError::unprocessable(
                "DELEGATION_SCOPE_REQUIRED",
                "`actions` is required and must be a non-empty array",
            )
        })?;
    if raw.is_empty() {
        return Err(ApiError::unprocessable(
            "DELEGATION_SCOPE_REQUIRED",
            "a delegation must name at least one action",
        ));
    }

    let mut actions: Vec<Action> = Vec::new();
    for item in raw {
        let name = item.as_str().ok_or_else(|| {
            ApiError::unprocessable("DELEGATION_ACTION_INVALID", "every action must be a string")
        })?;
        let action = parse_action(name).ok_or_else(|| {
            ApiError::unprocessable(
                "DELEGATION_ACTION_INVALID",
                format!("`{name}` is not a known action"),
            )
        })?;
        if !delegable(action) {
            return Err(ApiError::unprocessable(
                "DELEGATION_ACTION_NOT_DELEGABLE",
                format!("{} may never be delegated", action.as_str()),
            ));
        }
        if !actions.contains(&action) {
            actions.push(action);
        }
    }
    Ok(actions)
}

fn parse_object_types(payload: &Value) -> ApiResult<Vec<String>> {
    let raw = field(payload, "object_types")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            ApiError::unprocessable(
                "DELEGATION_SCOPE_REQUIRED",
                "`object_types` is required and must be a non-empty array",
            )
        })?;
    if raw.is_empty() {
        return Err(ApiError::unprocessable(
            "DELEGATION_SCOPE_REQUIRED",
            "a delegation must name at least one object type",
        ));
    }

    let mut object_types: Vec<String> = Vec::new();
    for item in raw {
        let name = item
            .as_str()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                ApiError::unprocessable(
                    "DELEGATION_OBJECT_TYPE_INVALID",
                    "every object type must be a non-empty string",
                )
            })?;
        if !object_types.iter().any(|value| value == name) {
            object_types.push(name.to_string());
        }
    }
    Ok(object_types)
}

/// A delegation is a grant from a human principal, so a source-system identity
/// may never issue or revoke one even though it holds G2 record writing.
fn require_human_principal(ctx: &ReqCtx) -> ApiResult<()> {
    if ctx.actor().kind == IdentityKind::Human {
        return Ok(());
    }
    Err(denial_error(&Denial::SystemNotPermitted {
        action: Action::WriteRecord,
    }))
}

/// `POST /api/v1/delegations`
pub async fn create_delegation(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;

    // Only a human principal that itself holds the action may grant it.
    ctx.authorize(&state, Action::WriteRecord, Some("ACT_AS_DELEGATION"), None)
        .await?;
    require_human_principal(&ctx)?;

    let delegate_actor_id = req_uuid(&payload, "delegate_actor_id")?;
    let actions = parse_actions(&payload)?;
    let object_types = parse_object_types(&payload)?;
    let expires_at = req_datetime(&payload, "expires_at")?;
    let reason = req_str(&payload, "reason")?;
    if reason.trim().is_empty() {
        return Err(ApiError::unprocessable(
            "DELEGATION_REASON_REQUIRED",
            "a delegation must state why it is granted",
        ));
    }
    if expires_at <= Utc::now() {
        return Err(ApiError::unprocessable(
            "DELEGATION_EXPIRY_IN_PAST",
            "a delegation must expire in the future",
        ));
    }

    let action_names: Vec<String> = actions.iter().map(|a| a.as_str().to_string()).collect();

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let delegate = sqlx::query("SELECT kind, active FROM actors WHERE id = $1 AND tenant_id = $2")
        .bind(delegate_actor_id)
        .bind(ctx.tenant_id())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "DELEGATION_DELEGATE_NOT_FOUND",
                "the delegate does not exist in this tenant",
            )
        })?;

    if delegate.get::<String, _>("kind") != "AGENT" {
        return Err(ApiError::unprocessable(
            "DELEGATION_DELEGATE_NOT_AGENT",
            "a delegation may only be granted to an agent identity",
        ));
    }
    if !delegate.get::<bool, _>("active") {
        return Err(ApiError::unprocessable(
            "DELEGATION_DELEGATE_INACTIVE",
            "the delegate is not active",
        ));
    }

    let id = Uuid::new_v4();
    let is_dry_run = dry_run(&payload);
    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "dry_run": true,
                "id": id,
                "tenant_id": ctx.tenant_id(),
                "delegator_actor_id": ctx.actor_id(),
                "delegate_actor_id": delegate_actor_id,
                "actions": action_names,
                "object_types": object_types,
                "reason": reason,
                "expires_at": expires_at,
                "revoked_at": Value::Null,
            }),
        ));
    }

    sqlx::query(
        "INSERT INTO act_as_delegations
            (id, tenant_id, delegator_actor_id, delegate_actor_id, actions, object_types, reason, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(ctx.tenant_id())
    .bind(ctx.actor_id())
    .bind(delegate_actor_id)
    .bind(&action_names)
    .bind(&object_types)
    .bind(&reason)
    .bind(expires_at)
    .execute(&mut *tx)
    .await
    .map_err(|error| {
        if let sqlx::Error::Database(ref db) = error {
            if db.constraint() == Some("act_as_delegations_check") {
                return ApiError::unprocessable(
                    "DELEGATION_INVALID",
                    "the delegation does not satisfy the grant constraints",
                );
            }
        }
        ApiError::from(error)
    })?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "DELEGATION_CREATED",
            "SECURITY",
            json!({
                "delegate_actor_id": delegate_actor_id.to_string(),
                "actions": action_names,
                "object_types": object_types,
                "expires_at": expires_at.to_rfc3339(),
                "reason": reason,
            }),
        )
        .object("ACT_AS_DELEGATION", id)
        .request(ctx.request_id),
    )
    .await?;

    let rendered = delegation_json(&fetch_delegation_row(&mut tx, ctx.tenant_id(), id).await?);
    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `GET /api/v1/delegations?limit=N`
pub async fn list_delegations(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Response> {
    let limit = query.resolved(100, 1000);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(&format!(
        "SELECT {SELECT_COLUMNS}
           FROM act_as_delegations d
           JOIN actors a ON a.id = d.delegator_actor_id AND a.tenant_id = d.tenant_id
          WHERE d.tenant_id = $1
          ORDER BY d.created_at DESC
          LIMIT $2"
    ))
    .bind(ctx.tenant_id())
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(delegation_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `POST /api/v1/delegations/{id}/revoke`
pub async fn revoke_delegation(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let delegation_id = parse_uuid(&id, "id")?;

    ctx.authorize(
        &state,
        Action::WriteRecord,
        Some("ACT_AS_DELEGATION"),
        Some(delegation_id),
    )
    .await?;
    require_human_principal(&ctx)?;

    let reason = opt_str(&payload, "reason").unwrap_or_else(|| "revoked".to_string());

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let current =
        sqlx::query("SELECT revoked_at FROM act_as_delegations WHERE id = $1 AND tenant_id = $2")
            .bind(delegation_id)
            .bind(ctx.tenant_id())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                ApiError::not_found(
                    "DELEGATION_NOT_FOUND",
                    "the delegation does not exist in this tenant",
                )
            })?;

    if current
        .get::<Option<DateTime<Utc>>, _>("revoked_at")
        .is_some()
    {
        return Err(ApiError::conflict(
            "DELEGATION_ALREADY_REVOKED",
            "the delegation has already been revoked",
        ));
    }

    sqlx::query(
        "UPDATE act_as_delegations
            SET revoked_at = now()
          WHERE id = $1 AND tenant_id = $2",
    )
    .bind(delegation_id)
    .bind(ctx.tenant_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "DELEGATION_REVOKED",
            "SECURITY",
            json!({ "reason": reason }),
        )
        .object("ACT_AS_DELEGATION", delegation_id)
        .request(ctx.request_id),
    )
    .await?;

    let rendered =
        delegation_json(&fetch_delegation_row(&mut tx, ctx.tenant_id(), delegation_id).await?);
    tx.commit().await?;
    Ok(json_response(StatusCode::OK, rendered))
}
