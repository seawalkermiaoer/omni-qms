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
use crate::routes::contract::load_contract;
use crate::routes::{
    dry_run, json_response, opt_i64, opt_str, opt_uuid, parse_body, parse_uuid, req_datetime,
    req_str, req_value, security_audit, AuthorizeExt, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::canonical::digest_value;
use qms_kernel::change_identification::{identify_change, ChangeScheme};
use qms_kernel::gate::{assert_source_system_allowed, Action, IdentityKind};
use qms_kernel::source::{
    ingest_failure_status, validate_correction, validate_deletion, validate_fact, AffectedObject,
    CorrectionInput, DeletionInput, ImpactAssessment, IngestFailureStatus, SourceError, SourceFact,
    MAX_INGEST_ATTEMPTS,
};

// ------------------------------------------------------------------- helpers

fn source_error(error: &SourceError) -> ApiError {
    ApiError::unprocessable(error.code(), error.message())
}

fn canonical_error(error: qms_kernel::canonical::CanonicalError) -> ApiError {
    ApiError::unprocessable("PAYLOAD_NOT_CANONICALISABLE", error.to_string())
}

/// The change scheme the tenant declared for this source system in its data
/// contract. A system without a contract is treated as a versioned system.
async fn declared_change_scheme(
    state: &AppState,
    ctx: &ReqCtx,
    source_system: &str,
) -> ApiResult<Option<ChangeScheme>> {
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let contract = load_contract(&mut tx, ctx.tenant_id(), source_system).await?;
    tx.commit().await?;
    Ok(contract.map(|contract| contract.version_scheme))
}

/// The change scheme the current version of a record was ingested under. A
/// record keeps the scheme it was created with: a versionless record stays
/// versionless instead of gaining an invented version.
async fn record_change_scheme(
    tx: &mut Tx,
    tenant_id: Uuid,
    record_id: Uuid,
    version: i32,
) -> ApiResult<ChangeScheme> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT change_scheme FROM source_record_versions
          WHERE tenant_id = $1 AND source_record_id = $2 AND version = $3",
    )
    .bind(tenant_id)
    .bind(record_id)
    .bind(version)
    .fetch_optional(&mut **tx)
    .await?;

    Ok(raw
        .as_deref()
        .and_then(ChangeScheme::parse)
        .unwrap_or(ChangeScheme::SourceVersion))
}

fn change_error(error: qms_kernel::change_identification::ChangeError) -> ApiError {
    ApiError::unprocessable(error.code(), error.message())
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
        "deleted_at": row.get::<Option<DateTime<Utc>>, _>("deleted_at"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
        "updated_at": row.get::<DateTime<Utc>, _>("updated_at"),
    })
}

