//! Development and test seeding.
//!
//! Everything created here is clearly synthetic development data. It is only
//! ever applied to a database that the operator explicitly points the seeder
//! at, and every seeded actor is flagged `is_demo` so that production mode can
//! refuse it.

use std::fmt;

use serde_json::{json, Value};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use crate::auth::{hash_password, hash_password_random};
use qms_kernel::audit::{genesis_hash, AuditRecord};
use qms_kernel::canonical::sm3_hex;
use qms_kernel::objects;

/// The identifiers and credentials the seeder must create.
#[derive(Clone, Debug)]
pub struct SeedOptions {
    pub tenant_a: Uuid,
    pub tenant_b: Uuid,
    pub qa_actor_id: Uuid,
    pub agent_actor_id: Uuid,
    pub source_actor_id: Uuid,
    pub source_b_actor_id: Uuid,
    pub source_b_systems: Vec<String>,
    pub director_actor_id: Uuid,
    pub operator_actor_id: Uuid,
    pub operator_email: String,
    pub operator_password: String,
    pub tenant_b_actor_id: Uuid,
    pub qa_email: String,
    pub qa_password: String,
    pub director_email: String,
    pub director_password: String,
    pub tenant_b_email: String,
    pub tenant_b_password: String,
    pub source_systems: Vec<String>,
}

/// Why seeding failed.
#[derive(Debug)]
pub enum SeedError {
    Database(sqlx::Error),
    Password(String),
    Canonical(String),
}

impl fmt::Display for SeedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SeedError::Database(error) => write!(f, "database error while seeding: {error}"),
            SeedError::Password(message) => write!(f, "password error while seeding: {message}"),
            SeedError::Canonical(message) => write!(f, "canonicalisation error: {message}"),
        }
    }
}

impl std::error::Error for SeedError {}

impl From<sqlx::Error> for SeedError {
    fn from(error: sqlx::Error) -> Self {
        SeedError::Database(error)
    }
}

struct ActorSeed<'a> {
    id: Uuid,
    tenant_id: Uuid,
    kind: &'a str,
    display_name: &'a str,
    email: Option<&'a str>,
    max_gate: &'a str,
    roles: &'a [&'a str],
    allowed_source_systems: &'a [String],
}

async fn insert_actor(pool: &PgPool, actor: &ActorSeed<'_>) -> Result<(), SeedError> {
    sqlx::query(
        "INSERT INTO actors
            (id, tenant_id, kind, display_name, email, max_gate, roles,
             allowed_source_systems, is_demo, active)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,true,true)",
    )
    .bind(actor.id)
    .bind(actor.tenant_id)
    .bind(actor.kind)
    .bind(actor.display_name)
    .bind(actor.email)
    .bind(actor.max_gate)
    .bind(
        actor
            .roles
            .iter()
            .map(|r| (*r).to_string())
            .collect::<Vec<_>>(),
    )
    .bind(actor.allowed_source_systems)
    .execute(pool)
    .await?;
    Ok(())
}

