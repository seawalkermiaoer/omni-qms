//! Source system ingestion, versioned evidence and corrections.
//!
//! The platform never writes to a source system database. Every ingested fact
//! becomes an append-only version; a correction appends a new version and never
//! overwrites signed evidence.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, cloudevent, insert_outbox, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    dry_run, json_response, opt_str, opt_uuid, parse_body, parse_uuid, req_datetime, req_str,
    req_value, AuthorizeExt, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::canonical::digest_value;
use qms_kernel::gate::{assert_source_system_allowed, Action};
use qms_kernel::source::{
    validate_correction, validate_fact, AffectedObject, CorrectionInput, ImpactAssessment,
    SourceError, SourceFact,
};

// ------------------------------------------------------------------- helpers

fn source_error(error: &SourceError) -> ApiError {
    ApiError::unprocessable(error.code(), error.message())
}

fn canonical_error(error: qms_kernel::canonical::CanonicalError) -> ApiError {
    ApiError::unprocessable("PAYLOAD_NOT_CANONICALISABLE", error.to_string())
}

fn source_record_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "source_system": row.get::<String, _>("source_system"),
        "source_record_id": row.get::<String, _>("source_record_id"),
        "version": row.get::<i32, _>("current_version"),
        "current_version": row.get::<i32, _>("current_version"),
        "site_id": row.get::<String, _>("site_id"),
        "object_type": row.get::<Option<String>, _>("object_type"),
        "object_id": row.get::<Option<Uuid>, _>("object_id"),
        "latest_payload_hash": row.get::<String, _>("latest_payload_hash"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
        "updated_at": row.get::<DateTime<Utc>, _>("updated_at"),
    })
}

fn source_version_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "source_record_id": row.get::<Uuid, _>("source_record_id"),
        "version": row.get::<i32, _>("version"),
        "source_version": row.get::<String, _>("source_version"),
        "occurred_at": row.get::<DateTime<Utc>, _>("occurred_at"),
        "ingested_at": row.get::<DateTime<Utc>, _>("ingested_at"),
        "unit": row.get::<String, _>("unit"),
        "payload": row.get::<Value, _>("payload"),
        "payload_hash": row.get::<String, _>("payload_hash"),
        "sync_run_id": row.get::<String, _>("sync_run_id"),
        "correction_reason": row.get::<Option<String>, _>("correction_reason"),
        "impact_assessment": row.get::<Option<Value>, _>("impact_assessment"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
    })
}

async fn load_source_record(
    tx: &mut Tx,
    tenant_id: Uuid,
    id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    sqlx::query("SELECT * FROM source_records WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "SOURCE_RECORD_NOT_FOUND",
                "the source record does not exist",
            )
        })
}

