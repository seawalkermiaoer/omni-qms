//! Public SSO endpoints: authorize redirect, OAuth2 callback (with strict
//! pre-provisioned account matching and no self-registration), and one-time
//! ticket exchange for opaque bearer session tokens.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::auth::{
    actor_json, create_session_for_actor, generate_session_token, hash_token, validate_identity,
};
use crate::crypto::sso_secret_aad;
use crate::db::{append_audit, begin_tenant, AuditParams};
use crate::error::{ApiError, ApiResult};
use crate::routes::{json_response, parse_body, req_str};
use crate::sso::{
    build_authorize_url, callback_url, exchange_code, sanitize_redirect_path, SsoProviderConfig,
    SsoProviderKind,
};
use crate::state::AppState;

const STATE_TTL_SECONDS: i32 = 300;
const TICKET_TTL_SECONDS: i64 = 60;

#[derive(Debug, Deserialize, Default)]
pub struct AuthorizeQuery {
    pub redirect_path: Option<String>,
    pub company_name: Option<String>,
}

#[derive(Debug, Deserialize, Default)]
pub struct CallbackQuery {
    pub code: Option<String>,
    pub state: Option<String>,
    pub error: Option<String>,
}

fn redirect_response(location: &str) -> Response {
    let mut response = StatusCode::FOUND.into_response();
    if let Ok(value) = HeaderValue::from_str(location) {
        response.headers_mut().insert(header::LOCATION, value);
    }
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn state_cookie_name(public_base: &str, kind: SsoProviderKind) -> String {
    let prefix = if public_base.starts_with("https://") {
        "__Host-"
    } else {
        ""
    };
    format!("{prefix}qms_sso_{}", kind.as_path_slug())
}

fn set_state_cookie(
    response: &mut Response,
    public_base: &str,
    kind: SsoProviderKind,
    value: &str,
    max_age: i32,
) {
    let secure = if public_base.starts_with("https://") {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!(
        "{}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}",
        state_cookie_name(public_base, kind)
    );
    response.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).expect("generated cookie is valid"),
    );
}

fn frontend_error_redirect(public_base_url: &str, code: &str) -> Response {
    let base = public_base_url.trim_end_matches('/');
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("error", code);
    redirect_response(&format!("{base}/#/sso-callback?{}", query.finish()))
}

fn frontend_ticket_redirect(public_base_url: &str, ticket: &str, next: &str) -> Response {
    let base = public_base_url.trim_end_matches('/');
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    query.append_pair("ticket", ticket);
    if next != "/" {
        query.append_pair("next", next);
    }
    redirect_response(&format!("{base}/#/sso-callback?{}", query.finish()))
}

/// `GET /api/v1/auth/sso/{provider}/authorize`
pub async fn authorize(
    State(state): State<AppState>,
    Path(provider_raw): Path<String>,
    Query(query): Query<AuthorizeQuery>,
) -> ApiResult<Response> {
    let kind = SsoProviderKind::parse(&provider_raw).ok_or_else(|| {
        ApiError::not_found(
            "SSO_PROVIDER_UNKNOWN",
            "supported SSO providers are dingtalk, feishu, and wecom",
        )
    })?;
    let raw_state = generate_session_token();
    let state_hash = hash_token(&raw_state);
    let nonce = Uuid::new_v4().simple().to_string();
    let redirect_path = sanitize_redirect_path(query.redirect_path.as_deref());

    let row = sqlx::query("SELECT * FROM qms_sso_begin_auth($1, $2, $3, $4, $5, $6, $7)")
        .bind(state.config().default_tenant_id)
        .bind(query.company_name.as_deref())
        .bind(kind.as_db_str())
        .bind(&state_hash)
        .bind(&nonce)
        .bind(&redirect_path)
        .bind(STATE_TTL_SECONDS)
        .fetch_optional(state.pool())
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "SSO_PROVIDER_NOT_ENABLED",
                "this SSO provider is not enabled for the deployment",
            )
        })?;

    let config = SsoProviderConfig {
        tenant_id: row.get("tenant_id"),
        kind,
        client_id: row.get("client_id"),
        corp_id: row.get("corp_id"),
        agent_id: row.get("agent_id"),
        extra_config: row.get("extra_config"),
    };
    let cb = callback_url(&state.config().public_base_url, kind);
    let target = build_authorize_url(&config, &cb, &raw_state)?;
    let mut response = redirect_response(&target);
    set_state_cookie(
        &mut response,
        &state.config().public_base_url,
        kind,
        &state_hash,
        STATE_TTL_SECONDS,
    );
    Ok(response)
}

