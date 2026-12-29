//! Web Admin Console endpoints: enterprise branding, SSO providers, and
//! pre-provisioned user / factory-scope / external identity administration.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::auth::hash_password_random;
use crate::crypto::sso_secret_aad;
use crate::db::{append_audit, begin_tenant, AuditParams};
use crate::error::{ApiError, ApiResult};
use crate::routes::sites::validate_site_code;
use crate::routes::{
    json_response, opt_bool, opt_str, parse_body, parse_uuid, req_str, security_audit, ReqCtx,
};
use crate::sso::{callback_url, SsoProviderKind};
use crate::state::AppState;
use qms_kernel::gate::{Gate, IdentityKind};

/// Checks whether the caller is an unscoped tenant administrator (`TENANT_ADMIN`
/// or `QUALITY_DIRECTOR`).
pub fn is_tenant_admin(ctx: &ReqCtx) -> bool {
    ctx.actor().kind == IdentityKind::Human
        && ctx.auth.site_scope.is_empty()
        && ctx
            .actor()
            .roles
            .iter()
            .any(|role| role == "TENANT_ADMIN" || role == "QUALITY_DIRECTOR")
}

pub async fn require_tenant_admin(state: &AppState, ctx: &ReqCtx, target: &str) -> ApiResult<()> {
    if is_tenant_admin(ctx) {
        return Ok(());
    }
    let code = if ctx.actor().kind != IdentityKind::Human {
        "ADMIN_HUMAN_ONLY"
    } else if !ctx.auth.site_scope.is_empty() {
        "ADMIN_UNSCOPED_REQUIRED"
    } else {
        "ADMIN_ROLE_REQUIRED"
    };
    security_audit(
        state,
        ctx,
        "SECURITY_ADMIN_REJECTED",
        Some(target),
        None,
        json!({ "code": code, "target": target }),
    )
    .await;
    Err(ApiError::forbidden(
        code,
        "only an unscoped TENANT_ADMIN or QUALITY_DIRECTOR may perform this action",
    ))
}

fn trim_opt(payload: &Value, key: &str, max_len: usize) -> ApiResult<Option<String>> {
    match payload.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else if trimmed.chars().count() > max_len || trimmed.chars().any(char::is_control) {
                Err(ApiError::validation(format!(
                    "`{key}` must be at most {max_len} printable characters"
                )))
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
        _ => Err(ApiError::validation(format!("`{key}` must be a string"))),
    }
}

fn parse_email(raw: &str) -> ApiResult<String> {
    let trimmed = raw.trim();
    let Some((local, domain)) = trimmed.split_once('@') else {
        return Err(ApiError::validation(
            "`email` must be a valid email address",
        ));
    };
    if local.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || trimmed.len() > 320
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(ApiError::validation(
            "`email` must be a valid email address",
        ));
    }
    Ok(trimmed.to_lowercase())
}

