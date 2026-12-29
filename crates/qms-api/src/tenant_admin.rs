//! Privileged tenant admission and credential maintenance for `qms-admin`.
//!
//! This module is not an HTTP control surface. Every mutation verifies the
//! database principal, uses an explicit administrative transaction (including
//! for inactive tenants), and appends evidence in that same transaction. It
//! never deletes tenant data or returns password/token material.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::auth::{hash_password, hash_token};
use crate::crypto::{sso_secret_aad, SecretCipher};
use crate::db::{append_audit, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::sites::validate_site_code;
use crate::sso::SsoProviderKind;
use qms_kernel::gate::Gate;

/// Machine credentials must expire within 30 days; rotation is explicit.
pub const MAX_MACHINE_TOKEN_TTL_SECONDS: i64 = 30 * 24 * 60 * 60;

/// Secrets are borrowed inputs, deliberately neither `Debug` nor serializable.
pub struct CreateTenant<'a> {
    pub company_name: &'a str,
    pub tenant_code: &'a str,
    pub admin_email: &'a str,
    pub admin_name: &'a str,
    pub password: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct CreatedTenant {
    pub tenant_id: Uuid,
    pub admin_actor_id: Uuid,
}

/// Roles and gate must be explicitly approved by the privileged operator.
/// Identity administration does not imply any quality approval authority.
pub struct CreateActor<'a> {
    pub tenant_id: Uuid,
    pub name: &'a str,
    pub email: &'a str,
    pub kind: &'a str,
    pub max_gate: &'a str,
    pub roles: &'a [String],
    pub source_systems: &'a [String],
    pub password: Option<&'a str>,
}

fn field<'a>(value: &'a str, name: &str) -> ApiResult<&'a str> {
    let value = value.trim();
    if value.is_empty() || value.len() > 1024 || value.chars().any(char::is_control) {
        return Err(ApiError::validation(format!(
            "{name} must be nonblank bounded text"
        )));
    }
    Ok(value)
}

fn email(value: &str) -> ApiResult<String> {
    let value = field(value, "email")?;
    let Some((local, domain)) = value.split_once('@') else {
        return Err(ApiError::validation(
            "email must contain a local part and domain",
        ));
    };
    if local.is_empty()
        || domain.is_empty()
        || domain.contains('@')
        || value.chars().any(char::is_whitespace)
    {
        return Err(ApiError::validation("email is invalid"));
    }
    Ok(value.to_lowercase())
}

fn validate_password(value: &str) -> ApiResult<()> {
    if value.trim().is_empty() || value.chars().count() < 8 || value.len() > 1024 {
        return Err(ApiError::validation(
            "an initial password of at least 8 characters must be supplied through the environment",
        ));
    }
    Ok(())
}

fn identifiers(values: &[String], name: &str) -> ApiResult<Vec<String>> {
    let mut result = Vec::with_capacity(values.len());
    if values.len() > 128 {
        return Err(ApiError::validation(format!("too many {name}")));
    }
    for value in values {
        let value = field(value, name)?;
        // The kernel/FDE owns the vocabulary, not this maintenance module.
        if value.contains(',') {
            return Err(ApiError::validation(format!(
                "{name} entries must not contain commas"
            )));
        }
        if !result.iter().any(|existing| existing == value) {
            result.push(value.to_string());
        }
    }
    Ok(result)
}

/// Do not relay database details that may disclose credential hashes or values.
fn database_error(error: sqlx::Error) -> ApiError {
    if error
        .as_database_error()
        .is_some_and(|e| e.is_unique_violation())
    {
        ApiError::conflict(
            "ADMIN_DUPLICATE",
            "a tenant, actor or credential already exists",
        )
    } else {
        ApiError::internal("tenant administration database operation failed")
    }
}

