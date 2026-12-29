//! Middleware: request id, authentication with the caller-controlled identity
//! guard, and idempotency.

use axum::body::{to_bytes, Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::auth::{resolve_token, AuthContext};
use crate::db::{append_audit, begin_tenant, AuditParams, ALLOWED_SITES};
use crate::error::ApiError;
use crate::routes::delegations::{load_delegation, DELEGATION_HEADER};
use crate::state::AppState;
use qms_kernel::gate::Delegation;
use qms_kernel::idempotency::fingerprint;

const MAX_BODY: usize = 8 * 1024 * 1024;

/// The per-request correlation id.
#[derive(Clone, Copy, Debug)]
pub struct RequestId(pub Uuid);

/// A server-side Act-As grant referenced by the caller. It is a reference to a
/// stored grant, never an identity assertion.
#[derive(Clone, Debug)]
pub struct ActAsDelegation(pub Delegation);

/// The buffered request body, used by handlers that need the exact bytes.
#[derive(Clone, Debug)]
pub struct RawBody(pub Bytes);

fn is_public_path(path: &str) -> bool {
    if matches!(
        path,
        "/health"
            | "/api/v1/auth/login"
            | "/api/v1/platform/bootstrap"
            | "/api/v1/auth/sso/exchange"
    ) {
        return true;
    }
    if let Some(rest) = path.strip_prefix("/api/v1/auth/sso/") {
        if let Some((provider, action)) = rest.split_once('/') {
            return !provider.is_empty()
                && !provider.contains('/')
                && matches!(action, "authorize" | "callback");
        }
    }
    false
}

fn default_code(status: StatusCode) -> &'static str {
    match status {
        StatusCode::NOT_FOUND => "NOT_FOUND",
        StatusCode::METHOD_NOT_ALLOWED => "METHOD_NOT_ALLOWED",
        StatusCode::PAYLOAD_TOO_LARGE => "PAYLOAD_TOO_LARGE",
        StatusCode::UNSUPPORTED_MEDIA_TYPE => "UNSUPPORTED_MEDIA_TYPE",
        StatusCode::BAD_REQUEST => "BAD_REQUEST",
        StatusCode::UNAUTHORIZED => "UNAUTHENTICATED",
        StatusCode::FORBIDDEN => "FORBIDDEN",
        _ => "REQUEST_FAILED",
    }
}

/// The outermost layer. Generates a request id and guarantees that every error
/// response carries the platform error envelope.
pub async fn request_id_middleware(mut request: Request, next: Next) -> Response {
    let request_id = Uuid::new_v4();
    request.extensions_mut().insert(RequestId(request_id));

    let response = next.run(request).await;
    let (mut parts, body) = response.into_parts();

    let bytes = match to_bytes(body, MAX_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => Bytes::new(),
    };

    if let Ok(value) = HeaderValue::from_str(&request_id.to_string()) {
        parts.headers.insert("x-request-id", value);
    }

    if parts.status.is_client_error() || parts.status.is_server_error() {
        let mut value: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        let is_envelope = value.is_object()
            && value.get("code").is_some()
            && value.get("message").is_some()
            && value.get("details").is_some();
        if !is_envelope {
            value = json!({
                "code": default_code(parts.status),
                "message": parts.status.canonical_reason().unwrap_or("request failed").to_string(),
                "details": Value::Null,
            });
        }
        if value.get("request_id").and_then(Value::as_str).is_none() {
            value["request_id"] = json!(request_id.to_string());
        }
        let rendered = serde_json::to_vec(&value).unwrap_or_else(|_| b"{}".to_vec());
        parts.headers.remove(header::CONTENT_LENGTH);
        parts.headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        return Response::from_parts(parts, Body::from(rendered));
    }

    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(bytes))
}

