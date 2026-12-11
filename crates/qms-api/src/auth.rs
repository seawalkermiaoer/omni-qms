//! Authentication and server-side identity resolution.
//!
//! Human login is qualified by enterprise name and returns an opaque session
//! token. Stored machine token hashes resolve tenant-bound Agent/System actors;
//! fixed environment tokens are restricted to demo mode. The tenant and actor
//! are **never** read from caller-controlled headers.

use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use chrono::{DateTime, Duration, Utc};
use serde_json::json;
use sqlx::{postgres::PgRow, Row};
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams};
use crate::error::{ApiError, ApiResult};
use crate::state::AppState;
use qms_kernel::canonical::sm3_hex;
use qms_kernel::gate::{Actor, Gate, IdentityKind};

/// The authenticated server-side context for one request.
#[derive(Clone, Debug)]
pub struct AuthContext {
    pub actor: Actor,
    pub tenant_id: Uuid,
    pub session_id: Option<Uuid>,
    pub via: &'static str,
    /// The sites this actor covers. Empty means the whole tenant.
    pub site_scope: Vec<String>,
}

impl AuthContext {
    pub fn actor(&self) -> &Actor {
        &self.actor
    }
}

/// Hashes an opaque token for storage. The raw token is never persisted.
pub fn hash_token(token: &str) -> String {
    sm3_hex(token.as_bytes())
}

/// Generates a fresh opaque session token.
pub fn generate_session_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// Hashes a password with Argon2id using an explicit, reproducible salt.
pub fn hash_password(password: &str, salt_material: &[u8]) -> ApiResult<String> {
    let salt = SaltString::encode_b64(salt_material)
        .map_err(|error| ApiError::internal(format!("password salt is invalid: {error}")))?;
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map(|hash| hash.to_string())
        .map_err(|error| ApiError::internal(format!("password hashing failed: {error}")))
}

/// Verifies a password against a stored Argon2id hash.
pub fn verify_password(hash: &str, password: &str) -> bool {
    match PasswordHash::new(hash) {
        Ok(parsed) => Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok(),
        Err(_) => false,
    }
}

fn identity_kind(value: &str) -> ApiResult<IdentityKind> {
    match value {
        "HUMAN" => Ok(IdentityKind::Human),
        "AGENT" => Ok(IdentityKind::Agent),
        "SYSTEM" => Ok(IdentityKind::System),
        other => Err(ApiError::internal(format!("unknown identity kind {other}"))),
    }
}

pub(crate) fn build_actor(
    id: Uuid,
    tenant_id: Uuid,
    kind: &str,
    display_name: String,
    max_gate: &str,
    roles: Vec<String>,
    allowed_source_systems: Vec<String>,
) -> ApiResult<Actor> {
    Ok(Actor {
        id,
        tenant_id,
        kind: identity_kind(kind)?,
        display_name,
        roles,
        max_gate: Gate::parse(max_gate)
            .ok_or_else(|| ApiError::internal(format!("unknown gate {max_gate}")))?,
        allowed_source_systems,
    })
}

/// Checks current actor and tenant state on every credential resolution.
fn validate_identity(state: &AppState, row: &PgRow) -> ApiResult<()> {
    if row.get::<String, _>("tenant_status") != "ACTIVE" {
        return Err(ApiError::unauthorized(
            "TENANT_INACTIVE",
            "the tenant is not active",
        ));
    }
    if !row.get::<bool, _>("active") {
        return Err(ApiError::unauthorized(
            "ACTOR_INACTIVE",
            "the actor is not active",
        ));
    }
    let config = state.config();
    if row.get::<bool, _>("is_demo") && (config.is_production() || !config.allow_seeded_demo) {
        return Err(ApiError::unauthorized(
            "DEMO_CREDENTIAL_REJECTED",
            "seeded demo credentials are rejected in production mode",
        ));
    }
    Ok(())
}

fn invalid_credentials() -> ApiError {
    ApiError::unauthorized(
        "INVALID_CREDENTIALS",
        "the company, email or password is not correct",
    )
}