fn parse_string_array(payload: &Value, key: &str) -> ApiResult<Vec<String>> {
    let arr = payload
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| ApiError::validation(format!("`{key}` must be an array of strings")))?;
    let mut out = Vec::with_capacity(arr.len());
    for entry in arr {
        let s = entry
            .as_str()
            .ok_or_else(|| ApiError::validation(format!("`{key}` must contain only strings")))?
            .trim();
        if s.is_empty() || s.contains(',') || s.chars().any(char::is_control) {
            return Err(ApiError::validation(format!(
                "`{key}` contains an invalid entry"
            )));
        }
        if !out.iter().any(|existing| existing == s) {
            out.push(s.to_string());
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ branding

/// `GET /api/v1/admin/branding`
pub async fn get_branding(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "TENANT_BRANDING").await?;
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let tenant_name: String = sqlx::query_scalar("SELECT name FROM tenants WHERE id = $1")
        .bind(ctx.tenant_id())
        .fetch_one(&mut *tx)
        .await?;
    let row = sqlx::query("SELECT * FROM tenant_branding WHERE tenant_id = $1")
        .bind(ctx.tenant_id())
        .fetch_optional(&mut *tx)
        .await?;
    tx.commit().await?;

    let body = match row {
        Some(row) => json!({
            "tenant_id": ctx.tenant_id(),
            "company_name": tenant_name,
            "display_name": row.get::<Option<String>, _>("display_name"),
            "short_name": row.get::<Option<String>, _>("short_name"),
            "subtitle": row.get::<Option<String>, _>("subtitle"),
            "logo_badge": row.get::<Option<String>, _>("logo_badge"),
            "updated_at": row.get::<DateTime<Utc>, _>("updated_at"),
        }),
        None => json!({
            "tenant_id": ctx.tenant_id(),
            "company_name": tenant_name,
            "display_name": Value::Null,
            "short_name": Value::Null,
            "subtitle": Value::Null,
            "logo_badge": Value::Null,
            "updated_at": Value::Null,
        }),
    };
    Ok(json_response(StatusCode::OK, body))
}

/// `PUT /api/v1/admin/branding`
pub async fn update_branding(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "TENANT_BRANDING").await?;
    let payload = parse_body(&body)?;
    let display_name = trim_opt(&payload, "display_name", 120)?;
    let short_name = trim_opt(&payload, "short_name", 48)?;
    let subtitle = trim_opt(&payload, "subtitle", 160)?;
    let logo_badge = trim_opt(&payload, "logo_badge", 16)?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let tenant_name: String = sqlx::query_scalar("SELECT name FROM tenants WHERE id = $1")
        .bind(ctx.tenant_id())
        .fetch_one(&mut *tx)
        .await?;
    let row = sqlx::query(
        "INSERT INTO tenant_branding
            (tenant_id, display_name, short_name, subtitle, logo_badge, updated_at, updated_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, now(), $6)
         ON CONFLICT (tenant_id) DO UPDATE
            SET display_name = EXCLUDED.display_name,
                short_name = EXCLUDED.short_name,
                subtitle = EXCLUDED.subtitle,
                logo_badge = EXCLUDED.logo_badge,
                updated_at = now(),
                updated_by_actor_id = EXCLUDED.updated_by_actor_id
         RETURNING *",
    )
    .bind(ctx.tenant_id())
    .bind(&display_name)
    .bind(&short_name)
    .bind(&subtitle)
    .bind(&logo_badge)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "TENANT_BRANDING_UPDATED",
            "SECURITY",
            json!({
                "display_name": display_name,
                "short_name": short_name,
                "subtitle": subtitle,
                "logo_badge": logo_badge,
            }),
        )
        .object("TENANT_BRANDING", ctx.tenant_id())
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(
        StatusCode::OK,
        json!({
            "tenant_id": ctx.tenant_id(),
            "company_name": tenant_name,
            "display_name": row.get::<Option<String>, _>("display_name"),
            "short_name": row.get::<Option<String>, _>("short_name"),
            "subtitle": row.get::<Option<String>, _>("subtitle"),
            "logo_badge": row.get::<Option<String>, _>("logo_badge"),
            "updated_at": row.get::<DateTime<Utc>, _>("updated_at"),
        }),
    ))
}

// ------------------------------------------------------------- sso providers

/// `GET /api/v1/admin/sso/providers`
pub async fn list_sso_providers(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "SSO_PROVIDER").await?;
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT id, provider, enabled, display_name, client_id,
                (octet_length(client_secret_enc) > 0) AS has_secret,
                corp_id, agent_id, extra_config, updated_at
           FROM sso_providers
          WHERE tenant_id = $1",
    )
    .bind(ctx.tenant_id())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let all_kinds = [
        SsoProviderKind::DingTalk,
        SsoProviderKind::Feishu,
        SsoProviderKind::WeCom,
    ];
    let public_base = &state.config().public_base_url;
    let items: Vec<Value> = all_kinds
        .iter()
        .map(|kind| {
            let db_name = kind.as_db_str();
            let cb = callback_url(public_base, *kind);
            if let Some(row) = rows
                .iter()
                .find(|r| r.get::<String, _>("provider") == db_name)
            {
                json!({
                    "id": row.get::<Uuid, _>("id"),
                    "provider": db_name,
                    "configured": true,
                    "enabled": row.get::<bool, _>("enabled"),
                    "display_name": row.get::<Option<String>, _>("display_name")
                        .unwrap_or_else(|| kind.default_display_name().to_string()),
                    "client_id": row.get::<String, _>("client_id"),
                    "has_secret": row.get::<bool, _>("has_secret"),
                    "corp_id": row.get::<Option<String>, _>("corp_id"),
                    "agent_id": row.get::<Option<String>, _>("agent_id"),
                    "extra_config": row.get::<Value, _>("extra_config"),
                    "callback_url": cb,
                    "updated_at": row.get::<DateTime<Utc>, _>("updated_at"),
                })
            } else {
                json!({
                    "id": Value::Null,
                    "provider": db_name,
                    "configured": false,
                    "enabled": false,
                    "display_name": kind.default_display_name(),
                    "client_id": "",
                    "has_secret": false,
                    "corp_id": Value::Null,
                    "agent_id": Value::Null,
                    "extra_config": json!({}),
                    "callback_url": cb,
                    "updated_at": Value::Null,
                })
            }
        })
        .collect();

    Ok(json_response(
        StatusCode::OK,
        json!({
            "items": items,
            "encryption_ready": state.secret_cipher().is_some(),
        }),
    ))
}