/// Authentication plus the caller-controlled identity guard.
pub async fn auth_middleware(
    State(state): State<AppState>,
    mut request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().to_string();
    if is_public_path(&path) {
        return next.run(request).await;
    }

    let token = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| {
            let trimmed = value.trim();
            let (scheme, rest) = trimmed.split_once(' ')?;
            if scheme.eq_ignore_ascii_case("bearer") {
                Some(rest.trim().to_string())
            } else {
                None
            }
        })
        .filter(|token| !token.is_empty());

    let Some(token) = token else {
        return ApiError::unauthorized(
            "UNAUTHENTICATED",
            "a bearer token is required for this endpoint",
        )
        .into_response();
    };

    let context = match resolve_token(&state, &token).await {
        Ok(context) => context,
        Err(error) => return error.into_response(),
    };

    // A caller may never assert its own tenant or actor identity.
    for header_name in ["x-tenant-id", "x-actor-id"] {
        if request.headers().contains_key(header_name) {
            let request_id = request.extensions().get::<RequestId>().map(|value| value.0);
            audit_security(
                &state,
                &context,
                "SECURITY_CALLER_CONTROLLED_IDENTITY_REJECTED",
                request_id,
                json!({
                    "rejected_header": header_name,
                    "path": path,
                }),
            )
            .await;
            return ApiError::bad_request(
                "CALLER_CONTROLLED_IDENTITY_REJECTED",
                "tenant and actor identity come from the authenticated server-side context only",
            )
            .with_details(json!({ "rejected_header": header_name }))
            .into_response();
        }
    }

    request.extensions_mut().insert(context.clone());

    // An Act-As delegation is a reference to a server-side grant. It is
    // resolved here and re-checked by the kernel on every authorization.
    if let Some(raw) = request
        .headers()
        .get(DELEGATION_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        let request_id = request.extensions().get::<RequestId>().map(|value| value.0);
        let Ok(delegation_id) = Uuid::parse_str(raw) else {
            audit_security(
                &state,
                &context,
                "SECURITY_DELEGATION_REJECTED",
                request_id,
                json!({
                    "code": "INVALID_DELEGATION_REFERENCE",
                    "path": path,
                }),
            )
            .await;
            return ApiError::bad_request(
                "INVALID_DELEGATION_REFERENCE",
                "the Act-As delegation reference must be a UUID",
            )
            .into_response();
        };

        match load_delegation(state.pool(), context.tenant_id, delegation_id).await {
            Ok(Some(delegation)) => {
                request.extensions_mut().insert(ActAsDelegation(delegation));
            }
            Ok(None) => {
                audit_security(
                    &state,
                    &context,
                    "SECURITY_DELEGATION_REJECTED",
                    request_id,
                    json!({
                        "code": "DELEGATION_NOT_FOUND",
                        "delegation_id": delegation_id.to_string(),
                        "path": path,
                    }),
                )
                .await;
                return ApiError::forbidden(
                    "DELEGATION_NOT_FOUND",
                    "the Act-As delegation does not exist in this tenant",
                )
                .into_response();
            }
            Err(error) => return error.into_response(),
        }
    }

    let sites = context.site_scope.clone();
    ALLOWED_SITES.scope(sites, next.run(request)).await
}

/// Appends a security audit record on its own committed transaction.
pub async fn audit_security(
    state: &AppState,
    context: &AuthContext,
    action: &str,
    request_id: Option<Uuid>,
    payload: Value,
) {
    let mut tx = match begin_tenant(state.pool(), context.tenant_id).await {
        Ok(tx) => tx,
        Err(_) => return,
    };
    let params = AuditParams::new(
        context.tenant_id,
        context.actor.kind.as_str(),
        context.actor.id,
        action,
        "SECURITY",
        payload,
    )
    .request(request_id);
    if append_audit(&mut tx, params).await.is_ok() {
        let _ = tx.commit().await;
    }
}

fn body_is_dry_run(bytes: &Bytes) -> bool {
    serde_json::from_slice::<Value>(bytes)
        .ok()
        .and_then(|value| value.get("dry_run").and_then(Value::as_bool))
        .unwrap_or(false)
}