fn source_version_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "source_record_id": row.get::<Uuid, _>("source_record_id"),
        "version": row.get::<i32, _>("version"),
        "source_version": row.get::<Option<String>, _>("source_version"),
        "change_scheme": row.get::<String, _>("change_scheme"),
        "change_key": row.get::<String, _>("change_key"),
        "occurred_at": row.get::<DateTime<Utc>, _>("occurred_at"),
        "ingested_at": row.get::<DateTime<Utc>, _>("ingested_at"),
        "unit": row.get::<String, _>("unit"),
        "quantity": row.get::<Option<i64>, _>("quantity"),
        "payload": row.get::<Value, _>("payload"),
        "payload_hash": row.get::<String, _>("payload_hash"),
        "sync_run_id": row.get::<String, _>("sync_run_id"),
        "correction_reason": row.get::<Option<String>, _>("correction_reason"),
        "deletion_marker": row.get::<bool, _>("deletion_marker"),
        "deletion_reason": row.get::<Option<String>, _>("deletion_reason"),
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
///
/// A refused ingest is recorded against the source record it tried to deliver.
/// After `MAX_INGEST_ATTEMPTS` refusals the record is dead-lettered and further
/// automatic retries are refused, so a broken feed cannot be masked by retrying
/// forever; only a human replay may deliver it.
pub async fn create_source_record(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let source_system = opt_str(&payload, "source_system")
        .unwrap_or_default()
        .trim()
        .to_string();
    let source_record_id = opt_str(&payload, "source_record_id")
        .unwrap_or_default()
        .trim()
        .to_string();
    let keyed = !source_system.is_empty() && !source_record_id.is_empty();
    let is_dry_run = dry_run(&payload);

    if keyed && !is_dry_run {
        if let Some(attempts) =
            dead_lettered(&state, &ctx, &source_system, &source_record_id).await?
        {
            return Err(ApiError::conflict(
                "SOURCE_INGEST_DEAD_LETTERED",
                format!(
                    "this source record was refused {attempts} times and is dead-lettered; \
                     a human must replay it"
                ),
            ));
        }
    }

    match ingest_record(&state, &ctx, &payload).await {
        Ok((status, rendered)) => {
            if keyed && !is_dry_run {
                let record_id = rendered["id"]
                    .as_str()
                    .and_then(|raw| Uuid::parse_str(raw).ok());
                resolve_ingest_failure(&state, &ctx, &source_system, &source_record_id, record_id)
                    .await;
            }
            Ok(json_response(status, rendered))
        }
        Err(error) => {
            // A duplicate is a deterministic answer, not a failure to retry.
            if keyed && !is_dry_run && error.code != "SOURCE_RECORD_ALREADY_EXISTS" {
                record_ingest_failure(
                    &state,
                    &ctx,
                    &payload,
                    &source_system,
                    &source_record_id,
                    &error,
                )
                .await;
            }
            Err(error)
        }
    }
}

/// Ingests one source fact. Shared by the ingest endpoint and by a manual replay.
async fn ingest_record(
    state: &AppState,
    ctx: &ReqCtx,
    payload: &Value,
) -> ApiResult<(StatusCode, Value)> {
    ctx.authorize(state, Action::RecordSourceFact, Some("SOURCE_RECORD"), None)
        .await?;

    let source_system = req_str(payload, "source_system")?;
    let source_record_id = req_str(payload, "source_record_id")?;
    let source_version = opt_str(payload, "source_version")
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty());
    let site_id = req_str(payload, "site_id")?;
    let occurred_at = req_datetime(payload, "occurred_at")?;
    let unit = req_str(payload, "unit")?;
    let quantity = opt_i64(payload, "quantity");
    let sync_run_id = req_str(payload, "sync_run_id")?;
    let fact_payload = req_value(payload, "payload")?;
    let object_type = opt_str(payload, "object_type");
    let object_id = opt_uuid(payload, "object_id")?;
    let is_dry_run = dry_run(payload);

    let payload_hash = digest_value(&fact_payload).map_err(canonical_error)?;

    let fact = SourceFact {
        source_system: source_system.clone(),
        source_record_id: source_record_id.clone(),
        source_version: source_version.clone(),
        site_id: site_id.clone(),
        occurred_at,
        ingested_at: Utc::now(),
        unit: unit.clone(),
        quantity,
        payload: fact_payload.clone(),
        payload_hash: payload_hash.clone(),
        sync_run_id: sync_run_id.clone(),
    };
    validate_fact(&fact).map_err(|error| source_error(&error))?;

    // Only after the envelope is valid does the source-system binding apply.
    assert_source_system_allowed(ctx.actor(), &source_system)
        .map_err(|denial| crate::routes::denial_error(&denial))?;

    // A record without a source version is only accepted when the tenant
    // declared how a change is identified for this source system.
    let declared = declared_change_scheme(state, ctx, &source_system).await?;
    let change = identify_change(source_version.as_deref(), &payload_hash, declared)
        .map_err(change_error)?;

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
        "change_scheme": change.scheme.as_str(),
        "change_key": change.key,
        "site_id": site_id,
        "object_type": object_type,
        "object_id": object_id,
        "payload": fact_payload,
        "payload_hash": payload_hash,
        "occurred_at": occurred_at,
        "ingested_at": ingested_at,
        "unit": unit,
        "quantity": quantity,
        "sync_run_id": sync_run_id,
        "dry_run": is_dry_run,
    });

    if is_dry_run {
        return Ok((StatusCode::OK, rendered));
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
             ingested_at, unit, quantity, payload, payload_hash, sync_run_id, created_by_actor,
             change_scheme, change_key)
         VALUES ($1,$2,$3,1,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(version_id)
    .bind(ctx.tenant_id())
    .bind(record_id)
    .bind(&source_version)
    .bind(occurred_at)
    .bind(ingested_at)
    .bind(&unit)
    .bind(quantity)
    .bind(&fact_payload)
    .bind(&payload_hash)
    .bind(&sync_run_id)
    .bind(ctx.actor_id())
    .bind(change.scheme.as_str())
    .bind(&change.key)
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
                "change_scheme": change.scheme.as_str(),
                "change_key": change.key,
                "site_id": site_id,
                "unit": unit,
                "quantity": quantity,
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

    Ok((StatusCode::CREATED, rendered))
}

