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
use crate::db::{append_audit, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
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