async fn audit_sso_denied(
    state: &AppState,
    tenant_id: Uuid,
    provider: &str,
    reason: &str,
    subject: Option<&str>,
    email: Option<&str>,
) {
    let Ok(mut tx) = begin_tenant(state.pool(), tenant_id).await else {
        return;
    };
    let params = AuditParams::new(
        tenant_id,
        "SYSTEM",
        Uuid::nil(),
        "SSO_LOGIN_DENIED",
        "SECURITY",
        json!({
            "provider": provider,
            "reason": reason,
            "external_subject": subject,
            "external_email": email,
        }),
    );
    if append_audit(&mut tx, params).await.is_ok() {
        let _ = tx.commit().await;
    }
}

/// `GET /api/v1/auth/sso/{provider}/callback`
pub async fn callback(
    State(state): State<AppState>,
    Path(provider_raw): Path<String>,
    Query(query): Query<CallbackQuery>,
    headers: HeaderMap,
) -> Response {
    let mut response = callback_inner(&state, &provider_raw, query, &headers).await;
    if let Some(kind) = SsoProviderKind::parse(&provider_raw) {
        set_state_cookie(&mut response, &state.config().public_base_url, kind, "", 0);
    }
    response
}

async fn callback_inner(
    state: &AppState,
    provider_raw: &str,
    query: CallbackQuery,
    headers: &HeaderMap,
) -> Response {
    let public_base = state.config().public_base_url.clone();
    let Some(kind) = SsoProviderKind::parse(&provider_raw) else {
        return frontend_error_redirect(&public_base, "SSO_PROVIDER_UNKNOWN");
    };
    if query.error.as_deref().is_some_and(|e| !e.trim().is_empty()) {
        return frontend_error_redirect(&public_base, "SSO_UPSTREAM_DENIED");
    }
    let Some(raw_state) = query.state.as_deref().filter(|v| !v.trim().is_empty()) else {
        return frontend_error_redirect(&public_base, "SSO_STATE_INVALID");
    };
    let Some(code) = query.code.as_deref().filter(|v| !v.trim().is_empty()) else {
        return frontend_error_redirect(&public_base, "SSO_CODE_MISSING");
    };

    let state_hash = hash_token(raw_state);
    let cookie_name = state_cookie_name(&public_base, kind);
    let matches_browser = headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(';'))
        .filter_map(|part| part.trim().split_once('='))
        .any(|(name, value)| name == cookie_name && value == state_hash);
    if !matches_browser {
        return frontend_error_redirect(&public_base, "SSO_STATE_INVALID");
    }
    let consumed = match sqlx::query("SELECT * FROM qms_sso_consume_state($1)")
        .bind(&state_hash)
        .fetch_optional(state.pool())
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return frontend_error_redirect(&public_base, "SSO_STATE_INVALID"),
        Err(_) => return frontend_error_redirect(&public_base, "SSO_INTERNAL_ERROR"),
    };

    let stored_provider: String = consumed.get("provider");
    if stored_provider != kind.as_db_str() {
        return frontend_error_redirect(&public_base, "SSO_STATE_MISMATCH");
    }
    let tenant_id: Uuid = consumed.get("tenant_id");
    let redirect_path: String = consumed.get("redirect_path");

    let cipher = match state.require_secret_cipher() {
        Ok(c) => c,
        Err(_) => return frontend_error_redirect(&public_base, "SECRET_ENCRYPTION_KEY_MISSING"),
    };
    let enc: Vec<u8> = consumed.get("client_secret_enc");
    let nonce: Vec<u8> = consumed.get("client_secret_nonce");
    let aad = sso_secret_aad(tenant_id, kind.as_db_str());
    let secret_bytes = match cipher.decrypt(&aad, &enc, &nonce) {
        Ok(bytes) => bytes,
        Err(_) => return frontend_error_redirect(&public_base, "SSO_SECRET_DECRYPT_FAILED"),
    };
    let client_secret = match String::from_utf8(secret_bytes) {
        Ok(s) => s,
        Err(_) => return frontend_error_redirect(&public_base, "SSO_SECRET_DECRYPT_FAILED"),
    };

    let provider_config = SsoProviderConfig {
        tenant_id,
        kind,
        client_id: consumed.get("client_id"),
        corp_id: consumed.get("corp_id"),
        agent_id: consumed.get("agent_id"),
        extra_config: consumed.get::<Value, _>("extra_config"),
    };

    let identity = match exchange_code(
        state.sso_http().as_ref(),
        state.wecom_token_cache().as_ref(),
        &provider_config,
        &client_secret,
        code,
    )
    .await
    {
        Ok(id) => id,
        Err(err) => {
            audit_sso_denied(&state, tenant_id, kind.as_db_str(), &err.code, None, None).await;
            return frontend_error_redirect(&public_base, &err.code);
        }
    };

    // Match existing binding or first-login email auto-bind (STRICTLY NO SELF-REGISTRATION).
    let mut tx = match begin_tenant(state.pool(), tenant_id).await {
        Ok(tx) => tx,
        Err(_) => return frontend_error_redirect(&public_base, "TENANT_INACTIVE"),
    };

    let bound_actor: Option<Uuid> = match sqlx::query_scalar(
        "SELECT actor_id
           FROM actor_external_identities
          WHERE tenant_id = $1 AND provider = $2 AND external_subject = $3",
    )
    .bind(tenant_id)
    .bind(kind.as_db_str())
    .bind(&identity.external_subject)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(val) => val,
        Err(_) => return frontend_error_redirect(&public_base, "SSO_INTERNAL_ERROR"),
    };

    let actor_id = if let Some(aid) = bound_actor {
        aid
    } else if let Some(ref email) = identity.email {
        let candidate: Option<Uuid> = match sqlx::query_scalar(
            "SELECT id FROM actors
              WHERE tenant_id = $1
                AND kind = 'HUMAN'
                AND active = true
                AND lower(btrim(email)) = lower(btrim($2))",
        )
        .bind(tenant_id)
        .bind(email)
        .fetch_optional(&mut *tx)
        .await
        {
            Ok(v) => v,
            Err(_) => return frontend_error_redirect(&public_base, "SSO_INTERNAL_ERROR"),
        };

        let Some(aid) = candidate else {
            let _ = tx.rollback().await;
            audit_sso_denied(
                &state,
                tenant_id,
                kind.as_db_str(),
                "SSO_ACCOUNT_NOT_PROVISIONED",
                Some(&identity.external_subject),
                Some(email),
            )
            .await;
            return frontend_error_redirect(&public_base, "SSO_ACCOUNT_NOT_PROVISIONED");
        };

        // Ensure this actor is not already bound to a different subject on the same provider.
        let existing_for_actor: Option<String> = match sqlx::query_scalar(
            "SELECT external_subject FROM actor_external_identities
              WHERE tenant_id = $1 AND provider = $2 AND actor_id = $3",
        )
        .bind(tenant_id)
        .bind(kind.as_db_str())
        .bind(aid)
        .fetch_optional(&mut *tx)
        .await
        {
            Ok(v) => v,
            Err(_) => return frontend_error_redirect(&public_base, "SSO_INTERNAL_ERROR"),
        };
        if let Some(other_sub) = existing_for_actor {
            if other_sub != identity.external_subject {
                let _ = tx.rollback().await;
                audit_sso_denied(
                    &state,
                    tenant_id,
                    kind.as_db_str(),
                    "SSO_IDENTITY_CONFLICT",
                    Some(&identity.external_subject),
                    Some(email),
                )
                .await;
                return frontend_error_redirect(&public_base, "SSO_IDENTITY_CONFLICT");
            }
        } else {
            if sqlx::query(
                "INSERT INTO actor_external_identities
                    (id, tenant_id, actor_id, provider, external_subject, external_union_id, external_email, bound_by)
                 VALUES ($1, $2, $3, $4, $5, $6, $7, 'AUTO_EMAIL')",
            )
            .bind(Uuid::new_v4())
            .bind(tenant_id)
            .bind(aid)
            .bind(kind.as_db_str())
            .bind(&identity.external_subject)
            .bind(&identity.external_union_id)
            .bind(email)
            .execute(&mut *tx)
            .await
            .is_err()
            {
                let _ = tx.rollback().await;
                return frontend_error_redirect(&public_base, "SSO_IDENTITY_CONFLICT");
            }

            let _ = append_audit(
                &mut tx,
                AuditParams::new(
                    tenant_id,
                    "HUMAN",
                    aid,
                    "SSO_IDENTITY_AUTO_BOUND",
                    "SECURITY",
                    json!({
                        "provider": kind.as_db_str(),
                        "external_subject": identity.external_subject,
                        "external_email": email,
                        "bound_by": "AUTO_EMAIL",
                    }),
                )
                .object("ACTOR", aid),
            )
            .await;
        }
        aid
    } else {
        let _ = tx.rollback().await;
        audit_sso_denied(
            &state,
            tenant_id,
            kind.as_db_str(),
            "SSO_ACCOUNT_NOT_PROVISIONED",
            Some(&identity.external_subject),
            None,
        )
        .await;
        return frontend_error_redirect(&public_base, "SSO_ACCOUNT_NOT_PROVISIONED");
    };

    // Re-check actor active/demo status before issuing exchange ticket.
    let actor_row = match sqlx::query(
        "SELECT a.kind, a.active, (a.is_demo OR t.is_demo) AS is_demo, t.status AS tenant_status
           FROM actors a JOIN tenants t ON t.id = a.tenant_id
          WHERE a.tenant_id = $1 AND a.id = $2",
    )
    .bind(tenant_id)
    .bind(actor_id)
    .fetch_optional(&mut *tx)
    .await
    {
        Ok(Some(r)) => r,
        _ => {
            let _ = tx.rollback().await;
            return frontend_error_redirect(&public_base, "SSO_ACCOUNT_NOT_PROVISIONED");
        }
    };

    if let Err(err) = validate_identity(&state, &actor_row) {
        let _ = tx.rollback().await;
        audit_sso_denied(
            &state,
            tenant_id,
            kind.as_db_str(),
            &err.code,
            Some(&identity.external_subject),
            identity.email.as_deref(),
        )
        .await;
        return frontend_error_redirect(&public_base, &err.code);
    }

    let raw_ticket = generate_session_token();
    let ticket_hash = hash_token(&raw_ticket);
    let expires_at = chrono::Utc::now() + chrono::Duration::seconds(TICKET_TTL_SECONDS);

    if sqlx::query(
        "INSERT INTO sso_exchange_tickets (ticket_hash, tenant_id, actor_id, provider, expires_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&ticket_hash)
    .bind(tenant_id)
    .bind(actor_id)
    .bind(kind.as_db_str())
    .bind(expires_at)
    .execute(&mut *tx)
    .await
    .is_err()
    {
        let _ = tx.rollback().await;
        return frontend_error_redirect(&public_base, "SSO_INTERNAL_ERROR");
    }

    if tx.commit().await.is_err() {
        return frontend_error_redirect(&public_base, "SSO_INTERNAL_ERROR");
    }

    frontend_ticket_redirect(&public_base, &raw_ticket, &redirect_path)
}

/// `POST /api/v1/auth/sso/exchange`
pub async fn exchange_ticket(State(state): State<AppState>, body: Bytes) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let raw_ticket = req_str(&payload, "ticket")?;
    let trimmed = raw_ticket.trim();
    if trimmed.is_empty() {
        return Err(ApiError::unauthorized(
            "SSO_TICKET_INVALID",
            "the SSO exchange ticket is missing",
        ));
    }

    let ticket_hash = hash_token(trimmed);
    let row = sqlx::query("SELECT * FROM qms_sso_consume_ticket($1)")
        .bind(&ticket_hash)
        .fetch_optional(state.pool())
        .await?
        .ok_or_else(|| {
            ApiError::unauthorized(
                "SSO_TICKET_INVALID",
                "the SSO exchange ticket is invalid, expired, or already used",
            )
        })?;

    let tenant_id: Uuid = row.get("tenant_id");
    let actor_id: Uuid = row.get("actor_id");
    let provider: String = row.get("provider");

    let outcome = create_session_for_actor(
        &state,
        tenant_id,
        actor_id,
        "SSO",
        &format!("SSO:{provider}"),
    )
    .await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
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
            "provider": provider,
        }),
    ))
}