// ------------------------------------------------------- ingest failure ledger

/// The attempt count of a dead-lettered ingest for this source record, when the
/// automatic retry budget is exhausted.
async fn dead_lettered(
    state: &AppState,
    ctx: &ReqCtx,
    source_system: &str,
    source_record_id: &str,
) -> ApiResult<Option<i64>> {
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row: Option<(String, i32)> = sqlx::query_as(
        "SELECT status, attempt_count FROM source_ingest_failures
          WHERE tenant_id = $1 AND source_system = $2 AND source_record_id = $3",
    )
    .bind(ctx.tenant_id())
    .bind(source_system)
    .bind(source_record_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(match row {
        Some((status, attempts)) if status == IngestFailureStatus::DeadLetter.as_str() => {
            Some(attempts as i64)
        }
        _ => None,
    })
}

/// Records one more refused attempt. The ledger is written on its own committed
/// transaction so that a refusal is never lost with the rolled-back ingest.
async fn record_ingest_failure(
    state: &AppState,
    ctx: &ReqCtx,
    payload: &Value,
    source_system: &str,
    source_record_id: &str,
    error: &ApiError,
) {
    let Ok(mut tx) = begin_tenant(state.pool(), ctx.tenant_id()).await else {
        return;
    };
    let sync_run_id = opt_str(payload, "sync_run_id").unwrap_or_default();
    let attempts: Result<i64, sqlx::Error> = sqlx::query_scalar(
        "INSERT INTO source_ingest_failures
            (id, tenant_id, source_system, source_record_id, sync_run_id, attempt_count,
             status, last_error_code, last_error_message, request_payload)
         VALUES ($1,$2,$3,$4,$5,1,'OPEN',$6,$7,$8)
         ON CONFLICT (tenant_id, source_system, source_record_id) DO UPDATE
            SET attempt_count = source_ingest_failures.attempt_count + 1,
                sync_run_id = EXCLUDED.sync_run_id,
                last_error_code = EXCLUDED.last_error_code,
                last_error_message = EXCLUDED.last_error_message,
                request_payload = EXCLUDED.request_payload,
                last_failed_at = now()
         RETURNING attempt_count::bigint",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.tenant_id())
    .bind(source_system)
    .bind(source_record_id)
    .bind(sync_run_id)
    .bind(&error.code)
    .bind(&error.message)
    .bind(payload)
    .fetch_one(&mut *tx)
    .await;

    let Ok(attempts) = attempts else {
        let _ = tx.rollback().await;
        return;
    };

    let status = ingest_failure_status(attempts, MAX_INGEST_ATTEMPTS);
    let updated = sqlx::query(
        "UPDATE source_ingest_failures SET status = $4
          WHERE tenant_id = $1 AND source_system = $2 AND source_record_id = $3",
    )
    .bind(ctx.tenant_id())
    .bind(source_system)
    .bind(source_record_id)
    .bind(status.as_str())
    .execute(&mut *tx)
    .await;

    if updated.is_err() {
        let _ = tx.rollback().await;
        return;
    }

    if append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SOURCE_INGEST_REFUSED",
            "SOURCE",
            json!({
                "source_system": source_system,
                "source_record_id": source_record_id,
                "attempt_count": attempts,
                "status": status.as_str(),
                "error_code": error.code,
            }),
        )
        .request(ctx.request_id),
    )
    .await
    .is_err()
    {
        let _ = tx.rollback().await;
        return;
    }

    let _ = tx.commit().await;
}