/// Links a source record to a quality event when the payload names one.
async fn link_to_event(
    tx: &mut Tx,
    tenant_id: Uuid,
    object_type: Option<&str>,
    object_id: Option<Uuid>,
    source_record_id: Uuid,
    reason: &str,
) -> ApiResult<()> {
    if object_type != Some("QUALITY_EVENT") {
        return Ok(());
    }
    let Some(event_id) = object_id else {
        return Ok(());
    };
    sqlx::query(
        "INSERT INTO quality_event_source_links
            (tenant_id, event_id, source_record_id, link_reason)
         SELECT $1, $2, $3, $4
          WHERE EXISTS (SELECT 1 FROM quality_events WHERE tenant_id = $1 AND id = $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(tenant_id)
    .bind(event_id)
    .bind(source_record_id)
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

// ------------------------------------------------------------------ ingestion

/// `POST /api/v1/source-records`
pub async fn create_source_record(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(
        &state,
        Action::RecordSourceFact,
        Some("SOURCE_RECORD"),
        None,
    )
    .await?;

    let source_system = req_str(&payload, "source_system")?;
    let source_record_id = req_str(&payload, "source_record_id")?;
    let source_version = req_str(&payload, "source_version")?;
    let site_id = req_str(&payload, "site_id")?;
    let occurred_at = req_datetime(&payload, "occurred_at")?;
    let unit = req_str(&payload, "unit")?;
    let sync_run_id = req_str(&payload, "sync_run_id")?;
    let fact_payload = req_value(&payload, "payload")?;
    let object_type = opt_str(&payload, "object_type");
    let object_id = opt_uuid(&payload, "object_id")?;
    let is_dry_run = dry_run(&payload);

    let payload_hash = digest_value(&fact_payload).map_err(canonical_error)?;

    let fact = SourceFact {
        source_system: source_system.clone(),
        source_record_id: source_record_id.clone(),
        source_version: source_version.clone(),
        site_id: site_id.clone(),
        occurred_at,
        ingested_at: Utc::now(),
        unit: unit.clone(),
        payload: fact_payload.clone(),
        payload_hash: payload_hash.clone(),
        sync_run_id: sync_run_id.clone(),
    };
    validate_fact(&fact).map_err(|error| source_error(&error))?;

    // Only after the envelope is valid does the source-system binding apply.
    assert_source_system_allowed(ctx.actor(), &source_system)
        .map_err(|denial| crate::routes::denial_error(&denial))?;

    let record_id = Uuid::new_v4();
    let version_id = Uuid::new_v4();
    let ingested_at = Utc::now();

    let rendered = json!({
        "id": record_id,
        "tenant_id": ctx.tenant_id(),
        "source_system": source_system,
        "source_record_id": source_record_id,
        "version": 1,
        "source_version": source_version,
        "site_id": site_id,
        "object_type": object_type,
        "object_id": object_id,
        "payload": fact_payload,
        "payload_hash": payload_hash,
        "occurred_at": occurred_at,
        "ingested_at": ingested_at,
        "unit": unit,
        "sync_run_id": sync_run_id,
        "dry_run": is_dry_run,
    });

    if is_dry_run {
        return Ok(json_response(StatusCode::OK, rendered));
    }

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;

    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM source_records
          WHERE tenant_id = $1 AND source_system = $2 AND source_record_id = $3",
    )
    .bind(ctx.tenant_id())
    .bind(&source_system)
    .bind(&source_record_id)
    .fetch_optional(&mut *tx)
    .await?;
    if existing.is_some() {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "SOURCE_RECORD_ALREADY_EXISTS",
            "this source record has already been ingested; use a correction instead",
        ));
    }

    sqlx::query(
        "INSERT INTO source_records
            (id, tenant_id, source_system, source_record_id, current_version, site_id,
             object_type, object_id, latest_payload_hash)
         VALUES ($1,$2,$3,$4,1,$5,$6,$7,$8)",
    )
    .bind(record_id)
    .bind(ctx.tenant_id())
    .bind(&source_system)
    .bind(&source_record_id)
    .bind(&site_id)
    .bind(&object_type)
    .bind(object_id)
    .bind(&payload_hash)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO source_record_versions
            (id, tenant_id, source_record_id, version, source_version, occurred_at,
             ingested_at, unit, payload, payload_hash, sync_run_id, created_by_actor)
         VALUES ($1,$2,$3,1,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(version_id)
    .bind(ctx.tenant_id())
    .bind(record_id)
    .bind(&source_version)
    .bind(occurred_at)
    .bind(ingested_at)
    .bind(&unit)
    .bind(&fact_payload)
    .bind(&payload_hash)
    .bind(&sync_run_id)
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    link_to_event(
        &mut tx,
        ctx.tenant_id(),
        object_type.as_deref(),
        object_id,
        record_id,
        "SOURCE_OBJECT_ID",
    )
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SOURCE_RECORD_INGESTED",
            "SOURCE",
            json!({
                "source_system": source_system,
                "source_record_id": source_record_id,
                "source_version": source_version,
                "site_id": site_id,
                "unit": unit,
                "sync_run_id": sync_run_id,
                "payload_hash": payload_hash,
                "version": 1,
            }),
        )
        .object("SOURCE_RECORD", record_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.source_record.ingested",
            ctx.tenant_id(),
            &record_id.to_string(),
            json!({
                "source_record_id": record_id,
                "source_system": source_system,
                "source_record_ref": source_record_id,
                "version": 1,
                "payload_hash": payload_hash,
            }),
        ),
    )
    .await?;

    tx.commit().await?;

    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `GET /api/v1/source-records`