async fn insert_credential(
    pool: &PgPool,
    tenant_id: Uuid,
    actor_id: Uuid,
    password: &str,
) -> Result<(), SeedError> {
    let hash = hash_password(password, actor_id.as_bytes())
        .map_err(|error| SeedError::Password(error.message))?;
    let signing_hash =
        hash_password_random(password).map_err(|error| SeedError::Password(error.message))?;
    sqlx::query(
        "INSERT INTO auth_credentials
            (actor_id, tenant_id, password_hash, signing_password_hash, algorithm)
         VALUES ($1, $2, $3, $4, 'argon2id')",
    )
    .bind(actor_id)
    .bind(tenant_id)
    .bind(hash)
    .bind(signing_hash)
    .execute(pool)
    .await?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_document(
    pool: &PgPool,
    id: Uuid,
    tenant_id: Uuid,
    doc_no: &str,
    title: &str,
    version: &str,
    status: &str,
    category: &str,
    applicable: bool,
    applicable_from: Option<chrono::DateTime<chrono::Utc>>,
    applicable_until: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<(), SeedError> {
    let content_hash = sm3_hex(format!("{doc_no}:{version}:{title}").as_bytes());
    sqlx::query(
        "INSERT INTO controlled_documents
            (id, tenant_id, doc_no, title, version, status, category, content_hash,
             applicable, applicable_from, applicable_until, effective_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(id)
    .bind(tenant_id)
    .bind(doc_no)
    .bind(title)
    .bind(version)
    .bind(status)
    .bind(category)
    .bind(content_hash)
    .bind(applicable)
    .bind(applicable_from)
    .bind(applicable_until)
    .bind(applicable_from)
    .execute(pool)
    .await?;
    Ok(())
}

async fn insert_genesis(pool: &PgPool, tenant_id: Uuid) -> Result<(), SeedError> {
    let record = AuditRecord::new(
        tenant_id,
        1,
        chrono::Utc::now(),
        "SYSTEM".to_string(),
        tenant_id,
        "TENANT_GENESIS".to_string(),
        "SYSTEM".to_string(),
        None,
        None,
        None,
        None,
        json!({
            "note": "genesis record of the tenant SM3 audit chain",
            "tenant_id": tenant_id.to_string(),
            "synthetic": true,
        }),
        genesis_hash(tenant_id),
    )
    .map_err(|error| SeedError::Canonical(error.to_string()))?;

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
    .execute(pool)
    .await?;
    Ok(())
}

async fn insert_object_contracts(pool: &PgPool) -> Result<(), SeedError> {
    for contract in objects::registry() {
        let source_systems: Value = json!(contract.source_systems);
        let states: Value = json!(contract.states);
        let transitions: Value = json!(contract
            .transitions
            .iter()
            .map(|(from, to)| json!({"from": from, "to": to}))
            .collect::<Vec<_>>());
        let required_fields: Value = json!(contract.required_fields);
        let traits: Value = json!(contract.traits);
        let schema = (contract.schema)();

        sqlx::query(
            "INSERT INTO object_contracts
                (name, version, description, workflow_status, source_systems, states,
                 initial_state, transitions, required_fields, traits, schema)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
        )
        .bind(contract.name)
        .bind(contract.version)
        .bind(contract.description)
        .bind(contract.workflow_status.as_str())
        .bind(source_systems)
        .bind(states)
        .bind(contract.initial_state)
        .bind(transitions)
        .bind(required_fields)
        .bind(traits)
        .bind(schema)
        .execute(pool)
        .await?;
    }
    Ok(())
}

/// Applies the synthetic development seed.
pub async fn seed(pool: &PgPool, options: &SeedOptions) -> Result<(), SeedError> {
    // Tenants.
    for (id, code, name) in [
        (
            options.tenant_a,
            "SYNTH-A",
            "Synthetic Tenant A (development only)",
        ),
        (
            options.tenant_b,
            "SYNTH-B",
            "Synthetic Tenant B (development only)",
        ),
    ] {
        sqlx::query(
            "INSERT INTO tenants (id, code, name, status, is_demo) VALUES ($1,$2,$3,'ACTIVE',true)",
        )
        .bind(id)
        .bind(code)
        .bind(name)
        .execute(pool)
        .await?;
    }

    // Actors.
    let systems = options.source_systems.clone();
    let actors = [
        ActorSeed {
            id: options.qa_actor_id,
            tenant_id: options.tenant_a,
            kind: "HUMAN",
            display_name: "Synthetic QA Manager",
            email: Some(options.qa_email.as_str()),
            max_gate: "G3",
            roles: &["QA_MANAGER"],
            allowed_source_systems: &systems,
        },
        ActorSeed {
            id: options.director_actor_id,
            tenant_id: options.tenant_a,
            kind: "HUMAN",
            display_name: "Synthetic Quality Director",
            email: Some(options.director_email.as_str()),
            max_gate: "G3",
            roles: &["QUALITY_DIRECTOR"],
            allowed_source_systems: &systems,
        },
        ActorSeed {
            id: options.operator_actor_id,
            tenant_id: options.tenant_a,
            kind: "HUMAN",
            display_name: "Synthetic Operator",
            email: Some(options.operator_email.as_str()),
            max_gate: "G2",
            roles: &["OPERATOR"],
            allowed_source_systems: &systems,
        },
        ActorSeed {
            id: options.agent_actor_id,
            tenant_id: options.tenant_a,
            kind: "AGENT",
            display_name: "Synthetic Drafting Agent",
            email: None,
            max_gate: "G1",
            roles: &["AI_AGENT"],
            allowed_source_systems: &[],
        },
        ActorSeed {
            id: options.source_actor_id,
            tenant_id: options.tenant_a,
            kind: "SYSTEM",
            display_name: "Synthetic Source System Connector",
            email: None,
            max_gate: "G2",
            roles: &["SOURCE_SYSTEM"],
            allowed_source_systems: &systems,
        },
        ActorSeed {
            id: options.source_b_actor_id,
            tenant_id: options.tenant_a,
            kind: "SYSTEM",
            display_name: "Synthetic Enterprise Source Connector",
            email: None,
            max_gate: "G2",
            roles: &["SOURCE_SYSTEM"],
            allowed_source_systems: &options.source_b_systems,
        },
        ActorSeed {
            id: options.tenant_b_actor_id,
            tenant_id: options.tenant_b,
            kind: "HUMAN",
            display_name: "Synthetic Tenant B QA Manager",
            email: Some(options.tenant_b_email.as_str()),
            max_gate: "G3",
            roles: &["QA_MANAGER"],
            allowed_source_systems: &systems,
        },
    ];
    for actor in &actors {
        insert_actor(pool, actor).await?;
    }

    // Credentials.
    insert_credential(
        pool,
        options.tenant_a,
        options.qa_actor_id,
        &options.qa_password,
    )
    .await?;
    insert_credential(
        pool,
        options.tenant_a,
        options.director_actor_id,
        &options.director_password,
    )
    .await?;
    insert_credential(
        pool,
        options.tenant_a,
        options.operator_actor_id,
        &options.operator_password,
    )
    .await?;
    insert_credential(
        pool,
        options.tenant_b,
        options.tenant_b_actor_id,
        &options.tenant_b_password,
    )
    .await?;

    // Controlled documents. Only the effective version is citable.
    let from = chrono::Utc::now() - chrono::Duration::days(365);
    let until = chrono::Utc::now() + chrono::Duration::days(365);
    insert_document(
        pool,
        Uuid::from_u128(0xdddd_0000_0000_0000_0000_0000_0000_0001),
        options.tenant_a,
        "SOP-QA-001",
        "Synthetic cold chain control procedure",
        "1.0",
        "EFFECTIVE",
        "QA",
        true,
        Some(from),
        Some(until),
    )
    .await?;
    insert_document(
        pool,
        Uuid::from_u128(0xdddd_0000_0000_0000_0000_0000_0000_0002),
        options.tenant_a,
        "SOP-QA-002",
        "Synthetic superseded cold chain procedure",
        "0.9",
        "SUPERSEDED",
        "QA",
        false,
        Some(from),
        Some(chrono::Utc::now() - chrono::Duration::days(30)),
    )
    .await?;
    insert_document(
        pool,
        Uuid::from_u128(0xdddd_0000_0000_0000_0000_0000_0000_0003),
        options.tenant_a,
        "SOP-QA-003",
        "Synthetic draft procedure",
        "0.1",
        "DRAFT",
        "QA",
        false,
        None,
        None,
    )
    .await?;
    insert_document(
        pool,
        Uuid::from_u128(0xeeee_0000_0000_0000_0000_0000_0000_0001),
        options.tenant_b,
        "SOP-QB-001",
        "Synthetic tenant B procedure",
        "1.0",
        "EFFECTIVE",
        "QA",
        true,
        Some(from),
        Some(until),
    )
    .await?;

    insert_object_contracts(pool).await?;

    insert_genesis(pool, options.tenant_a).await?;
    insert_genesis(pool, options.tenant_b).await?;

    Ok(())
}

/// Reads back the number of seeded actors. Used by the admin binary.
pub async fn count_actors(pool: &PgPool) -> Result<i64, sqlx::Error> {
    let row = sqlx::query("SELECT count(*) AS total FROM actors")
        .fetch_one(pool)
        .await?;
    Ok(row.get("total"))
}
