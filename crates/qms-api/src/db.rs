//! Database helpers: tenant-scoped transactions, the append-only SM3 audit
//! chain and the transactional Outbox.
//!
//! Final plan section 5: the tenant is set per transaction from the
//! authenticated server-side context only. Row level security does the rest.

use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use qms_kernel::audit::{genesis_hash, AuditRecord};

/// A tenant-scoped transaction.
pub type Tx = Transaction<'static, Postgres>;

tokio::task_local! {
    /// The sites the current request may touch. Unset means the whole tenant.
    pub static ALLOWED_SITES: Vec<String>;
}

/// The site scope of the current request, if the request pinned one.
pub fn current_site_scope() -> Option<Vec<String>> {
    ALLOWED_SITES.try_with(|sites| sites.clone()).ok()
}

pub async fn validate_runtime_role(pool: &PgPool) -> ApiResult<()> {
    let unsafe_role: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM pg_roles r
             WHERE (pg_has_role(current_user, r.oid, 'MEMBER')
                    OR pg_has_role(session_user, r.oid, 'MEMBER'))
               AND (r.rolsuper OR r.rolbypassrls OR r.rolcreaterole OR r.rolreplication)
         ) OR EXISTS (
            SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')
               AND (pg_has_role(current_user, c.relowner, 'MEMBER')
                    OR pg_has_role(session_user, c.relowner, 'MEMBER'))
         )",
    )
    .fetch_one(pool)
    .await?;
    if unsafe_role {
        return Err(ApiError::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "UNSAFE_DATABASE_ROLE",
            "runtime database role must not own tables or be able to bypass RLS",
        ));
    }
    let unsafe_schema: bool = sqlx::query_scalar(
        "SELECT EXISTS (
            SELECT 1 FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace
             WHERE n.nspname = 'public' AND c.relkind IN ('r', 'p')
               AND c.relname NOT IN ('_sqlx_migrations', 'object_contracts')
               AND (NOT c.relrowsecurity OR NOT c.relforcerowsecurity
                    OR NOT EXISTS (SELECT 1 FROM pg_policy p WHERE p.polrelid = c.oid))
         ) OR has_table_privilege(current_user, 'public.tenants', 'INSERT,UPDATE,DELETE,TRUNCATE')
           OR has_table_privilege(current_user, 'public.object_contracts', 'INSERT,UPDATE,DELETE,TRUNCATE')",
    )
    .fetch_one(pool)
    .await?;
    if unsafe_schema {
        return Err(ApiError::new(
            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
            "UNSAFE_DATABASE_SCHEMA",
            "runtime database schema must enforce RLS and protect platform metadata",
        ));
    }
    Ok(())
}

/// Opens a transaction and pins the RLS tenant and site context. Both come from
/// the authenticated server-side context only.
pub async fn begin_tenant(pool: &PgPool, tenant_id: Uuid) -> ApiResult<Tx> {
    let mut tx = begin_tenant_context(pool, tenant_id).await?;
    let active: bool = sqlx::query_scalar("SELECT qms_tenant_is_active()")
        .fetch_one(&mut *tx)
        .await?;
    if !active {
        return Err(ApiError::forbidden(
            "TENANT_INACTIVE",
            "the enterprise is not active",
        ));
    }
    Ok(tx)
}

pub(crate) async fn begin_tenant_context(pool: &PgPool, tenant_id: Uuid) -> ApiResult<Tx> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
        .bind(tenant_id.to_string())
        .execute(&mut *tx)
        .await?;
    let sites = current_site_scope().unwrap_or_default().join(",");
    sqlx::query("SELECT set_config('app.allowed_sites', $1, true)")
        .bind(sites)
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// The fields of one audit record.
#[derive(Clone, Debug)]
pub struct AuditParams {
    pub tenant_id: Uuid,
    pub actor_kind: String,
    pub actor_id: Uuid,
    pub action: String,
    pub category: String,
    pub object_type: Option<String>,
    pub object_id: Option<Uuid>,
    pub request_id: Option<Uuid>,
    pub correlation_id: Option<Uuid>,
    pub payload: Value,
}

impl AuditParams {
    pub fn new(
        tenant_id: Uuid,
        actor_kind: impl Into<String>,
        actor_id: Uuid,
        action: impl Into<String>,
        category: impl Into<String>,
        payload: Value,
    ) -> Self {
        Self {
            tenant_id,
            actor_kind: actor_kind.into(),
            actor_id,
            action: action.into(),
            category: category.into(),
            object_type: None,
            object_id: None,
            request_id: None,
            correlation_id: None,
            payload,
        }
    }

    pub fn object(mut self, object_type: impl Into<String>, object_id: Uuid) -> Self {
        self.object_type = Some(object_type.into());
        self.object_id = Some(object_id);
        self
    }

