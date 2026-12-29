//! HTTP routes.
//!
//! Every endpoint in the required surface is implemented here and aligned with
//! the final plan. Handlers share one authenticated request context, one
//! authorization helper and one error envelope.

pub mod acceptance;
pub mod actors;
pub mod admin;
pub mod attachments;
pub mod audit;
pub mod contract;
pub mod contract_manufacturing;
pub mod delegations;
pub mod delivery;
pub mod events;
pub mod exports;
pub mod genealogy;
pub mod interception;
pub mod objects;
pub mod outbox;
pub mod platform;
pub mod qualification;
pub mod quality;
pub mod responsibility;
pub mod retention;
pub mod sites;
pub mod source;
pub mod sso;
pub mod sync;

use axum::body::Bytes;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::auth::AuthContext;
use crate::db::{append_audit, begin_tenant, AuditParams};
use crate::error::{ApiError, ApiResult};
use crate::middleware::{ActAsDelegation, RequestId};
use crate::state::AppState;
use qms_kernel::citation::Citation;
use qms_kernel::closure::ClosureBlocker;
use qms_kernel::evidence::EvidenceRef;
use qms_kernel::gate::{authorize_delegated, delegable, Action, Actor, Denial, Gate, IdentityKind};

// ------------------------------------------------------------ request context

/// The authenticated server-side context plus the correlation id.
#[derive(Clone, Debug)]
pub struct ReqCtx {
    pub auth: AuthContext,
    pub request_id: Option<Uuid>,
    pub act_as: Option<ActAsDelegation>,
}

impl ReqCtx {
    pub fn actor(&self) -> &Actor {
        &self.auth.actor
    }

    pub fn actor_id(&self) -> Uuid {
        self.auth.actor.id
    }

    pub fn actor_kind(&self) -> &'static str {
        self.auth.actor.kind.as_str()
    }

    pub fn tenant_id(&self) -> Uuid {
        self.auth.tenant_id
    }
}

impl<S> FromRequestParts<S> for ReqCtx
where
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let auth = parts
            .extensions
            .get::<AuthContext>()
            .cloned()
            .ok_or_else(|| {
                ApiError::unauthorized("UNAUTHENTICATED", "authentication is required")
            })?;
        let request_id = parts.extensions.get::<RequestId>().map(|value| value.0);
        let act_as = parts.extensions.get::<ActAsDelegation>().cloned();
        Ok(Self {
            auth,
            request_id,
            act_as,
        })
    }
}

// ------------------------------------------------------------- authorization

/// Maps a kernel denial onto the HTTP error envelope.
pub fn denial_error(denial: &Denial) -> ApiError {
    let status = match denial {
        Denial::Unauthenticated => StatusCode::UNAUTHORIZED,
        _ => StatusCode::FORBIDDEN,
    };
    ApiError::new(status, denial.code(), denial.message())
}

/// Appends a security audit record on its own committed transaction so that a
/// refused request is still traceable.
pub async fn security_audit(
    state: &AppState,
    ctx: &ReqCtx,
    action: &str,
    object_type: Option<&str>,
    object_id: Option<Uuid>,
    payload: Value,
) {
    let Ok(mut tx) = begin_tenant(state.pool(), ctx.tenant_id()).await else {
        return;
    };
    let mut params = AuditParams::new(
        ctx.tenant_id(),
        ctx.actor_kind(),
        ctx.actor_id(),
        action,
        "SECURITY",
        payload,
    )
    .request(ctx.request_id);
    if let (Some(object_type), Some(object_id)) = (object_type, object_id) {
        params = params.object(object_type, object_id);
    }
    if append_audit(&mut tx, params).await.is_ok() {
        let _ = tx.commit().await;
    }
}