/// Loads a fixed server-side actor inside its own tenant context.
async fn load_fixed_actor(
    state: &AppState,
    actor_id: Uuid,
    tenant_id: Uuid,
    expected_kind: IdentityKind,
) -> ApiResult<(Actor, Vec<String>)> {
    let mut tx = begin_tenant(state.pool(), tenant_id)
        .await
        .map_err(|error| {
            if error.code == "TENANT_INACTIVE" {
                ApiError::unauthorized("TENANT_INACTIVE", "the tenant is not active")
            } else {
                error
            }
        })?;
    let row = sqlx::query(
        "SELECT a.id, a.tenant_id, a.kind, a.display_name, a.max_gate, a.roles,
                a.allowed_source_systems, a.site_scope, a.active,
                (a.is_demo OR t.is_demo) AS is_demo, t.status AS tenant_status
           FROM actors a JOIN tenants t ON t.id = a.tenant_id
          WHERE a.id = $1 AND a.tenant_id = $2",
    )
    .bind(actor_id)
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| ApiError::unauthorized("UNAUTHENTICATED", "the fixed actor does not exist"))?;

    validate_identity(state, &row)?;
    let kind: String = row.get("kind");
    if identity_kind(&kind)? != expected_kind {
        return Err(ApiError::unauthorized(
            "UNAUTHENTICATED",
            "the fixed actor has an unexpected identity kind",
        ));
    }

    let actor = build_actor(
        row.get("id"),
        row.get("tenant_id"),
        &kind,
        row.get("display_name"),
        &row.get::<String, _>("max_gate"),
        row.get("roles"),
        row.get("allowed_source_systems"),
    )?;
    let site_scope: Vec<String> = row.get("site_scope");
    tx.commit().await?;
    Ok((actor, site_scope))
}

/// Resolves a bearer token into a server-side identity.
pub async fn resolve_token(state: &AppState, token: &str) -> ApiResult<AuthContext> {
    let config = state.config();

    // Fixed tokens are demo credentials even if their actor mapping is missing.
    // Reject them before any stored machine/session hash can be considered.
    if (config.is_production() || !config.allow_seeded_demo)
        && [
            config.agent_token.as_deref(),
            config.source_token.as_deref(),
            config.source_b_token.as_deref(),
        ]
        .contains(&Some(token))
    {
        return Err(ApiError::unauthorized(
            "DEMO_CREDENTIAL_REJECTED",
            "seeded demo tokens are rejected in production mode",
        ));
    }

    if let (Some(agent_token), Some(actor_id), Some(tenant_id)) = (
        config.agent_token.as_deref(),
        config.agent_actor_id,
        config.agent_tenant_id,
    ) {
        if agent_token == token {
            let (actor, site_scope) =
                load_fixed_actor(state, actor_id, tenant_id, IdentityKind::Agent).await?;
            return Ok(AuthContext {
                actor,
                tenant_id,
                session_id: None,
                via: "AGENT_TOKEN",
                site_scope,
            });
        }
    }

    if let (Some(source_token), Some(actor_id), Some(tenant_id)) = (
        config.source_token.as_deref(),
        config.source_actor_id,
        config.source_tenant_id,
    ) {
        if source_token == token {
            let (actor, site_scope) =
                load_fixed_actor(state, actor_id, tenant_id, IdentityKind::System).await?;
            return Ok(AuthContext {
                actor,
                tenant_id,
                session_id: None,
                via: "SOURCE_TOKEN",
                site_scope,
            });
        }
    }

    if let (Some(source_b_token), Some(actor_id), Some(tenant_id)) = (
        config.source_b_token.as_deref(),
        config.source_b_actor_id,
        config.source_b_tenant_id,
    ) {
        if source_b_token == token {
            let (actor, site_scope) =
                load_fixed_actor(state, actor_id, tenant_id, IdentityKind::System).await?;
            return Ok(AuthContext {
                actor,
                tenant_id,
                session_id: None,
                via: "SOURCE_B_TOKEN",
                site_scope,
            });
        }
    }

    // Hash once; raw machine/session tokens never enter a database query.
    let token_hash = hash_token(token);
    if let Some(row) = sqlx::query("SELECT * FROM qms_machine_resolve($1)")
        .bind(&token_hash)
        .fetch_optional(state.pool())
        .await?
    {
        validate_identity(state, &row)?;
        let tenant_id: Uuid = row.get("tenant_id");
        let actor = build_actor(
            row.get("actor_id"),
            tenant_id,
            &row.get::<String, _>("kind"),
            row.get("display_name"),
            &row.get::<String, _>("max_gate"),
            row.get("roles"),
            row.get("allowed_source_systems"),
        )?;
        return Ok(AuthContext {
            actor,
            tenant_id,
            session_id: None,
            via: "MACHINE_TOKEN",
            site_scope: row.get("site_scope"),
        });
    }

    // Otherwise the token must be an opaque human session token.
    let row = sqlx::query("SELECT * FROM qms_session_resolve($1)")
        .bind(&token_hash)
        .fetch_optional(state.pool())
        .await?
        .ok_or_else(|| {
            ApiError::unauthorized("UNAUTHENTICATED", "the session token is not valid")
        })?;

    let expires_at: DateTime<Utc> = row.get("expires_at");
    if expires_at <= Utc::now() {
        return Err(ApiError::unauthorized(
            "UNAUTHENTICATED",
            "the session has expired",
        ));
    }
    validate_identity(state, &row)?;

    let tenant_id: Uuid = row.get("tenant_id");
    let actor = build_actor(
        row.get("actor_id"),
        tenant_id,
        &row.get::<String, _>("kind"),
        row.get("display_name"),
        &row.get::<String, _>("max_gate"),
        row.get("roles"),
        row.get("allowed_source_systems"),
    )?;

    Ok(AuthContext {
        actor,
        tenant_id,
        session_id: Some(row.get("session_id")),
        via: "SESSION",
        site_scope: row.get("site_scope"),
    })
}