    pub fn request(mut self, request_id: Option<Uuid>) -> Self {
        self.request_id = request_id;
        self
    }
}

/// Appends one record to the tenant's SM3 chain.
///
/// The append is serialized with a transaction-scoped advisory lock so that
/// concurrent writers cannot fork the chain.
pub async fn append_audit(tx: &mut Tx, params: AuditParams) -> ApiResult<Uuid> {
    sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1, 0))")
        .bind(format!("omni-qms-audit:{}", params.tenant_id))
        .execute(&mut **tx)
        .await?;

    let previous = sqlx::query(
        "SELECT seq, record_hash FROM audit_records
          WHERE tenant_id = $1 ORDER BY seq DESC LIMIT 1",
    )
    .bind(params.tenant_id)
    .fetch_optional(&mut **tx)
    .await?;

    let (seq, prev_hash) = match previous {
        Some(row) => {
            let seq: i64 = row.get("seq");
            let hash: String = row.get("record_hash");
            (seq + 1, hash)
        }
        None => (1, genesis_hash(params.tenant_id)),
    };

    let record = AuditRecord::new(
        params.tenant_id,
        seq,
        Utc::now(),
        params.actor_kind,
        params.actor_id,
        params.action,
        params.category,
        params.object_type,
        params.object_id,
        params.request_id,
        params.correlation_id,
        params.payload,
        prev_hash,
    )
    .map_err(|error| ApiError::internal(format!("audit record is not canonicalisable: {error}")))?;

    sqlx::query(
        "INSERT INTO audit_records
            (id, tenant_id, seq, occurred_at, actor_kind, actor_id, action, category,
             object_type, object_id, request_id, correlation_id, payload, prev_hash, record_hash)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)",
    )
    .bind(record.id)
    .bind(record.tenant_id)
    .bind(record.seq)
    .bind(record.occurred_at)
    .bind(&record.actor_kind)
    .bind(record.actor_id)
    .bind(&record.action)
    .bind(&record.category)
    .bind(&record.object_type)
    .bind(record.object_id)
    .bind(record.request_id)
    .bind(record.correlation_id)
    .bind(&record.payload)
    .bind(&record.prev_hash)
    .bind(&record.record_hash)
    .execute(&mut **tx)
    .await?;

    Ok(record.id)
}

/// Builds a CloudEvents 1.0 envelope.
pub fn cloudevent(event_type: &str, tenant_id: Uuid, subject: &str, data: Value) -> Value {
    json!({
        "specversion": "1.0",
        "id": Uuid::new_v4().to_string(),
        "source": "omni-qms",
        "type": event_type,
        "subject": subject,
        "time": Utc::now().to_rfc3339(),
        "tenantid": tenant_id.to_string(),
        "datacontenttype": "application/json",
        "data": data,
    })
}

/// Writes a CloudEvent into the transactional Outbox.
pub async fn insert_outbox(tx: &mut Tx, tenant_id: Uuid, event: Value) -> ApiResult<Uuid> {
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO outbox_messages (id, tenant_id, cloudevent, status)
         VALUES ($1, $2, $3, 'PENDING')",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(&event)
    .execute(&mut **tx)
    .await?;
    Ok(id)
}

/// Applies the platform migrations to the connected database.
pub async fn run_migrations(pool: &PgPool) -> Result<(), sqlx::migrate::MigrateError> {
    sqlx::migrate!("../../migrations").run(pool).await
}

/// Reads the whole tenant chain in ascending sequence order.
pub async fn load_chain(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<Vec<AuditRecord>> {
    let rows = sqlx::query(
        "SELECT id, tenant_id, seq, occurred_at, actor_kind, actor_id, action, category,
                object_type, object_id, request_id, correlation_id, payload, prev_hash, record_hash
           FROM audit_records
          WHERE tenant_id = $1
          ORDER BY seq ASC",
    )
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?;

    let mut records = Vec::with_capacity(rows.len());
    for row in rows {
        records.push(AuditRecord {
            id: row.get("id"),
            tenant_id: row.get("tenant_id"),
            seq: row.get("seq"),
            occurred_at: row.get::<DateTime<Utc>, _>("occurred_at"),
            actor_kind: row.get("actor_kind"),
            actor_id: row.get("actor_id"),
            action: row.get("action"),
            category: row.get("category"),
            object_type: row.get("object_type"),
            object_id: row.get("object_id"),
            request_id: row.get("request_id"),
            correlation_id: row.get("correlation_id"),
            payload: row.get("payload"),
            prev_hash: row.get("prev_hash"),
            record_hash: row.get("record_hash"),
        });
    }
    Ok(records)
}