/// Deterministic gate authorization. A high-risk agent rejection and every
/// delegation refusal is always security audited, and a delegated action is
/// always recorded against the grant that permitted it.
pub async fn authorize_action(
    state: &AppState,
    ctx: &ReqCtx,
    action: Action,
    object_type: Option<&str>,
    object_id: Option<Uuid>,
) -> ApiResult<Gate> {
    let delegation = ctx.act_as.as_ref().map(|value| &value.0);

    match authorize_delegated(ctx.actor(), action, object_type, delegation, Utc::now()) {
        Ok(gate) => {
            // An agent can only reach a delegable action through the grant, so
            // this is exactly the delegated case.
            if let Some(delegation) = delegation {
                if ctx.actor().kind == IdentityKind::Agent && delegable(action) {
                    security_audit(
                        state,
                        ctx,
                        "ACT_AS_DELEGATION_USED",
                        object_type,
                        object_id,
                        json!({
                            "delegation_id": delegation.id.to_string(),
                            "delegator_actor_id": delegation.delegator.id.to_string(),
                            "delegate_actor_id": delegation.delegate_actor_id.to_string(),
                            "action": action.as_str(),
                            "object_type": object_type,
                        }),
                    )
                    .await;
                }
            }

            // Final plan section 7.1: a person with an open qualification
            // finding may not approve anything until it is resolved.
            if qms_kernel::qualification::blocks_approval(action) {
                let qualification =
                    qualification::qualification_of(state, ctx.tenant_id(), ctx.actor_id()).await?;
                if qualification.is_blocked() {
                    let findings = qualification::findings_json(&qualification);
                    security_audit(
                        state,
                        ctx,
                        "SECURITY_QUALIFICATION_BLOCKED",
                        object_type,
                        object_id,
                        json!({
                            "action": action.as_str(),
                            "findings": findings,
                        }),
                    )
                    .await;
                    return Err(ApiError::conflict(
                        "ACTOR_QUALIFICATION_BLOCKED",
                        "an open qualification finding blocks this person from approving; it must be resolved first",
                    )
                    .with_details(json!({ "findings": findings })));
                }
            }

            Ok(gate)
        }
        Err(denial) => {
            if denial.requires_security_audit() {
                let audit_action = match denial {
                    Denial::AgentHighRiskRejected { .. } => "SECURITY_AGENT_G3_REJECTED",
                    _ => "SECURITY_DELEGATION_REJECTED",
                };
                security_audit(
                    state,
                    ctx,
                    audit_action,
                    object_type,
                    object_id,
                    json!({
                        "action": action.as_str(),
                        "reason": denial.message(),
                        "code": denial.code(),
                    }),
                )
                .await;
            }
            Err(denial_error(&denial))
        }
    }
}

/// Convenience wrapper so a handler can authorize with one call.
pub trait AuthorizeExt {
    fn authorize<'a>(
        &'a self,
        state: &'a AppState,
        action: Action,
        object_type: Option<&'a str>,
        object_id: Option<Uuid>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ApiResult<Gate>> + Send + 'a>>;
}

impl AuthorizeExt for ReqCtx {
    fn authorize<'a>(
        &'a self,
        state: &'a AppState,
        action: Action,
        object_type: Option<&'a str>,
        object_id: Option<Uuid>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ApiResult<Gate>> + Send + 'a>> {
        Box::pin(authorize_action(
            state,
            self,
            action,
            object_type,
            object_id,
        ))
    }
}

// --------------------------------------------------------------- body helpers

/// Parses the raw request body as JSON.
pub fn parse_body(bytes: &Bytes) -> ApiResult<Value> {
    if bytes.is_empty() {
        return Ok(Value::Object(serde_json::Map::new()));
    }
    serde_json::from_slice(bytes).map_err(|error| {
        ApiError::bad_request(
            "INVALID_JSON",
            format!("request body is not valid JSON: {error}"),
        )
    })
}

pub fn dry_run(body: &Value) -> bool {
    body.get("dry_run")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

pub fn field<'a>(body: &'a Value, key: &str) -> Option<&'a Value> {
    body.get(key).filter(|value| !value.is_null())
}

pub fn req_str(body: &Value, key: &str) -> ApiResult<String> {
    match field(body, key).and_then(Value::as_str) {
        Some(value) => Ok(value.to_string()),
        None => Err(ApiError::validation(format!(
            "`{key}` is required and must be a string"
        ))),
    }
}

pub fn opt_str(body: &Value, key: &str) -> Option<String> {
    field(body, key)
        .and_then(Value::as_str)
        .map(|value| value.to_string())
}

pub fn req_uuid(body: &Value, key: &str) -> ApiResult<Uuid> {
    let raw = req_str(body, key)?;
    parse_uuid(&raw, key)
}

pub fn opt_uuid(body: &Value, key: &str) -> ApiResult<Option<Uuid>> {
    match field(body, key).and_then(Value::as_str) {
        Some(raw) => parse_uuid(raw, key).map(Some),
        None => Ok(None),
    }
}

pub fn parse_uuid(raw: &str, key: &str) -> ApiResult<Uuid> {
    Uuid::parse_str(raw.trim()).map_err(|_| ApiError::validation(format!("`{key}` must be a UUID")))
}

pub fn req_datetime(body: &Value, key: &str) -> ApiResult<DateTime<Utc>> {
    let raw = req_str(body, key)?;
    parse_datetime(&raw, key)
}

pub fn opt_datetime(body: &Value, key: &str) -> ApiResult<Option<DateTime<Utc>>> {
    match field(body, key).and_then(Value::as_str) {
        Some(raw) => parse_datetime(raw, key).map(Some),
        None => Ok(None),
    }
}