pub async fn list_source_records(
    State(state): State<AppState>,
    ctx: ReqCtx,
) -> ApiResult<Response> {
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM source_records WHERE tenant_id = $1 ORDER BY created_at DESC, id DESC",
    )
    .bind(ctx.tenant_id())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(source_record_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `GET /api/v1/source-records/{id}`
pub async fn source_record_detail(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = parse_uuid(&id, "id")?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_source_record(&mut tx, ctx.tenant_id(), id).await?;
    let versions = sqlx::query(
        "SELECT * FROM source_record_versions
          WHERE tenant_id = $1 AND source_record_id = $2 ORDER BY version ASC",
    )
    .bind(ctx.tenant_id())
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut rendered = source_record_json(&row);
    rendered["versions"] = json!(versions.iter().map(source_version_json).collect::<Vec<_>>());
    Ok(json_response(StatusCode::OK, rendered))
}

// ----------------------------------------------------------------- corrections

#[derive(Debug, Deserialize)]
struct AffectedObjectInput {
    object_type: String,
    object_id: Uuid,
    evidence_version: i64,
    signed: bool,
}

#[derive(Debug, Deserialize)]
struct ImpactInput {
    summary: String,
    #[serde(default)]
    affected_objects: Vec<AffectedObjectInput>,
    #[serde(default)]
    requires_re_review: bool,
    #[serde(default)]
    requires_resign: bool,
}

async fn signed_versions(tx: &mut Tx, tenant_id: Uuid, record_id: Uuid) -> ApiResult<Vec<i64>> {
    let rows = sqlx::query(
        "SELECT DISTINCT source_record_version AS version
           FROM evidence_snapshots
          WHERE tenant_id = $1 AND source_record_id = $2 AND signature_id IS NOT NULL
            AND source_record_version IS NOT NULL
          ORDER BY version ASC",
    )
    .bind(tenant_id)
    .bind(record_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(rows
        .iter()
        .map(|row| row.get::<i32, _>("version") as i64)
        .collect())
}

/// `POST /api/v1/source-records/{id}/corrections`
pub async fn create_correction(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let record_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    ctx.authorize(
        &state,
        Action::WriteRecord,
        Some("SOURCE_RECORD"),
        Some(record_id),
    )
    .await?;

    let source_version = req_str(&payload, "source_version")?;
    let new_version: i64 = source_version.trim().parse().map_err(|_| {
        ApiError::validation("`source_version` must be a numeric version for a correction")
    })?;
    let occurred_at = req_datetime(&payload, "occurred_at")?;
    let unit = req_str(&payload, "unit")?;
    let sync_run_id = req_str(&payload, "sync_run_id")?;
    let reason = req_str(&payload, "reason")?;
    let new_payload = req_value(&payload, "payload")?;
    let is_dry_run = dry_run(&payload);

    let raw_impact = crate::routes::field(&payload, "impact_assessment")
        .cloned()
        .ok_or_else(|| {
            ApiError::unprocessable(
                "SOURCE_CORRECTION_IMPACT_REQUIRED",
                "a correction must carry an impact assessment",
            )
        })?;
    let impact_input: ImpactInput = serde_json::from_value(raw_impact).map_err(|error| {
        ApiError::unprocessable(
            "SOURCE_CORRECTION_IMPACT_INVALID",
            format!("the impact assessment is invalid: {error}"),
        )
    })?;

    let payload_hash = digest_value(&new_payload).map_err(canonical_error)?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let record = load_source_record(&mut tx, ctx.tenant_id(), record_id).await?;
    let current_version = record.get::<i32, _>("current_version") as i64;
    let signed = signed_versions(&mut tx, ctx.tenant_id(), record_id).await?;

    let impact = ImpactAssessment {
        summary: impact_input.summary.clone(),
        affected_objects: impact_input
            .affected_objects
            .iter()
            .map(|object| AffectedObject {
                object_type: object.object_type.clone(),
                object_id: object.object_id,
                evidence_version: object.evidence_version,
                signed: object.signed,
            })
            .collect(),
        requires_re_review: impact_input.requires_re_review,
        requires_resign: impact_input.requires_resign,
    };

    let input = CorrectionInput {
        new_version,
        source_version: source_version.clone(),
        occurred_at,
        unit: unit.clone(),
        payload: new_payload.clone(),
        payload_hash: payload_hash.clone(),
        sync_run_id: sync_run_id.clone(),
        reason: reason.clone(),
        impact,
    };

    let outcome = validate_correction(current_version, &signed, &input)
        .map_err(|error| source_error(&error))?;

    let version_id = Uuid::new_v4();
    let rendered = json!({
        "id": version_id,
        "source_record_id": record_id,
        "version": outcome.append_version,
        "superseded_version": outcome.superseded_version,
        "source_version": source_version,
        "occurred_at": occurred_at,
        "unit": unit,
        "payload": new_payload,
        "payload_hash": payload_hash,
        "sync_run_id": sync_run_id,
        "correction_reason": reason,
        "impact_assessment": json!({
            "summary": impact_input.summary,
            "affected_objects": impact_input
                .affected_objects
                .iter()
                .map(|object| json!({
                    "object_type": object.object_type,
                    "object_id": object.object_id,
                    "evidence_version": object.evidence_version,
                    "signed": object.signed,
                }))
                .collect::<Vec<_>>(),
            "requires_re_review": impact_input.requires_re_review,
            "requires_resign": impact_input.requires_resign,
        }),
        "requires_re_review": outcome.requires_re_review,
        "requires_resign": outcome.requires_resign,
        "preserved_signed_versions": outcome.preserved_signed_versions,
        "dry_run": is_dry_run,
    });

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, rendered));
    }

    sqlx::query(
        "INSERT INTO source_record_versions
            (id, tenant_id, source_record_id, version, source_version, occurred_at,
             unit, payload, payload_hash, sync_run_id, correction_reason,
             impact_assessment, created_by_actor)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13)",
    )
    .bind(version_id)
    .bind(ctx.tenant_id())
    .bind(record_id)
    .bind(outcome.append_version as i32)
    .bind(&source_version)
    .bind(occurred_at)
    .bind(&unit)
    .bind(&new_payload)
    .bind(&payload_hash)
    .bind(&sync_run_id)
    .bind(&reason)
    .bind(&rendered["impact_assessment"])
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "UPDATE source_records
            SET current_version = $3, latest_payload_hash = $4, updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(record_id)
    .bind(outcome.append_version as i32)
    .bind(&payload_hash)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SOURCE_RECORD_CORRECTED",
            "SOURCE",
            json!({
                "source_record_id": record_id,
                "version": outcome.append_version,
                "superseded_version": outcome.superseded_version,
                "reason": reason,
                "payload_hash": payload_hash,
                "requires_re_review": outcome.requires_re_review,
                "requires_resign": outcome.requires_resign,
                "preserved_signed_versions": outcome.preserved_signed_versions,
            }),
        )
        .object("SOURCE_RECORD", record_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.source_record.corrected",
            ctx.tenant_id(),
            &record_id.to_string(),
            json!({
                "source_record_id": record_id,
                "version": outcome.append_version,
                "requires_re_review": outcome.requires_re_review,
                "requires_resign": outcome.requires_resign,
            }),
        ),
    )
    .await?;

    tx.commit().await?;

    Ok(json_response(StatusCode::CREATED, rendered))
}