/// The source event a write is scoped to, when the request names one.
///
/// An idempotency key is issued for one source event, so the scope is recorded
/// with the key and reported when a reuse with a different payload is refused.
fn source_event_scope(bytes: &Bytes) -> Option<String> {
    let value: Value = serde_json::from_slice(bytes).ok()?;
    let system = value
        .get("source_system")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|system| !system.is_empty())?;
    let event = ["source_record_id", "source_event_id", "command_id"]
        .iter()
        .find_map(|name| {
            value
                .get(*name)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
        })?;
    Some(format!("{system}:{event}"))
}

/// Removes a reservation whose handler failed, so a retry re-executes instead
/// of replaying a result that was never recorded.
async fn release_idempotency_claim(state: &AppState, tenant_id: Uuid, key: &str) {
    let Ok(mut tx) = begin_tenant(state.pool(), tenant_id).await else {
        return;
    };
    let _ = sqlx::query(
        "DELETE FROM idempotency_keys
          WHERE tenant_id = $1 AND key = $2 AND response_status IS NULL",
    )
    .bind(tenant_id)
    .bind(key)
    .execute(&mut *tx)
    .await;
    let _ = tx.commit().await;
}

/// Idempotency for every write endpoint.
pub async fn idempotency_middleware(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Response {
    let method = request.method().clone();
    let path = request.uri().path().to_string();

    if matches!(
        method,
        axum::http::Method::GET | axum::http::Method::HEAD | axum::http::Method::OPTIONS
    ) || is_public_path(&path)
    {
        return next.run(request).await;
    }

    let Some(context) = request.extensions().get::<AuthContext>().cloned() else {
        return next.run(request).await;
    };

    let key = request
        .headers()
        .get("idempotency-key")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());

    let Some(key) = key else {
        return ApiError::bad_request(
            "IDEMPOTENCY_KEY_REQUIRED",
            "every write request must carry an Idempotency-Key header",
        )
        .into_response();
    };

    let (mut parts, body) = request.into_parts();
    let bytes = match to_bytes(body, MAX_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return ApiError::bad_request("INVALID_BODY", "the request body could not be read")
                .into_response()
        }
    };

    let incoming = fingerprint(method.as_str(), &path, &bytes);
    let dry_run = body_is_dry_run(&bytes);
    let scope = source_event_scope(&bytes);

    if !dry_run {
        // Claim the key before the handler runs. A replayed request must never
        // execute the write twice, so the row is inserted first and filled in
        // with the response afterwards.
        let claimed = {
            let mut tx = match begin_tenant(state.pool(), context.tenant_id).await {
                Ok(tx) => tx,
                Err(error) => return error.into_response(),
            };
            let inserted = sqlx::query(
                "INSERT INTO idempotency_keys
                    (tenant_id, key, method, path, fingerprint, source_event_scope)
                 VALUES ($1, $2, $3, $4, $5, $6)
                 ON CONFLICT (tenant_id, key) DO NOTHING
                 RETURNING key",
            )
            .bind(context.tenant_id)
            .bind(&key)
            .bind(method.as_str())
            .bind(&path)
            .bind(&incoming)
            .bind(&scope)
            .fetch_optional(&mut *tx)
            .await;
            let claimed = match inserted {
                Ok(row) => row.is_some(),
                Err(error) => {
                    let _ = tx.rollback().await;
                    return ApiError::from(error).into_response();
                }
            };
            if let Err(error) = tx.commit().await {
                return ApiError::from(error).into_response();
            }
            claimed
        };

        if !claimed {
            let lookup = {
                let mut tx = match begin_tenant(state.pool(), context.tenant_id).await {
                    Ok(tx) => tx,
                    Err(error) => return error.into_response(),
                };
                let row = sqlx::query(
                    "SELECT fingerprint, response_status, response_body, source_event_scope
                       FROM idempotency_keys WHERE tenant_id = $1 AND key = $2",
                )
                .bind(context.tenant_id)
                .bind(&key)
                .fetch_optional(&mut *tx)
                .await;
                let _ = tx.rollback().await;
                match row {
                    Ok(row) => row,
                    Err(error) => return ApiError::from(error).into_response(),
                }
            };

            let Some(row) = lookup else {
                return ApiError::conflict(
                    "IDEMPOTENCY_KEY_IN_PROGRESS",
                    "a request with this Idempotency-Key is still in progress",
                )
                .into_response();
            };

            let existing: String = row.get("fingerprint");
            if existing != incoming {
                let existing_scope: Option<String> = row.get("source_event_scope");
                let request_id = parts.extensions.get::<RequestId>().map(|value| value.0);
                audit_security(
                    &state,
                    &context,
                    "SECURITY_IDEMPOTENCY_PAYLOAD_MISMATCH",
                    request_id,
                    json!({
                        "idempotency_key": key,
                        "method": method.as_str(),
                        "path": path,
                        "existing_source_event_scope": existing_scope,
                        "source_event_scope": scope,
                        "existing_fingerprint": existing,
                        "incoming_fingerprint": incoming,
                    }),
                )
                .await;
                return ApiError::conflict(
                    "IDEMPOTENCY_KEY_CONFLICT",
                    "this Idempotency-Key was already used with a different request payload",
                )
                .with_details(json!({
                    "existing_fingerprint": existing,
                    "incoming_fingerprint": incoming,
                    "existing_source_event_scope": existing_scope,
                    "source_event_scope": scope,
                }))
                .into_response();
            }

            let status: Option<i32> = row.get("response_status");
            let body: Option<Value> = row.get("response_body");
            if let (Some(status), Some(body)) = (status, body) {
                let status = StatusCode::from_u16(status as u16).unwrap_or(StatusCode::OK);
                let rendered = serde_json::to_vec(&body).unwrap_or_else(|_| b"{}".to_vec());
                let mut response = Response::new(Body::from(rendered));
                *response.status_mut() = status;
                response.headers_mut().insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/json"),
                );
                response
                    .headers_mut()
                    .insert("x-idempotent-replay", HeaderValue::from_static("true"));
                return response;
            }

            return ApiError::conflict(
                "IDEMPOTENCY_KEY_IN_PROGRESS",
                "a request with this Idempotency-Key is still in progress",
            )
            .into_response();
        }
    }

    parts.extensions.insert(RawBody(bytes.clone()));
    let request = Request::from_parts(parts, Body::from(bytes));

    let response = next.run(request).await;

    if dry_run {
        return response;
    }

    if !response.status().is_success() {
        release_idempotency_claim(&state, context.tenant_id, &key).await;
        return response;
    }

    let (mut response_parts, body) = response.into_parts();
    let response_bytes = match to_bytes(body, MAX_BODY).await {
        Ok(bytes) => bytes,
        Err(_) => {
            release_idempotency_claim(&state, context.tenant_id, &key).await;
            return Response::from_parts(response_parts, Body::empty());
        }
    };

    let parsed: Value = serde_json::from_slice(&response_bytes).unwrap_or(Value::Null);
    let status = response_parts.status.as_u16() as i32;

    let stored = {
        let mut tx = match begin_tenant(state.pool(), context.tenant_id).await {
            Ok(tx) => tx,
            Err(_) => {
                release_idempotency_claim(&state, context.tenant_id, &key).await;
                return Response::from_parts(response_parts, Body::from(response_bytes));
            }
        };
        let result = sqlx::query(
            "UPDATE idempotency_keys
                SET response_status = $3, response_body = $4, updated_at = now()
              WHERE tenant_id = $1 AND key = $2",
        )
        .bind(context.tenant_id)
        .bind(&key)
        .bind(status)
        .bind(&parsed)
        .execute(&mut *tx)
        .await;
        match result {
            Ok(done) if done.rows_affected() == 1 => tx.commit().await.is_ok(),
            Ok(_) => {
                let _ = tx.rollback().await;
                false
            }
            Err(_) => {
                let _ = tx.rollback().await;
                false
            }
        }
    };
    if !stored {
        release_idempotency_claim(&state, context.tenant_id, &key).await;
    }

    response_parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(response_parts, Body::from(response_bytes))
}