pub fn parse_datetime(raw: &str, key: &str) -> ApiResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .map(|value| value.with_timezone(&Utc))
        .map_err(|_| ApiError::validation(format!("`{key}` must be an RFC 3339 timestamp")))
}

pub fn req_i64(body: &Value, key: &str) -> ApiResult<i64> {
    field(body, key)
        .and_then(Value::as_i64)
        .ok_or_else(|| ApiError::validation(format!("`{key}` is required and must be an integer")))
}

pub fn opt_i64(body: &Value, key: &str) -> Option<i64> {
    field(body, key).and_then(Value::as_i64)
}

pub fn opt_bool(body: &Value, key: &str) -> Option<bool> {
    field(body, key).and_then(Value::as_bool)
}

pub fn req_value(body: &Value, key: &str) -> ApiResult<Value> {
    field(body, key)
        .cloned()
        .ok_or_else(|| ApiError::validation(format!("`{key}` is required")))
}

/// Deserialises a typed list field such as `citations` or `evidence`.
pub fn req_list<T: serde::de::DeserializeOwned>(body: &Value, key: &str) -> ApiResult<Vec<T>> {
    let raw = field(body, key).cloned().unwrap_or(Value::Array(vec![]));
    serde_json::from_value(raw)
        .map_err(|error| ApiError::validation(format!("`{key}` is not a valid list: {error}")))
}

pub fn parse_evidence_refs(body: &Value, key: &str) -> ApiResult<Vec<EvidenceRef>> {
    req_list::<EvidenceRef>(body, key)
}

pub fn parse_citations(body: &Value, key: &str) -> ApiResult<Vec<Citation>> {
    req_list::<Citation>(body, key)
}

// ------------------------------------------------------------ response helpers

pub fn json_response(status: StatusCode, value: Value) -> Response {
    (status, Json(value)).into_response()
}

/// Renders one closure blocker with its stable machine readable code.
pub fn blocker_json(blocker: &ClosureBlocker) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("code".to_string(), json!(blocker.code()));
    map.insert("message".to_string(), json!(blocker.message()));
    match blocker {
        ClosureBlocker::MissingTest { code }
        | ClosureBlocker::AbnormalTest { code }
        | ClosureBlocker::UnreviewedTest { code }
        | ClosureBlocker::ExpiredTest { code } => {
            map.insert("test_code".to_string(), json!(code));
        }
        ClosureBlocker::StaleEvidence {
            evidence_id,
            age_seconds,
            max_age_seconds,
        } => {
            map.insert("evidence_id".to_string(), json!(evidence_id));
            map.insert("age_seconds".to_string(), json!(age_seconds));
            map.insert("max_age_seconds".to_string(), json!(max_age_seconds));
        }
        ClosureBlocker::ContainmentPending { action_id }
        | ClosureBlocker::ContainmentAcknowledgedUnverified { action_id }
        | ClosureBlocker::ContainmentFailed { action_id } => {
            map.insert("action_id".to_string(), json!(action_id));
        }
        ClosureBlocker::CapaNotEffective { capa_id } => {
            map.insert("capa_id".to_string(), json!(capa_id));
        }
        ClosureBlocker::SourceSyncUnreconciled {
            source_system,
            sync_run_id,
        } => {
            map.insert("source_system".to_string(), json!(source_system));
            map.insert("sync_run_id".to_string(), json!(sync_run_id));
        }
        ClosureBlocker::SourceNeverSynced { source_system } => {
            map.insert("source_system".to_string(), json!(source_system));
        }
        ClosureBlocker::SourceEvidenceStale {
            source_system,
            age_seconds,
            max_age_seconds,
        } => {
            map.insert("source_system".to_string(), json!(source_system));
            map.insert("age_seconds".to_string(), json!(age_seconds));
            map.insert("max_age_seconds".to_string(), json!(max_age_seconds));
        }
        ClosureBlocker::SourceContractNotReady {
            source_system,
            gaps,
        } => {
            map.insert("source_system".to_string(), json!(source_system));
            map.insert("gaps".to_string(), json!(gaps));
        }
        ClosureBlocker::CapaMissing | ClosureBlocker::EffectivenessReviewMissing => {}
    }
    Value::Object(map)
}

/// `?limit=N` for the read-only collection endpoints.
#[derive(Debug, Deserialize, Default)]
pub struct LimitQuery {
    pub limit: Option<i64>,
}

impl LimitQuery {
    pub fn resolved(&self, default: i64, maximum: i64) -> i64 {
        match self.limit {
            Some(value) if value > 0 => value.min(maximum),
            _ => default,
        }
    }
}

/// Generates a human readable business code with a random suffix.
pub fn business_code(prefix: &str) -> String {
    format!("{prefix}-{}", Uuid::new_v4().simple())
}