/// `PUT /api/v1/admin/sso/providers/{provider}`
pub async fn upsert_sso_provider(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(provider_raw): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "SSO_PROVIDER").await?;
    let kind = SsoProviderKind::parse(&provider_raw).ok_or_else(|| {
        ApiError::validation("`provider` must be one of DINGTALK, FEISHU, or WECOM")
    })?;
    let provider = kind.as_db_str();
    let payload = parse_body(&body)?;

    let enabled = opt_bool(&payload, "enabled").unwrap_or(false);
    let display_name = trim_opt(&payload, "display_name", 64)?
        .unwrap_or_else(|| kind.default_display_name().to_string());
    let client_id = req_str(&payload, "client_id")?;
    let client_id = client_id.trim();
    if client_id.is_empty() || client_id.len() > 256 {
        return Err(ApiError::validation("`client_id` must be 1-256 characters"));
    }
    let corp_id = trim_opt(&payload, "corp_id", 256)?;
    let agent_id = trim_opt(&payload, "agent_id", 128)?;
    if kind == SsoProviderKind::WeCom && enabled && agent_id.is_none() {
        return Err(ApiError::validation(
            "WeCom SSO requires `agent_id` when enabled",
        ));
    }
    let extra_config = match payload.get("extra_config") {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        _ => return Err(ApiError::validation("`extra_config` must be a JSON object")),
    };
    crate::sso::validate_provider_extra(kind, &extra_config)?;
    let incoming_secret = opt_str(&payload, "client_secret")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let existing = sqlx::query(
        "SELECT id, client_secret_enc, client_secret_nonce
           FROM sso_providers
          WHERE tenant_id = $1 AND provider = $2
          FOR UPDATE",
    )
    .bind(ctx.tenant_id())
    .bind(provider)
    .fetch_optional(&mut *tx)
    .await?;

    let (secret_enc, secret_nonce) = if let Some(ref plaintext) = incoming_secret {
        let cipher = state.require_secret_cipher()?;
        let aad = sso_secret_aad(ctx.tenant_id(), provider);
        cipher.encrypt(&aad, plaintext.as_bytes())?
    } else if let Some(ref row) = existing {
        (
            row.get::<Vec<u8>, _>("client_secret_enc"),
            row.get::<Vec<u8>, _>("client_secret_nonce"),
        )
    } else {
        return Err(ApiError::validation(
            "`client_secret` is required when configuring an SSO provider for the first time",
        ));
    };

    let row_id = existing
        .as_ref()
        .map(|r| r.get::<Uuid, _>("id"))
        .unwrap_or_else(Uuid::new_v4);

    let saved = sqlx::query(
        "INSERT INTO sso_providers
            (id, tenant_id, provider, enabled, display_name, client_id,
             client_secret_enc, client_secret_nonce, corp_id, agent_id, extra_config,
             updated_at, updated_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now(), $12)
         ON CONFLICT (tenant_id, provider) DO UPDATE
            SET enabled = EXCLUDED.enabled,
                display_name = EXCLUDED.display_name,
                client_id = EXCLUDED.client_id,
                client_secret_enc = EXCLUDED.client_secret_enc,
                client_secret_nonce = EXCLUDED.client_secret_nonce,
                corp_id = EXCLUDED.corp_id,
                agent_id = EXCLUDED.agent_id,
                extra_config = EXCLUDED.extra_config,
                updated_at = now(),
                updated_by_actor_id = EXCLUDED.updated_by_actor_id
         RETURNING id, provider, enabled, display_name, client_id, corp_id, agent_id, extra_config, updated_at",
    )
    .bind(row_id)
    .bind(ctx.tenant_id())
    .bind(provider)
    .bind(enabled)
    .bind(&display_name)
    .bind(client_id)
    .bind(&secret_enc)
    .bind(&secret_nonce)
    .bind(&corp_id)
    .bind(&agent_id)
    .bind(&extra_config)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SSO_PROVIDER_UPDATED",
            "SECURITY",
            json!({
                "provider": provider,
                "enabled": enabled,
                "display_name": display_name,
                "client_id": client_id,
                "secret_rotated": incoming_secret.is_some(),
                "corp_id": corp_id,
                "agent_id": agent_id,
            }),
        )
        .object("SSO_PROVIDER", row_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(
        StatusCode::OK,
        json!({
            "id": saved.get::<Uuid, _>("id"),
            "provider": saved.get::<String, _>("provider"),
            "configured": true,
            "enabled": saved.get::<bool, _>("enabled"),
            "display_name": saved.get::<Option<String>, _>("display_name"),
            "client_id": saved.get::<String, _>("client_id"),
            "has_secret": true,
            "corp_id": saved.get::<Option<String>, _>("corp_id"),
            "agent_id": saved.get::<Option<String>, _>("agent_id"),
            "extra_config": saved.get::<Value, _>("extra_config"),
            "callback_url": callback_url(&state.config().public_base_url, kind),
            "updated_at": saved.get::<DateTime<Utc>, _>("updated_at"),
        }),
    ))
}