/// Closes an open failure once the payload was ingested after all.
async fn resolve_ingest_failure(
    state: &AppState,
    ctx: &ReqCtx,
    source_system: &str,
    source_record_id: &str,
    record_id: Option<Uuid>,
) {
    let Ok(mut tx) = begin_tenant(state.pool(), ctx.tenant_id()).await else {
        return;
    };
    let updated = sqlx::query(
        "UPDATE source_ingest_failures
            SET status = $4, replayed_at = now(), replayed_by_actor_id = $5,
                replayed_source_record_id = $6
          WHERE tenant_id = $1 AND source_system = $2 AND source_record_id = $3
            AND status = 'OPEN'",
    )
    .bind(ctx.tenant_id())
    .bind(source_system)
    .bind(source_record_id)
    .bind(IngestFailureStatus::Replayed.as_str())
    .bind(ctx.actor_id())
    .bind(record_id)
    .execute(&mut *tx)
    .await;

    if updated.is_ok() {
        let _ = tx.commit().await;
    } else {
        let _ = tx.rollback().await;
    }
}

#[derive(Debug, Deserialize, Default)]
pub struct IngestFailureQuery {
    pub status: Option<String>,
}

/// `GET /api/v1/source-ingest-failures`
pub async fn list_ingest_failures(
    State(state): State<AppState>,
    ctx: ReqCtx,
    axum::extract::Query(query): axum::extract::Query<IngestFailureQuery>,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some("SOURCE_RECORD"), None)
        .await?;

    if let Some(status) = query.status.as_deref() {
        if IngestFailureStatus::parse(status).is_none() {
            return Err(ApiError::validation(
                "`status` must be OPEN, DEAD_LETTER or REPLAYED",
            ));
        }
    }

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM source_ingest_failures
          WHERE tenant_id = $1 AND ($2::text IS NULL OR status = $2)
          ORDER BY last_failed_at DESC, id DESC",
    )
    .bind(ctx.tenant_id())
    .bind(query.status.as_deref())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows
        .iter()
        .map(|row| {
            json!({
                "id": row.get::<Uuid, _>("id"),
                "source_system": row.get::<String, _>("source_system"),
                "source_record_id": row.get::<String, _>("source_record_id"),
                "sync_run_id": row.get::<String, _>("sync_run_id"),
                "attempt_count": row.get::<i32, _>("attempt_count"),
                "status": row.get::<String, _>("status"),
                "last_error_code": row.get::<String, _>("last_error_code"),
                "last_error_message": row.get::<String, _>("last_error_message"),
                "request_payload": row.get::<Value, _>("request_payload"),
                "first_failed_at": row.get::<DateTime<Utc>, _>("first_failed_at"),
                "last_failed_at": row.get::<DateTime<Utc>, _>("last_failed_at"),
                "replayed_at": row.get::<Option<DateTime<Utc>>, _>("replayed_at"),
                "replayed_by_actor_id": row.get::<Option<Uuid>, _>("replayed_by_actor_id"),
                "replayed_source_record_id":
                    row.get::<Option<Uuid>, _>("replayed_source_record_id"),
            })
        })
        .collect();

    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `POST /api/v1/source-ingest-failures/{id}/replay`