/// FORCE RLS means table ownership alone is not sufficient for this CLI.
/// A separate superuser/BYPASSRLS maintenance principal is required; never
/// change roles or connection configuration to obtain it.
async fn begin_admin(pool: &PgPool, tenant_id: Uuid) -> ApiResult<(Tx, String)> {
    let mut tx = pool.begin().await.map_err(database_error)?;
    let row = sqlx::query(
        "SELECT current_user::text AS database_role,
                (r.rolsuper OR r.rolbypassrls) AS privileged,
                (current_user = 'qms_app' OR session_user = 'qms_app') AS runtime_role
           FROM pg_roles r WHERE r.rolname = current_user",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(database_error)?;
    if row.get::<bool, _>("runtime_role") || !row.get::<bool, _>("privileged") {
        return Err(ApiError::forbidden(
            "PRIVILEGED_ADMIN_REQUIRED",
            "use a separate privileged QMS_ADMIN_DATABASE_URL, not the runtime app role",
        ));
    }
    let principal: String = row.get("database_role");
    sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
        .bind(tenant_id.to_string())
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    sqlx::query("SELECT set_config('app.allowed_sites', '', true)")
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    Ok((tx, principal))
}

async fn audit(tx: &mut Tx, principal: &str, mut params: AuditParams) -> ApiResult<()> {
    params.payload["database_role"] = json!(principal);
    params.payload["via"] = json!("QMS_ADMIN_CLI");
    append_audit(tx, params)
        .await
        .map_err(|_| ApiError::internal("tenant administration audit append failed"))?;
    Ok(())
}

/// Administrative operations have no tenant actor identity. Record a SYSTEM
/// maintenance identity plus the verified database principal, not a fabricated
/// human approval or an implicit quality role grant.
fn audit_params(tenant_id: Uuid, action: &str, payload: Value) -> AuditParams {
    AuditParams::new(
        tenant_id,
        "SYSTEM",
        Uuid::nil(),
        action,
        "SECURITY",
        payload,
    )
}

async fn lock_tenant(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<(String, bool)> {
    let row = sqlx::query("SELECT status, is_demo FROM tenants WHERE id = $1 FOR UPDATE")
        .bind(tenant_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(database_error)?
        .ok_or_else(|| ApiError::not_found("TENANT_NOT_FOUND", "the tenant does not exist"))?;
    Ok((row.get("status"), row.get("is_demo")))
}

fn require_active(status: &str) -> ApiResult<()> {
    if status != "ACTIVE" {
        return Err(ApiError::forbidden(
            "TENANT_INACTIVE",
            "the tenant is not active",
        ));
    }
    Ok(())
}

async fn insert_actor(tx: &mut Tx, actor_id: Uuid, actor: &CreateActor<'_>) -> ApiResult<()> {
    let name = field(actor.name, "name")?;
    let email = email(actor.email)?;
    let gate = Gate::parse(actor.max_gate)
        .ok_or_else(|| ApiError::validation("max-gate must be G0, G1, G2 or G3"))?;
    match actor.kind {
        "HUMAN" => validate_password(actor.password.ok_or_else(|| {
            ApiError::validation("QMS_INITIAL_ACTOR_PASSWORD is required for a HUMAN")
        })?)?,
        "AGENT" | "SYSTEM" => {
            let ceiling = if actor.kind == "AGENT" {
                Gate::G1
            } else {
                Gate::G2
            };
            if gate > ceiling {
                return Err(ApiError::validation(
                    "AGENT is limited to G1 and SYSTEM to G2; G3 is human only",
                ));
            }
            if actor.password.is_some() {
                return Err(ApiError::validation(
                    "machine actors must not have password credentials",
                ));
            }
            if actor.roles.iter().any(|role| role.trim() == "TENANT_ADMIN") {
                return Err(ApiError::validation(
                    "TENANT_ADMIN is a HUMAN identity administration role",
                ));
            }
        }
        _ => return Err(ApiError::validation("kind must be HUMAN, AGENT or SYSTEM")),
    }
    let roles = identifiers(actor.roles, "roles")?;
    let source_systems = identifiers(actor.source_systems, "source-systems")?;
    sqlx::query(
        "INSERT INTO actors
         (id, tenant_id, kind, display_name, email, max_gate, roles, allowed_source_systems, is_demo, active)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, false, true)",
    )
    .bind(actor_id)
    .bind(actor.tenant_id)
    .bind(actor.kind)
    .bind(name)
    .bind(email)
    .bind(gate.as_str())
    .bind(roles)
    .bind(source_systems)
    .execute(&mut **tx)
    .await
    .map_err(database_error)?;
    if let Some(password) = actor.password {
        let password_hash = hash_password(password, actor_id.as_bytes())?;
        sqlx::query(
            "INSERT INTO auth_credentials (actor_id, tenant_id, password_hash, algorithm)
             VALUES ($1, $2, $3, 'argon2id')",
        )
        .bind(actor_id)
        .bind(actor.tenant_id)
        .bind(password_hash)
        .execute(&mut **tx)
        .await
        .map_err(database_error)?;
    }
    Ok(())
}

async fn audit_actor(
    tx: &mut Tx,
    principal: &str,
    actor_id: Uuid,
    actor: &CreateActor<'_>,
) -> ApiResult<()> {
    audit(
        tx,
        principal,
        audit_params(
            actor.tenant_id,
            "ACTOR_CREATED",
            json!({
                "actor_id": actor_id, "kind": actor.kind, "max_gate": actor.max_gate,
                "roles": identifiers(actor.roles, "roles")?,
                "source_systems": identifiers(actor.source_systems, "source-systems")?,
            }),
        )
        .object("ACTOR", actor_id),
    )
    .await
}

/// Atomically admit a non-demo enterprise and its G0 identity administrator.
pub async fn create_tenant(pool: &PgPool, request: CreateTenant<'_>) -> ApiResult<CreatedTenant> {
    let created = CreatedTenant {
        tenant_id: Uuid::new_v4(),
        admin_actor_id: Uuid::new_v4(),
    };
    let (mut tx, principal) = begin_admin(pool, created.tenant_id).await?;
    let company_name = field(request.company_name, "company-name")?;
    let tenant_code = field(request.tenant_code, "tenant-code")?;
    validate_password(request.password)?;
    sqlx::query(
        "INSERT INTO tenants (id, code, name, status, is_demo)
         VALUES ($1, $2, $3, 'ACTIVE', false)",
    )
    .bind(created.tenant_id)
    .bind(tenant_code)
    .bind(company_name)
    .execute(&mut *tx)
    .await
    .map_err(database_error)?;
    let roles = vec!["TENANT_ADMIN".to_string()];
    let actor = CreateActor {
        tenant_id: created.tenant_id,
        name: request.admin_name,
        email: request.admin_email,
        kind: "HUMAN",
        max_gate: "G0",
        roles: &roles,
        source_systems: &[],
        password: Some(request.password),
    };
    insert_actor(&mut tx, created.admin_actor_id, &actor).await?;
    audit(
        &mut tx,
        &principal,
        audit_params(created.tenant_id, "TENANT_CREATED", json!({
            "company_name": company_name, "tenant_code": tenant_code,
            "status": "ACTIVE", "is_demo": false, "initial_admin_actor_id": created.admin_actor_id,
        })).object("TENANT", created.tenant_id),
    ).await?;
    audit_actor(&mut tx, &principal, created.admin_actor_id, &actor).await?;
    tx.commit().await.map_err(database_error)?;
    Ok(created)
}

/// Create only the explicitly requested kind, gate, roles and source scope.
pub async fn create_actor(pool: &PgPool, actor: CreateActor<'_>) -> ApiResult<Uuid> {
    let (mut tx, principal) = begin_admin(pool, actor.tenant_id).await?;
    let (status, _) = lock_tenant(&mut tx, actor.tenant_id).await?;
    require_active(&status)?;
    let actor_id = Uuid::new_v4();
    insert_actor(&mut tx, actor_id, &actor).await?;
    audit_actor(&mut tx, &principal, actor_id, &actor).await?;
    tx.commit().await.map_err(database_error)?;
    Ok(actor_id)
}

/// ACTIVE <-> SUSPENDED, SUSPENDED -> ARCHIVED; ARCHIVED is terminal.
/// Revocation is permanent: reactivation never resurrects old credentials.
pub async fn set_tenant_status(
    pool: &PgPool,
    tenant_id: Uuid,
    status: &str,
    reason: &str,
) -> ApiResult<()> {
    let (mut tx, principal) = begin_admin(pool, tenant_id).await?;
    let reason = field(reason, "reason")?;
    if !matches!(status, "ACTIVE" | "SUSPENDED" | "ARCHIVED") {
        return Err(ApiError::validation(
            "status must be ACTIVE, SUSPENDED or ARCHIVED",
        ));
    }
    let (previous, _) = lock_tenant(&mut tx, tenant_id).await?;
    if !matches!(
        (previous.as_str(), status),
        ("ACTIVE", "SUSPENDED") | ("SUSPENDED", "ACTIVE") | ("SUSPENDED", "ARCHIVED")
    ) {
        return Err(ApiError::conflict(
            "TENANT_STATUS_TRANSITION_DENIED",
            "the tenant status transition is not allowed",
        ));
    }
    sqlx::query("UPDATE tenants SET status = $2 WHERE id = $1")
        .bind(tenant_id)
        .bind(status)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    let mut revoked_sessions = 0;
    let mut revoked_machine_credentials = 0;
    if status != "ACTIVE" {
        revoked_sessions = sqlx::query(
            "UPDATE sessions SET revoked_at = now() WHERE tenant_id = $1 AND revoked_at IS NULL",
        )
        .bind(tenant_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
        revoked_machine_credentials = sqlx::query(
            "UPDATE machine_credentials SET revoked_at = now()
             WHERE tenant_id = $1 AND revoked_at IS NULL",
        )
        .bind(tenant_id)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?
        .rows_affected();
    }
    audit(
        &mut tx,
        &principal,
        audit_params(tenant_id, "TENANT_STATUS_CHANGED", json!({
            "previous_status": previous, "status": status, "reason": reason,
            "revoked_sessions": revoked_sessions, "revoked_machine_credentials": revoked_machine_credentials,
        })).object("TENANT", tenant_id),
    ).await?;
    tx.commit().await.map_err(database_error)?;
    Ok(())
}

/// Stores only `auth::hash_token` of the operator-injected random secret.
/// The unique hash persists after revocation, so an old secret cannot be reused.
pub async fn issue_machine_token(
    pool: &PgPool,
    tenant_id: Uuid,
    actor_id: Uuid,
    expires_in_seconds: i64,
    token: &str,
) -> ApiResult<Uuid> {
    let (mut tx, principal) = begin_admin(pool, tenant_id).await?;
    if !(1..=MAX_MACHINE_TOKEN_TTL_SECONDS).contains(&expires_in_seconds) {
        return Err(ApiError::validation(
            "expires-in-seconds must be positive and at most 2592000 (30 days)",
        ));
    }
    if token.chars().count() < 32
        || token.len() > 4096
        || token.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(ApiError::validation("QMS_MACHINE_TOKEN must be a random secret of at least 32 characters without whitespace"));
    }
    let (status, tenant_demo) = lock_tenant(&mut tx, tenant_id).await?;
    require_active(&status)?;
    let row = sqlx::query(
        "SELECT kind, max_gate, active, is_demo FROM actors
         WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(tenant_id)
    .bind(actor_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(database_error)?
    .ok_or_else(|| {
        ApiError::not_found("ACTOR_NOT_FOUND", "the actor does not belong to the tenant")
    })?;
    let kind: String = row.get("kind");
    let max_gate: String = row.get("max_gate");
    let gate = Gate::parse(&max_gate);
    let allowed_gate = match kind.as_str() {
        "AGENT" => gate.is_some_and(|g| g <= Gate::G1),
        "SYSTEM" => gate.is_some_and(|g| g <= Gate::G2),
        _ => false,
    };
    if tenant_demo
        || row.get::<bool, _>("is_demo")
        || !row.get::<bool, _>("active")
        || !allowed_gate
    {
        return Err(ApiError::forbidden(
            "MACHINE_ACTOR_REQUIRED",
            "machine credentials require a non-demo active AGENT (up to G1) or SYSTEM (up to G2)",
        ));
    }
    let credential_id = Uuid::new_v4();
    let expires_at: DateTime<Utc> = sqlx::query_scalar(
        "INSERT INTO machine_credentials (id, tenant_id, actor_id, token_hash, expires_at)
         VALUES ($1, $2, $3, $4, now() + $5::bigint * interval '1 second') RETURNING expires_at",
    )
    .bind(credential_id)
    .bind(tenant_id)
    .bind(actor_id)
    .bind(hash_token(token))
    .bind(expires_in_seconds)
    .fetch_one(&mut *tx)
    .await
    .map_err(database_error)?;
    audit(
        &mut tx,
        &principal,
        audit_params(
            tenant_id,
            "MACHINE_TOKEN_ISSUED",
            json!({
                "actor_id": actor_id, "credential_id": credential_id, "kind": kind,
                "expires_at": expires_at.to_rfc3339(),
            }),
        )
        .object("MACHINE_CREDENTIAL", credential_id),
    )
    .await?;
    tx.commit().await.map_err(database_error)?;
    Ok(credential_id)
}

/// Explicit tenant/actor join prevents cross-tenant revocation even for a
/// maintenance principal that bypasses RLS. Revocation works while suspended.
pub async fn revoke_machine_token(
    pool: &PgPool,
    tenant_id: Uuid,
    credential_id: Uuid,
    reason: &str,
) -> ApiResult<()> {
    let (mut tx, principal) = begin_admin(pool, tenant_id).await?;
    let reason = field(reason, "reason")?;
    lock_tenant(&mut tx, tenant_id).await?;
    let row = sqlx::query(
        "SELECT c.actor_id, c.revoked_at, a.kind FROM machine_credentials c
         JOIN actors a ON a.tenant_id = c.tenant_id AND a.id = c.actor_id
         WHERE c.tenant_id = $1 AND c.id = $2 FOR UPDATE OF c, a",
    )
    .bind(tenant_id)
    .bind(credential_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(database_error)?
    .ok_or_else(|| {
        ApiError::not_found(
            "MACHINE_CREDENTIAL_NOT_FOUND",
            "the machine credential does not belong to the tenant and actor",
        )
    })?;
    if !matches!(row.get::<String, _>("kind").as_str(), "AGENT" | "SYSTEM") {
        return Err(ApiError::conflict(
            "MACHINE_ACTOR_REQUIRED",
            "the credential actor is not a machine",
        ));
    }
    if row.get::<Option<DateTime<Utc>>, _>("revoked_at").is_some() {
        return Err(ApiError::conflict(
            "MACHINE_CREDENTIAL_REVOKED",
            "the machine credential is already revoked",
        ));
    }
    let actor_id: Uuid = row.get("actor_id");
    sqlx::query(
        "UPDATE machine_credentials SET revoked_at = now()
         WHERE tenant_id = $1 AND actor_id = $2 AND id = $3 AND revoked_at IS NULL",
    )
    .bind(tenant_id)
    .bind(actor_id)
    .bind(credential_id)
    .execute(&mut *tx)
    .await
    .map_err(database_error)?;
    audit(
        &mut tx,
        &principal,
        audit_params(
            tenant_id,
            "MACHINE_TOKEN_REVOKED",
            json!({
                "actor_id": actor_id, "credential_id": credential_id, "reason": reason,
            }),
        )
        .object("MACHINE_CREDENTIAL", credential_id),
    )
    .await?;
    tx.commit().await.map_err(database_error)?;
    Ok(())
}

// ------------------------------------------------ standalone CLI provisioning

pub struct InitStandalone<'a> {
    pub company_name: &'a str,
    pub tenant_code: &'a str,
    pub admin_email: &'a str,
    pub admin_name: &'a str,
    pub password: &'a str,
    pub display_name: Option<&'a str>,
    pub short_name: Option<&'a str>,
    pub subtitle: Option<&'a str>,
    pub logo_badge: Option<&'a str>,
    pub default_site_code: &'a str,
    pub default_site_name: &'a str,
}

#[derive(Debug, Clone, Copy)]
pub struct StandaloneInitialized {
    pub tenant_id: Uuid,
    pub admin_actor_id: Uuid,
    pub default_site_id: Uuid,
}

pub struct SetBranding<'a> {
    pub tenant_id: Uuid,
    pub display_name: Option<&'a str>,
    pub short_name: Option<&'a str>,
    pub subtitle: Option<&'a str>,
    pub logo_badge: Option<&'a str>,
}

pub struct UpsertSite<'a> {
    pub tenant_id: Uuid,
    pub code: &'a str,
    pub name: &'a str,
    pub short_name: Option<&'a str>,
    pub status: &'a str,
}

pub struct ConfigureSso<'a> {
    pub tenant_id: Uuid,
    pub provider: &'a str,
    pub enabled: bool,
    pub display_name: Option<&'a str>,
    pub client_id: &'a str,
    pub client_secret: &'a str,
    pub corp_id: Option<&'a str>,
    pub agent_id: Option<&'a str>,
    pub encryption_key_b64: &'a str,
    pub api_base_url: Option<&'a str>,
}

fn opt_trimmed(value: Option<&str>, name: &str, max_len: usize) -> ApiResult<Option<String>> {
    match value {
        None => Ok(None),
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else if trimmed.chars().count() > max_len || trimmed.chars().any(char::is_control) {
                Err(ApiError::validation(format!(
                    "{name} must be at most {max_len} printable characters"
                )))
            } else {
                Ok(Some(trimmed.to_string()))
            }
        }
    }
}