// ------------------------------------------------ actors & external bindings

/// `GET /api/v1/admin/actors`
pub async fn list_admin_actors(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "ACTOR").await?;
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let actor_rows = sqlx::query(
        "SELECT a.id, a.kind, a.display_name, a.email, a.max_gate, a.roles,
                a.allowed_source_systems, a.site_scope, a.active, a.created_at,
                (c.password_hash IS NOT NULL) AS has_login_password,
                (c.signing_password_hash IS NOT NULL) AS has_signing_password
           FROM actors a
           LEFT JOIN auth_credentials c ON c.actor_id = a.id AND c.tenant_id = a.tenant_id
          WHERE a.tenant_id = $1
          ORDER BY a.active DESC, a.kind ASC, a.display_name ASC",
    )
    .bind(ctx.tenant_id())
    .fetch_all(&mut *tx)
    .await?;

    let ext_rows = sqlx::query(
        "SELECT actor_id, provider, external_subject, external_union_id, external_email, bound_by, bound_at
           FROM actor_external_identities
          WHERE tenant_id = $1
          ORDER BY provider ASC",
    )
    .bind(ctx.tenant_id())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = actor_rows
        .iter()
        .map(|row| {
            let aid: Uuid = row.get("id");
            let bindings: Vec<Value> = ext_rows
                .iter()
                .filter(|e| e.get::<Uuid, _>("actor_id") == aid)
                .map(|e| {
                    json!({
                        "provider": e.get::<String, _>("provider"),
                        "external_subject": e.get::<String, _>("external_subject"),
                        "external_union_id": e.get::<Option<String>, _>("external_union_id"),
                        "external_email": e.get::<Option<String>, _>("external_email"),
                        "bound_by": e.get::<String, _>("bound_by"),
                        "bound_at": e.get::<DateTime<Utc>, _>("bound_at"),
                    })
                })
                .collect();
            json!({
                "id": aid,
                "kind": row.get::<String, _>("kind"),
                "display_name": row.get::<String, _>("display_name"),
                "email": row.get::<Option<String>, _>("email"),
                "max_gate": row.get::<String, _>("max_gate"),
                "roles": row.get::<Vec<String>, _>("roles"),
                "allowed_source_systems": row.get::<Vec<String>, _>("allowed_source_systems"),
                "site_scope": row.get::<Vec<String>, _>("site_scope"),
                "active": row.get::<bool, _>("active"),
                "has_login_password": row.get::<bool, _>("has_login_password"),
                "has_signing_password": row.get::<bool, _>("has_signing_password"),
                "external_identities": bindings,
                "created_at": row.get::<DateTime<Utc>, _>("created_at"),
            })
        })
        .collect();

    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `POST /api/v1/admin/actors` — pre-provisions a human actor (local password or SSO-only).