///
/// A replay is a human act: the dead letter says what was refused, and a human
/// decides whether the stored payload may be delivered as it stands or has to be
/// corrected first. Either way the attempt is recorded on the failure.
pub async fn replay_ingest_failure(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let failure_id = parse_uuid(&id, "id")?;
    let raw = if body.is_empty() {
        Value::Object(Default::default())
    } else {
        parse_body(&body)?
    };

    if ctx.actor().kind != IdentityKind::Human {
        security_audit(
            &state,
            &ctx,
            "SECURITY_INGEST_REPLAY_REJECTED",
            Some("SOURCE_INGEST_FAILURE"),
            Some(failure_id),
            json!({ "actor_kind": ctx.actor_kind(), "failure_id": failure_id }),
        )
        .await;
        return Err(ApiError::forbidden(
            "INGEST_REPLAY_HUMAN_ONLY",
            "only a human identity may replay a dead-lettered ingest",
        ));
    }

    ctx.authorize(&state, Action::WriteRecord, Some("SOURCE_RECORD"), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = sqlx::query("SELECT * FROM source_ingest_failures WHERE tenant_id = $1 AND id = $2")
        .bind(ctx.tenant_id())
        .bind(failure_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "SOURCE_INGEST_FAILURE_NOT_FOUND",
                "the ingest failure does not exist",
            )
        })?;
    tx.commit().await?;

    let status: String = row.get("status");
    if status == IngestFailureStatus::Replayed.as_str() {
        return Err(ApiError::conflict(
            "SOURCE_INGEST_ALREADY_REPLAYED",
            "this ingest failure was already replayed",
        ));
    }

    let source_system: String = row.get("source_system");
    let source_record_id: String = row.get("source_record_id");
    let stored: Value = row.get("request_payload");
    // A human may correct the payload before replaying it.
    let payload = if raw.as_object().is_some_and(|object| !object.is_empty()) {
        raw
    } else {
        stored
    };

    match ingest_record(&state, &ctx, &payload).await {
        Ok((_, rendered)) => {
            let record_id = rendered["id"]
                .as_str()
                .and_then(|raw| Uuid::parse_str(raw).ok());
            let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
            sqlx::query(
                "UPDATE source_ingest_failures
                    SET status = $3, replayed_at = now(), replayed_by_actor_id = $4,
                        replayed_source_record_id = $5, attempt_count = attempt_count + 1
                  WHERE tenant_id = $1 AND id = $2",
            )
            .bind(ctx.tenant_id())
            .bind(failure_id)
            .bind(IngestFailureStatus::Replayed.as_str())
            .bind(ctx.actor_id())
            .bind(record_id)
            .execute(&mut *tx)
            .await?;
            append_audit(
                &mut tx,
                AuditParams::new(
                    ctx.tenant_id(),
                    ctx.actor_kind(),
                    ctx.actor_id(),
                    "SOURCE_INGEST_REPLAYED",
                    "SOURCE",
                    json!({
                        "failure_id": failure_id,
                        "source_system": source_system,
                        "source_record_id": source_record_id,
                        "source_record_pk": record_id,
                    }),
                )
                .request(ctx.request_id),
            )
            .await?;
            tx.commit().await?;

            let mut body = rendered;
            body["replayed_failure_id"] = json!(failure_id);
            Ok(json_response(StatusCode::CREATED, body))
        }
        Err(error) => {
            let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
            sqlx::query(
                "UPDATE source_ingest_failures
                    SET attempt_count = attempt_count + 1, last_error_code = $3,
                        last_error_message = $4, request_payload = $5, last_failed_at = now()
                  WHERE tenant_id = $1 AND id = $2",
            )
            .bind(ctx.tenant_id())
            .bind(failure_id)
            .bind(&error.code)
            .bind(&error.message)
            .bind(&payload)
            .execute(&mut *tx)
            .await?;
            append_audit(
                &mut tx,
                AuditParams::new(
                    ctx.tenant_id(),
                    ctx.actor_kind(),
                    ctx.actor_id(),
                    "SOURCE_INGEST_REPLAY_FAILED",
                    "SOURCE",
                    json!({
                        "failure_id": failure_id,
                        "source_system": source_system,
                        "source_record_id": source_record_id,
                        "error_code": error.code,
                    }),
                )
                .request(ctx.request_id),
            )
            .await?;
            tx.commit().await?;
            Err(error)
        }
    }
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

    let source_version = opt_str(&payload, "source_version")
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty());
    let occurred_at = req_datetime(&payload, "occurred_at")?;
    let unit = req_str(&payload, "unit")?;
    let quantity = opt_i64(&payload, "quantity");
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
    if record
        .get::<Option<DateTime<Utc>>, _>("deleted_at")
        .is_some()
    {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "SOURCE_RECORD_DELETED",
            "a deleted source record may not be corrected",
        ));
    }
    let current_version = record.get::<i32, _>("current_version") as i64;
    let signed = signed_versions(&mut tx, ctx.tenant_id(), record_id).await?;
    let record_scheme =
        record_change_scheme(&mut tx, ctx.tenant_id(), record_id, current_version as i32).await?;
    let new_version = match source_version.as_deref() {
        Some(raw) => raw.parse::<i64>().map_err(|_| {
            ApiError::validation("`source_version` must be a numeric version for a correction")
        })?,
        // A versionless record is appended under the platform's own version
        // counter; the source version stays empty instead of being invented.
        None => current_version + 1,
    };
    let change = identify_change(
        source_version.as_deref(),
        &payload_hash,
        Some(record_scheme),
    )
    .map_err(change_error)?;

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
        quantity,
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
        "change_scheme": change.scheme.as_str(),
        "change_key": change.key,
        "occurred_at": occurred_at,
        "unit": unit,
        "quantity": quantity,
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
             unit, quantity, payload, payload_hash, sync_run_id, correction_reason,
             impact_assessment, created_by_actor, change_scheme, change_key)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)",
    )
    .bind(version_id)
    .bind(ctx.tenant_id())
    .bind(record_id)
    .bind(outcome.append_version as i32)
    .bind(&source_version)
    .bind(occurred_at)
    .bind(&unit)
    .bind(quantity)
    .bind(&new_payload)
    .bind(&payload_hash)
    .bind(&sync_run_id)
    .bind(&reason)
    .bind(&rendered["impact_assessment"])
    .bind(ctx.actor_id())
    .bind(change.scheme.as_str())
    .bind(&change.key)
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
                "change_scheme": change.scheme.as_str(),
                "change_key": change.key,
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