/// Atomically initializes a standalone single-tenant deployment with enterprise
/// branding, a default factory site, and the initial `TENANT_ADMIN` account.
pub async fn init_standalone(
    pool: &PgPool,
    request: InitStandalone<'_>,
) -> ApiResult<StandaloneInitialized> {
    let tenant_id = Uuid::new_v4();
    let admin_actor_id = Uuid::new_v4();
    let default_site_id = Uuid::new_v4();
    let (mut tx, principal) = begin_admin(pool, tenant_id).await?;

    let company_name = field(request.company_name, "company-name")?;
    let tenant_code = field(request.tenant_code, "tenant-code")?;
    let site_code = validate_site_code(request.default_site_code)?;
    let site_name = field(request.default_site_name, "default-site-name")?;
    validate_password(request.password)?;

    let display_name = opt_trimmed(request.display_name, "display-name", 120)?
        .or_else(|| Some(company_name.to_string()));
    let short_name = opt_trimmed(request.short_name, "short-name", 48)?;
    let subtitle = opt_trimmed(request.subtitle, "subtitle", 160)?;
    let logo_badge = opt_trimmed(request.logo_badge, "logo-badge", 16)?;

    sqlx::query("LOCK TABLE tenants IN EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    let populated: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tenants)")
        .fetch_one(&mut *tx)
        .await
        .map_err(database_error)?;
    if populated {
        return Err(ApiError::conflict(
            "STANDALONE_ALREADY_INITIALIZED",
            "standalone initialization requires an empty instance",
        ));
    }

    sqlx::query(
        "INSERT INTO tenants (id, code, name, status, is_demo)
         VALUES ($1, $2, $3, 'ACTIVE', false)",
    )
    .bind(tenant_id)
    .bind(tenant_code)
    .bind(company_name)
    .execute(&mut *tx)
    .await
    .map_err(database_error)?;

    sqlx::query(
        "INSERT INTO tenant_branding (tenant_id, display_name, short_name, subtitle, logo_badge)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(tenant_id)
    .bind(&display_name)
    .bind(&short_name)
    .bind(&subtitle)
    .bind(&logo_badge)
    .execute(&mut *tx)
    .await
    .map_err(database_error)?;

    sqlx::query(
        "INSERT INTO sites (id, tenant_id, code, name, status)
         VALUES ($1, $2, $3, $4, 'ACTIVE')",
    )
    .bind(default_site_id)
    .bind(tenant_id)
    .bind(&site_code)
    .bind(site_name)
    .execute(&mut *tx)
    .await
    .map_err(database_error)?;

    let roles = vec!["TENANT_ADMIN".to_string()];
    let actor = CreateActor {
        tenant_id,
        name: request.admin_name,
        email: request.admin_email,
        kind: "HUMAN",
        max_gate: "G0",
        roles: &roles,
        source_systems: &[],
        password: Some(request.password),
    };
    insert_actor(&mut tx, admin_actor_id, &actor).await?;

    audit(
        &mut tx,
        &principal,
        audit_params(
            tenant_id,
            "STANDALONE_INITIALIZED",
            json!({
                "company_name": company_name,
                "tenant_code": tenant_code,
                "display_name": display_name,
                "default_site_code": site_code,
                "initial_admin_actor_id": admin_actor_id,
            }),
        )
        .object("TENANT", tenant_id),
    )
    .await?;

    tx.commit().await.map_err(database_error)?;
    Ok(StandaloneInitialized {
        tenant_id,
        admin_actor_id,
        default_site_id,
    })
}

/// Creates a human or machine actor with optional `site_scope` and optional SSO-only mode.
pub async fn create_actor_scoped(
    pool: &PgPool,
    actor: CreateActor<'_>,
    site_scope: &[String],
    sso_only: bool,
) -> ApiResult<Uuid> {
    let (mut tx, principal) = begin_admin(pool, actor.tenant_id).await?;
    let (status, _) = lock_tenant(&mut tx, actor.tenant_id).await?;
    require_active(&status)?;
    let mut validated_sites = Vec::with_capacity(site_scope.len());
    for code in site_scope {
        let valid = validate_site_code(code)?;
        if !validated_sites.iter().any(|s| s == &valid) {
            validated_sites.push(valid);
        }
    }

    let actor_id = Uuid::new_v4();
    if actor.kind == "HUMAN" && sso_only {
        let name = field(actor.name, "name")?;
        let email = email(actor.email)?;
        let gate = Gate::parse(actor.max_gate)
            .ok_or_else(|| ApiError::validation("max-gate must be G0, G1, G2 or G3"))?;
        let roles = identifiers(actor.roles, "roles")?;
        let source_systems = identifiers(actor.source_systems, "source-systems")?;
        sqlx::query(
            "INSERT INTO actors
             (id, tenant_id, kind, display_name, email, max_gate, roles,
              allowed_source_systems, site_scope, is_demo, active)
             VALUES ($1, $2, 'HUMAN', $3, $4, $5, $6, $7, $8, false, true)",
        )
        .bind(actor_id)
        .bind(actor.tenant_id)
        .bind(name)
        .bind(email)
        .bind(gate.as_str())
        .bind(&roles)
        .bind(&source_systems)
        .bind(&validated_sites)
        .execute(&mut *tx)
        .await
        .map_err(database_error)?;
    } else {
        insert_actor(&mut tx, actor_id, &actor).await?;
        if !validated_sites.is_empty() {
            sqlx::query("UPDATE actors SET site_scope = $3 WHERE tenant_id = $1 AND id = $2")
                .bind(actor.tenant_id)
                .bind(actor_id)
                .bind(&validated_sites)
                .execute(&mut *tx)
                .await
                .map_err(database_error)?;
        }
    }

    audit(
        &mut tx,
        &principal,
        audit_params(
            actor.tenant_id,
            "ACTOR_CREATED",
            json!({
                "actor_id": actor_id,
                "kind": actor.kind,
                "max_gate": actor.max_gate,
                "roles": identifiers(actor.roles, "roles")?,
                "source_systems": identifiers(actor.source_systems, "source-systems")?,
                "site_scope": validated_sites,
                "sso_only": sso_only,
            }),
        )
        .object("ACTOR", actor_id),
    )
    .await?;

    tx.commit().await.map_err(database_error)?;
    Ok(actor_id)
}

/// Upserts `tenant_branding` for a tenant via `qms-admin`.
pub async fn set_branding(pool: &PgPool, request: SetBranding<'_>) -> ApiResult<()> {
    let (mut tx, principal) = begin_admin(pool, request.tenant_id).await?;
    lock_tenant(&mut tx, request.tenant_id).await?;
    let display_name = opt_trimmed(request.display_name, "display-name", 120)?;
    let short_name = opt_trimmed(request.short_name, "short-name", 48)?;
    let subtitle = opt_trimmed(request.subtitle, "subtitle", 160)?;
    let logo_badge = opt_trimmed(request.logo_badge, "logo-badge", 16)?;

    sqlx::query(
        "INSERT INTO tenant_branding (tenant_id, display_name, short_name, subtitle, logo_badge, updated_at)
         VALUES ($1, $2, $3, $4, $5, now())
         ON CONFLICT (tenant_id) DO UPDATE
            SET display_name = EXCLUDED.display_name,
                short_name = EXCLUDED.short_name,
                subtitle = EXCLUDED.subtitle,
                logo_badge = EXCLUDED.logo_badge,
                updated_at = now()",
    )
    .bind(request.tenant_id)
    .bind(&display_name)
    .bind(&short_name)
    .bind(&subtitle)
    .bind(&logo_badge)
    .execute(&mut *tx)
    .await
    .map_err(database_error)?;

    audit(
        &mut tx,
        &principal,
        audit_params(
            request.tenant_id,
            "TENANT_BRANDING_UPDATED",
            json!({
                "display_name": display_name,
                "short_name": short_name,
                "subtitle": subtitle,
                "logo_badge": logo_badge,
            }),
        )
        .object("TENANT_BRANDING", request.tenant_id),
    )
    .await?;

    tx.commit().await.map_err(database_error)?;
    Ok(())
}

/// Creates or updates a factory/site row via `qms-admin`.
pub async fn upsert_site(pool: &PgPool, request: UpsertSite<'_>) -> ApiResult<Uuid> {
    let (mut tx, principal) = begin_admin(pool, request.tenant_id).await?;
    let (status, _) = lock_tenant(&mut tx, request.tenant_id).await?;
    require_active(&status)?;
    let code = validate_site_code(request.code)?;
    let name = field(request.name, "name")?;
    let short_name = opt_trimmed(request.short_name, "short-name", 64)?;
    let site_status = request.status.trim().to_ascii_uppercase();
    if !matches!(site_status.as_str(), "ACTIVE" | "INACTIVE") {
        return Err(ApiError::validation("status must be ACTIVE or INACTIVE"));
    }

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO sites (id, tenant_id, code, name, short_name, status, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, now())
         ON CONFLICT (tenant_id, code) DO UPDATE
            SET name = EXCLUDED.name,
                short_name = EXCLUDED.short_name,
                status = EXCLUDED.status,
                updated_at = now()
         RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(request.tenant_id)
    .bind(&code)
    .bind(name)
    .bind(&short_name)
    .bind(&site_status)
    .fetch_one(&mut *tx)
    .await
    .map_err(database_error)?;

    audit(
        &mut tx,
        &principal,
        audit_params(
            request.tenant_id,
            "SITE_UPSERTED",
            json!({ "code": code, "name": name, "status": site_status }),
        )
        .object("SITE", id),
    )
    .await?;

    tx.commit().await.map_err(database_error)?;
    Ok(id)
}

/// Configures an encrypted SSO provider via `qms-admin`.
pub async fn configure_sso(pool: &PgPool, request: ConfigureSso<'_>) -> ApiResult<Uuid> {
    let (mut tx, principal) = begin_admin(pool, request.tenant_id).await?;
    let (status, _) = lock_tenant(&mut tx, request.tenant_id).await?;
    require_active(&status)?;

    let kind = SsoProviderKind::parse(request.provider)
        .ok_or_else(|| ApiError::validation("provider must be DINGTALK, FEISHU, or WECOM"))?;
    let client_id = field(request.client_id, "client-id")?;
    let client_secret = field(request.client_secret, "QMS_SSO_CLIENT_SECRET")?;
    let display_name = opt_trimmed(request.display_name, "display-name", 64)?
        .unwrap_or_else(|| kind.default_display_name().to_string());
    let corp_id = opt_trimmed(request.corp_id, "corp-id", 256)?;
    let agent_id = opt_trimmed(request.agent_id, "agent-id", 128)?;
    if kind == SsoProviderKind::WeCom && request.enabled && agent_id.is_none() {
        return Err(ApiError::validation(
            "WeCom SSO requires --agent-id when enabled",
        ));
    }

    let extra_config = match request.api_base_url {
        Some(base) => json!({"api_base_url": base}),
        None => json!({}),
    };
    crate::sso::validate_provider_extra(kind, &extra_config)?;
    let cipher =
        SecretCipher::from_base64(request.encryption_key_b64).map_err(ApiError::validation)?;
    let aad = sso_secret_aad(request.tenant_id, kind.as_db_str());
    let (secret_enc, secret_nonce) = cipher.encrypt(&aad, client_secret.as_bytes())?;

    let id: Uuid = sqlx::query_scalar(
        "INSERT INTO sso_providers
            (id, tenant_id, provider, enabled, display_name, client_id,
             client_secret_enc, client_secret_nonce, corp_id, agent_id, extra_config, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, now())
         ON CONFLICT (tenant_id, provider) DO UPDATE
            SET enabled = EXCLUDED.enabled,
                display_name = EXCLUDED.display_name,
                client_id = EXCLUDED.client_id,
                client_secret_enc = EXCLUDED.client_secret_enc,
                client_secret_nonce = EXCLUDED.client_secret_nonce,
                corp_id = EXCLUDED.corp_id,
                agent_id = EXCLUDED.agent_id,
                extra_config = EXCLUDED.extra_config,
                updated_at = now()
         RETURNING id",
    )
    .bind(Uuid::new_v4())
    .bind(request.tenant_id)
    .bind(kind.as_db_str())
    .bind(request.enabled)
    .bind(&display_name)
    .bind(client_id)
    .bind(&secret_enc)
    .bind(&secret_nonce)
    .bind(&corp_id)
    .bind(&agent_id)
    .bind(&extra_config)
    .fetch_one(&mut *tx)
    .await
    .map_err(database_error)?;

    audit(
        &mut tx,
        &principal,
        audit_params(
            request.tenant_id,
            "SSO_PROVIDER_UPDATED",
            json!({
                "provider": kind.as_db_str(),
                "enabled": request.enabled,
                "client_id": client_id,
                "corp_id": corp_id,
                "agent_id": agent_id,
            }),
        )
        .object("SSO_PROVIDER", id),
    )
    .await?;

    tx.commit().await.map_err(database_error)?;
    Ok(id)
}