pub async fn create_admin_actor(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "ACTOR").await?;
    let payload = parse_body(&body)?;
    let display_name = req_str(&payload, "display_name")?;
    let display_name = display_name.trim();
    if display_name.is_empty() || display_name.len() > 256 {
        return Err(ApiError::validation(
            "`display_name` must be 1-256 characters",
        ));
    }
    let email = parse_email(&req_str(&payload, "email")?)?;
    let max_gate_raw = opt_str(&payload, "max_gate").unwrap_or_else(|| "G2".to_string());
    let gate = Gate::parse(&max_gate_raw)
        .ok_or_else(|| ApiError::validation("`max_gate` must be G0, G1, G2 or G3"))?;
    let roles = if payload.get("roles").is_some() {
        parse_string_array(&payload, "roles")?
    } else {
        vec![]
    };
    let site_scope_raw = if payload.get("site_scope").is_some() {
        parse_string_array(&payload, "site_scope")?
    } else {
        vec![]
    };
    let mut site_scope = Vec::with_capacity(site_scope_raw.len());
    for code in &site_scope_raw {
        site_scope.push(validate_site_code(code)?);
    }
    let source_systems = if payload.get("allowed_source_systems").is_some() {
        parse_string_array(&payload, "allowed_source_systems")?
    } else {
        vec![]
    };
    let password = opt_str(&payload, "password")
        .map(|s| s.to_string())
        .filter(|s| !s.is_empty());
    if let Some(ref pw) = password {
        if pw.trim().is_empty() || pw.chars().count() < 8 || pw.len() > 1024 {
            return Err(ApiError::validation(
                "`password` must be between 8 and 1024 characters",
            ));
        }
    }

    let actor_id = Uuid::new_v4();
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    sqlx::query(
        "INSERT INTO actors
            (id, tenant_id, kind, display_name, email, max_gate, roles,
             allowed_source_systems, site_scope, is_demo, active)
         VALUES ($1, $2, 'HUMAN', $3, $4, $5, $6, $7, $8, false, true)",
    )
    .bind(actor_id)
    .bind(ctx.tenant_id())
    .bind(display_name)
    .bind(&email)
    .bind(gate.as_str())
    .bind(&roles)
    .bind(&source_systems)
    .bind(&site_scope)
    .execute(&mut *tx)
    .await
    .map_err(|err| {
        if err
            .as_database_error()
            .is_some_and(|e| e.is_unique_violation())
        {
            ApiError::conflict(
                "ACTOR_EMAIL_EXISTS",
                "an active user with this email already exists in this tenant",
            )
        } else {
            ApiError::from(err)
        }
    })?;

    if let Some(ref pw) = password {
        let pw_hash = hash_password_random(pw)?;
        sqlx::query(
            "INSERT INTO auth_credentials (actor_id, tenant_id, password_hash, algorithm)
             VALUES ($1, $2, $3, 'argon2id')",
        )
        .bind(actor_id)
        .bind(ctx.tenant_id())
        .bind(&pw_hash)
        .execute(&mut *tx)
        .await?;
    }

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ACTOR_CREATED",
            "SECURITY",
            json!({
                "actor_id": actor_id,
                "email": email,
                "max_gate": gate.as_str(),
                "roles": roles,
                "site_scope": site_scope,
                "sso_only": password.is_none(),
            }),
        )
        .object("ACTOR", actor_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(
        StatusCode::CREATED,
        json!({
            "id": actor_id,
            "kind": "HUMAN",
            "display_name": display_name,
            "email": email,
            "max_gate": gate.as_str(),
            "roles": roles,
            "allowed_source_systems": source_systems,
            "site_scope": site_scope,
            "active": true,
            "has_login_password": password.is_some(),
            "has_signing_password": false,
            "external_identities": [],
        }),
    ))
}