/// The result of a successful human login.
pub struct LoginOutcome {
    pub token: String,
    pub expires_at: DateTime<Utc>,
    pub actor: Actor,
    pub session_id: Uuid,
}

/// Authenticates a human by enterprise name, email and password.
pub async fn login(
    state: &AppState,
    company_name: &str,
    email: &str,
    password: &str,
) -> ApiResult<LoginOutcome> {
    let company_name = company_name.trim();
    let email = email.trim();
    if company_name.is_empty() || email.is_empty() || password.is_empty() {
        return Err(invalid_credentials());
    }
    let row = sqlx::query("SELECT * FROM qms_login_lookup($1, $2)")
        .bind(company_name)
        .bind(email)
        .fetch_optional(state.pool())
        .await?
        .ok_or_else(invalid_credentials)?;

    // Verify before disclosing demo/inactive state. Never try another tenant.
    let password_hash: String = row.get("password_hash");
    if !verify_password(&password_hash, password) {
        return Err(invalid_credentials());
    }
    validate_identity(state, &row)?;

    let tenant_id: Uuid = row.get("tenant_id");
    let actor = build_actor(
        row.get("actor_id"),
        tenant_id,
        &row.get::<String, _>("kind"),
        row.get("display_name"),
        &row.get::<String, _>("max_gate"),
        row.get("roles"),
        row.get("allowed_source_systems"),
    )?;

    let token = generate_session_token();
    let token_hash = hash_token(&token);
    let expires_at = Utc::now() + Duration::seconds(state.config().session_ttl_seconds);
    let session_id = Uuid::new_v4();

    let mut tx = begin_tenant(state.pool(), tenant_id).await?;
    sqlx::query(
        "INSERT INTO sessions (id, tenant_id, actor_id, token_hash, issued_at, expires_at)
         VALUES ($1, $2, $3, $4, now(), $5)",
    )
    .bind(session_id)
    .bind(tenant_id)
    .bind(actor.id)
    .bind(&token_hash)
    .bind(expires_at)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            tenant_id,
            actor.kind.as_str(),
            actor.id,
            "SESSION_CREATED",
            "SECURITY",
            json!({"via": "PASSWORD", "expires_at": expires_at.to_rfc3339()}),
        )
        .object("SESSION", session_id),
    )
    .await?;

    tx.commit().await?;

    Ok(LoginOutcome {
        token,
        expires_at,
        actor,
        session_id,
    })
}

/// Re-authenticates a human actor before an electronic signature.
pub async fn verify_actor_password(
    state: &AppState,
    tenant_id: Uuid,
    actor_id: Uuid,
    password: &str,
) -> ApiResult<()> {
    let mut tx = begin_tenant(state.pool(), tenant_id).await?;
    let row = sqlx::query(
        "SELECT password_hash FROM auth_credentials WHERE actor_id = $1 AND tenant_id = $2",
    )
    .bind(actor_id)
    .bind(tenant_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.rollback().await.ok();

    let row = row.ok_or_else(|| {
        ApiError::unauthorized(
            "SIGNATURE_PASSWORD_INVALID",
            "the signing password could not be verified",
        )
    })?;
    let hash: String = row.get("password_hash");
    if verify_password(&hash, password) {
        Ok(())
    } else {
        Err(ApiError::unauthorized(
            "SIGNATURE_PASSWORD_INVALID",
            "the signing password is not correct",
        ))
    }
}

/// Renders an actor for the HTTP surface.
pub fn actor_json(actor: &Actor) -> serde_json::Value {
    json!({
        "id": actor.id,
        "tenant_id": actor.tenant_id,
        "kind": actor.kind.as_str(),
        "display_name": actor.display_name,
        "roles": actor.roles,
        "max_gate": actor.max_gate.as_str(),
        "allowed_source_systems": actor.allowed_source_systems,
    })
}