// ------------------------------------------------------------------ deletions

/// Every quality event that depends on a source record, and whether that event
/// already carries a signature.
async fn dependent_events(
    tx: &mut Tx,
    tenant_id: Uuid,
    record_id: Uuid,
) -> ApiResult<Vec<(Uuid, bool)>> {
    let rows = sqlx::query(
        "SELECT l.event_id,
                EXISTS (SELECT 1 FROM signatures s
                         WHERE s.tenant_id = l.tenant_id
                           AND s.object_type = 'QUALITY_EVENT'
                           AND s.object_id = l.event_id) AS signed
           FROM quality_event_source_links l
          WHERE l.tenant_id = $1 AND l.source_record_id = $2
          ORDER BY l.event_id",
    )
    .bind(tenant_id)
    .bind(record_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(rows
        .iter()
        .map(|row| (row.get::<Uuid, _>("event_id"), row.get::<bool, _>("signed")))
        .collect())
}

/// `POST /api/v1/source-records/{id}/deletions`
///
/// A deletion appends a marker version instead of erasing history. The platform
/// decides what depends on the record rather than trusting the caller to name
/// it, and a deletion that touches signed evidence has to require re-review and
/// re-signature.
pub async fn create_deletion(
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

    let source_version = opt_str(&payload, "source_version")
        .map(|raw| raw.trim().to_string())
        .filter(|raw| !raw.is_empty());
    let occurred_at = req_datetime(&payload, "occurred_at")?;
    let unit = req_str(&payload, "unit")?;
    let sync_run_id = req_str(&payload, "sync_run_id")?;
    let reason = req_str(&payload, "reason")?;
    let summary = req_str(&payload, "impact_summary")?;
    let requires_re_review = payload
        .get("requires_re_review")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let requires_resign = payload
        .get("requires_resign")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let record = load_source_record(&mut tx, ctx.tenant_id(), record_id).await?;
    let current_version = record.get::<i32, _>("current_version") as i64;
    let already_deleted = record
        .get::<Option<DateTime<Utc>>, _>("deleted_at")
        .is_some();
    let signed = signed_versions(&mut tx, ctx.tenant_id(), record_id).await?;
    let dependents = dependent_events(&mut tx, ctx.tenant_id(), record_id).await?;
    let record_scheme =
        record_change_scheme(&mut tx, ctx.tenant_id(), record_id, current_version as i32).await?;
    let new_version = match source_version.as_deref() {
        Some(raw) => raw.parse::<i64>().map_err(|_| {
            ApiError::validation("`source_version` must be a numeric version for a deletion")
        })?,
        // A versionless record is marked under the platform's own version
        // counter; the source version stays empty instead of being invented.
        None => current_version + 1,
    };

    let input = DeletionInput {
        new_version,
        source_version: source_version.clone(),
        occurred_at,
        unit: unit.clone(),
        sync_run_id: sync_run_id.clone(),
        reason: reason.clone(),
        impact: ImpactAssessment {
            summary: summary.clone(),
            affected_objects: dependents
                .iter()
                .map(|(event_id, is_signed)| AffectedObject {
                    object_type: "QUALITY_EVENT".to_string(),
                    object_id: *event_id,
                    evidence_version: current_version,
                    signed: *is_signed,
                })
                .collect(),
            requires_re_review,
            requires_resign,
        },
    };

    let outcome = validate_deletion(current_version, &signed, already_deleted, &input)
        .map_err(|error| source_error(&error))?;

    let marker_payload = json!({});
    let marker_hash = digest_value(&marker_payload).map_err(canonical_error)?;
    let change = identify_change(source_version.as_deref(), &marker_hash, Some(record_scheme))
        .map_err(change_error)?;
    let version_id = Uuid::new_v4();
    let rendered = json!({
        "id": version_id,
        "source_record_id": record_id,
        "version": outcome.append_version,
        "superseded_version": outcome.superseded_version,
        "deletion_marker": true,
        "deletion_reason": reason,
        "source_version": source_version,
        "change_scheme": change.scheme.as_str(),
        "change_key": change.key,
        "occurred_at": occurred_at,
        "unit": unit,
        "sync_run_id": sync_run_id,
        "impact_assessment": json!({
            "summary": summary,
            "affected_objects": dependents
                .iter()
                .map(|(event_id, is_signed)| json!({
                    "object_type": "QUALITY_EVENT",
                    "object_id": event_id,
                    "evidence_version": current_version,
                    "signed": is_signed,
                }))
                .collect::<Vec<_>>(),
            "requires_re_review": outcome.requires_re_review,
            "requires_resign": outcome.requires_resign,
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
             unit, quantity, payload, payload_hash, sync_run_id, deletion_marker,
             deletion_reason, impact_assessment, created_by_actor, change_scheme, change_key)
         VALUES ($1,$2,$3,$4,$5,$6,$7,NULL,$8,$9,$10,true,$11,$12,$13,$14,$15)",
    )
    .bind(version_id)
    .bind(ctx.tenant_id())
    .bind(record_id)
    .bind(outcome.append_version as i32)
    .bind(&source_version)
    .bind(occurred_at)
    .bind(&unit)
    .bind(&marker_payload)
    .bind(&marker_hash)
    .bind(&sync_run_id)
    .bind(&reason)
    .bind(&rendered["impact_assessment"])
    .bind(ctx.actor_id())
    .bind(change.scheme.as_str())
    .bind(&change.key)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "UPDATE source_records
            SET current_version = $3, latest_payload_hash = $4, deleted_at = now(),
                updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(record_id)
    .bind(outcome.append_version as i32)
    .bind(&marker_hash)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SOURCE_RECORD_DELETED",
            "SOURCE",
            json!({
                "source_record_id": record_id,
                "version": outcome.append_version,
                "superseded_version": outcome.superseded_version,
                "reason": reason,
                "change_scheme": change.scheme.as_str(),
                "change_key": change.key,
                "affected_events": dependents
                    .iter()
                    .map(|(event_id, _)| event_id)
                    .collect::<Vec<_>>(),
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
            "qms.source_record.deleted",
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