/// `PATCH /api/v1/admin/actors/{id}`
pub async fn update_admin_actor(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "ACTOR").await?;
    let actor_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let existing = sqlx::query(
        "SELECT id, kind, display_name, email, max_gate, roles,
                allowed_source_systems, site_scope, active
           FROM actors
          WHERE tenant_id = $1 AND id = $2
          FOR UPDATE",
    )
    .bind(ctx.tenant_id())
    .bind(actor_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::not_found("ACTOR_NOT_FOUND", "the actor does not exist"))?;

    let mut display_name: String = existing.get("display_name");
    let mut email: Option<String> = existing.get("email");
    let mut max_gate: String = existing.get("max_gate");
    let mut roles: Vec<String> = existing.get("roles");
    let mut source_systems: Vec<String> = existing.get("allowed_source_systems");
    let mut site_scope: Vec<String> = existing.get("site_scope");
    let mut active: bool = existing.get("active");

    if let Some(next_name) = opt_str(&payload, "display_name") {
        let trimmed = next_name.trim();
        if trimmed.is_empty() || trimmed.len() > 256 {
            return Err(ApiError::validation(
                "`display_name` must be 1-256 characters",
            ));
        }
        display_name = trimmed.to_string();
    }
    if let Some(next_email) = opt_str(&payload, "email") {
        email = Some(parse_email(&next_email)?);
    }
    if let Some(next_gate) = opt_str(&payload, "max_gate") {
        let parsed = Gate::parse(&next_gate)
            .ok_or_else(|| ApiError::validation("`max_gate` must be G0, G1, G2 or G3"))?;
        max_gate = parsed.as_str().to_string();
    }
    if payload.get("roles").is_some() {
        roles = parse_string_array(&payload, "roles")?;
    }
    if payload.get("allowed_source_systems").is_some() {
        source_systems = parse_string_array(&payload, "allowed_source_systems")?;
    }
    if payload.get("site_scope").is_some() {
        if actor_id == ctx.actor_id() {
            return Err(ApiError::forbidden(
                "SITE_SCOPE_SELF_CHANGE_REFUSED",
                "an actor may not change its own site scope",
            ));
        }
        let raw_scope = parse_string_array(&payload, "site_scope")?;
        let mut validated = Vec::with_capacity(raw_scope.len());
        for code in &raw_scope {
            validated.push(validate_site_code(code)?);
        }
        site_scope = validated;
    }
    if let Some(next_active) = opt_bool(&payload, "active") {
        if !next_active && actor_id == ctx.actor_id() {
            return Err(ApiError::forbidden(
                "ACTOR_SELF_DEACTIVATE_REFUSED",
                "an administrator cannot deactivate their own account",
            ));
        }
        active = next_active;
    }

    sqlx::query(
        "UPDATE actors
            SET display_name = $3, email = $4, max_gate = $5, roles = $6,
                allowed_source_systems = $7, site_scope = $8, active = $9
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(actor_id)
    .bind(&display_name)
    .bind(&email)
    .bind(&max_gate)
    .bind(&roles)
    .bind(&source_systems)
    .bind(&site_scope)
    .bind(active)
    .execute(&mut *tx)
    .await
    .map_err(|err| {
        if err
            .as_database_error()
            .is_some_and(|e| e.is_unique_violation())
        {
            ApiError::conflict(
                "ACTOR_EMAIL_EXISTS",
                "an active user with this email already exists in this tenant",
            )
        } else {
            ApiError::from(err)
        }
    })?;

    if !active {
        sqlx::query(
            "UPDATE sessions SET revoked_at = now()
              WHERE tenant_id = $1 AND actor_id = $2 AND revoked_at IS NULL",
        )
        .bind(ctx.tenant_id())
        .bind(actor_id)
        .execute(&mut *tx)
        .await?;
    }

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ACTOR_UPDATED",
            "SECURITY",
            json!({
                "actor_id": actor_id,
                "display_name": display_name,
                "email": email,
                "max_gate": max_gate,
                "roles": roles,
                "site_scope": site_scope,
                "active": active,
            }),
        )
        .object("ACTOR", actor_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(
        StatusCode::OK,
        json!({
            "id": actor_id,
            "display_name": display_name,
            "email": email,
            "max_gate": max_gate,
            "roles": roles,
            "allowed_source_systems": source_systems,
            "site_scope": site_scope,
            "active": active,
        }),
    ))
}

/// `POST /api/v1/admin/actors/{id}/external-identities`
pub async fn bind_external_identity(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "ACTOR_EXTERNAL_IDENTITY").await?;
    let actor_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;
    let kind = SsoProviderKind::parse(&req_str(&payload, "provider")?).ok_or_else(|| {
        ApiError::validation("`provider` must be one of DINGTALK, FEISHU, or WECOM")
    })?;
    let provider = kind.as_db_str();
    let external_subject = req_str(&payload, "external_subject")?;
    let external_subject = external_subject.trim();
    if external_subject.is_empty() || external_subject.len() > 256 {
        return Err(ApiError::validation(
            "`external_subject` must be 1-256 characters",
        ));
    }
    let external_union_id = trim_opt(&payload, "external_union_id", 256)?;
    let external_email = trim_opt(&payload, "external_email", 320)?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let exists: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM actors WHERE tenant_id = $1 AND id = $2")
            .bind(ctx.tenant_id())
            .bind(actor_id)
            .fetch_optional(&mut *tx)
            .await?;
    if exists.is_none() {
        return Err(ApiError::not_found(
            "ACTOR_NOT_FOUND",
            "the actor does not exist in this tenant",
        ));
    }

    let binding_id = Uuid::new_v4();
    let row = sqlx::query(
        "INSERT INTO actor_external_identities
            (id, tenant_id, actor_id, provider, external_subject, external_union_id, external_email, bound_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, 'ADMIN_MANUAL')
         ON CONFLICT (tenant_id, provider, actor_id) DO UPDATE
            SET external_subject = EXCLUDED.external_subject,
                external_union_id = EXCLUDED.external_union_id,
                external_email = EXCLUDED.external_email,
                bound_by = 'ADMIN_MANUAL',
                bound_at = now()
         RETURNING id, provider, external_subject, external_union_id, external_email, bound_by, bound_at",
    )
    .bind(binding_id)
    .bind(ctx.tenant_id())
    .bind(actor_id)
    .bind(provider)
    .bind(external_subject)
    .bind(&external_union_id)
    .bind(&external_email)
    .fetch_one(&mut *tx)
    .await
    .map_err(|err| {
        if err
            .as_database_error()
            .is_some_and(|e| e.is_unique_violation())
        {
            ApiError::conflict(
                "EXTERNAL_IDENTITY_ALREADY_BOUND",
                "this external SSO identity is already bound to another user",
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
            "EXTERNAL_IDENTITY_BOUND",
            "SECURITY",
            json!({
                "actor_id": actor_id,
                "provider": provider,
                "external_subject": external_subject,
                "bound_by": "ADMIN_MANUAL",
            }),
        )
        .object("ACTOR", actor_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(
        StatusCode::CREATED,
        json!({
            "id": row.get::<Uuid, _>("id"),
            "actor_id": actor_id,
            "provider": row.get::<String, _>("provider"),
            "external_subject": row.get::<String, _>("external_subject"),
            "external_union_id": row.get::<Option<String>, _>("external_union_id"),
            "external_email": row.get::<Option<String>, _>("external_email"),
            "bound_by": row.get::<String, _>("bound_by"),
            "bound_at": row.get::<DateTime<Utc>, _>("bound_at"),
        }),
    ))
}

/// `DELETE /api/v1/admin/actors/{id}/external-identities/{provider}`
pub async fn unbind_external_identity(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path((id, provider_raw)): Path<(String, String)>,
) -> ApiResult<Response> {
    require_tenant_admin(&state, &ctx, "ACTOR_EXTERNAL_IDENTITY").await?;
    let actor_id = parse_uuid(&id, "id")?;
    let kind = SsoProviderKind::parse(&provider_raw).ok_or_else(|| {
        ApiError::validation("`provider` must be one of DINGTALK, FEISHU, or WECOM")
    })?;
    let provider = kind.as_db_str();

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let deleted = sqlx::query(
        "DELETE FROM actor_external_identities
          WHERE tenant_id = $1 AND actor_id = $2 AND provider = $3
          RETURNING external_subject",
    )
    .bind(ctx.tenant_id())
    .bind(actor_id)
    .bind(provider)
    .fetch_optional(&mut *tx)
    .await?;

    let Some(row) = deleted else {
        return Err(ApiError::not_found(
            "EXTERNAL_IDENTITY_NOT_FOUND",
            "no external identity binding exists for this user and provider",
        ));
    };

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "EXTERNAL_IDENTITY_UNBOUND",
            "SECURITY",
            json!({
                "actor_id": actor_id,
                "provider": provider,
                "previous_subject": row.get::<String, _>("external_subject"),
            }),
        )
        .object("ACTOR", actor_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(
        StatusCode::OK,
        json!({
            "actor_id": actor_id,
            "provider": provider,
            "unbound": true,
        }),
    ))
}
