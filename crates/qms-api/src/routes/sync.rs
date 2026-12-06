//! Final plan section 3 items 7 and 8, section 9 gate 1: sync run declarations,
//! reconciliation against what was actually ingested, named explanations for
//! every difference, and evidence freshness per source system.
//!
//! A source system declares what a run was supposed to deliver. The platform
//! counts what it actually ingested and refuses to call a run complete until
//! every difference is explained by a named owner. A feed that has gone silent
//! is reported as such instead of quietly ageing.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    dry_run, json_response, opt_datetime, opt_str, parse_body, parse_uuid, req_datetime, req_i64,
    req_str, security_audit, AuthorizeExt, LimitQuery, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::gate::{assert_source_system_allowed, Action, IdentityKind};
use qms_kernel::responsibility::{
    escalation_for, Escalation, EscalationReason, SourceResponsibility,
};
use qms_kernel::sync::{
    assess_freshness, parse_dimension, parse_run_kind, reconcile, validate_declaration,
    validate_explanation, ExplanationDimension, FreshnessStatus, IngestedRun, Reconciliation,
    RunKind, SourceSyncHealth, SyncDeclaration, SyncError, SyncExplanation,
};

/// A feed that has delivered nothing for a day is treated as broken until the
/// tenant sets its own limit for that source system.
pub const DEFAULT_MAX_AGE_SECONDS: i64 = 86_400;

fn sync_error(error: &SyncError) -> ApiError {
    ApiError::unprocessable(error.code(), error.message())
}

// ------------------------------------------------------------------- loading

pub(crate) struct DeclaredRun {
    pub(crate) id: Uuid,
    pub(crate) declaration: SyncDeclaration,
    pub(crate) declared_at: DateTime<Utc>,
}

/// One declared run with what the platform reconciled and every explanation
/// recorded for it.
pub(crate) struct ReconciliationRow {
    pub(crate) run: DeclaredRun,
    pub(crate) reconciliation: Reconciliation,
    pub(crate) explanations: Vec<SyncExplanation>,
}

fn declaration_from_row(row: &sqlx::postgres::PgRow) -> ApiResult<SyncDeclaration> {
    Ok(SyncDeclaration {
        source_system: row.get("source_system"),
        sync_run_id: row.get("sync_run_id"),
        declared_record_count: row.get("declared_record_count"),
        declared_quantity: row.get("declared_quantity"),
        unit: row.get("unit"),
        window_start: row.get("window_start"),
        window_end: row.get("window_end"),
        run_kind: parse_run_kind(row.get("run_kind")).map_err(|error| sync_error(&error))?,
        snapshot_boundary: row.get("snapshot_boundary"),
        covered_through: row.get("covered_through"),
    })
}

const RUN_COLUMNS: &str =
    "id, source_system, sync_run_id, declared_record_count, declared_quantity,
                unit, window_start, window_end, run_kind, snapshot_boundary, covered_through,
                declared_at";

pub(crate) async fn load_run(tx: &mut Tx, tenant_id: Uuid, id: Uuid) -> ApiResult<DeclaredRun> {
    let row = sqlx::query(&format!(
        "SELECT {RUN_COLUMNS} FROM source_sync_runs WHERE tenant_id = $1 AND id = $2"
    ))
    .bind(tenant_id)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| ApiError::not_found("SYNC_RUN_NOT_FOUND", "the sync run does not exist"))?;

    Ok(DeclaredRun {
        id: row.get("id"),
        declaration: declaration_from_row(&row)?,
        declared_at: row.get("declared_at"),
    })
}

async fn declared_runs(
    tx: &mut Tx,
    tenant_id: Uuid,
    source_system: &str,
) -> ApiResult<Vec<DeclaredRun>> {
    let rows = sqlx::query(&format!(
        "SELECT {RUN_COLUMNS} FROM source_sync_runs
          WHERE tenant_id = $1 AND source_system = $2
          ORDER BY declared_at ASC, id ASC"
    ))
    .bind(tenant_id)
    .bind(source_system)
    .fetch_all(&mut **tx)
    .await?;

    rows.iter()
        .map(|row| {
            Ok(DeclaredRun {
                id: row.get("id"),
                declaration: declaration_from_row(row)?,
                declared_at: row.get("declared_at"),
            })
        })
        .collect()
}

/// What the platform actually ingested under one declared run.
///
/// A record counts once, with the newest version that belongs to the run, so a
/// correction inside the same run does not double count its quantity. Nothing at
/// or before the checkpoint is counted again: a run that crosses the import
/// window reports those records instead of counting them twice.
async fn ingested_for_run(
    tx: &mut Tx,
    tenant_id: Uuid,
    run: &DeclaredRun,
) -> ApiResult<IngestedRun> {
    let effective_end = run.declaration.effective_window().1;
    let row = sqlx::query(
        "SELECT COUNT(*) FILTER (WHERE counted) AS records,
                COALESCE(ARRAY_AGG(DISTINCT latest.unit) FILTER (WHERE counted),
                         ARRAY[]::text[]) AS units,
                COUNT(*) FILTER (WHERE latest.occurred_at < $4 OR latest.occurred_at > $5)
                    AS out_of_window,
                COUNT(*) FILTER (
                    WHERE latest.occurred_at >= $4 AND latest.occurred_at <= $5
                      AND $6::timestamptz IS NOT NULL AND latest.occurred_at <= $6
                ) AS already_covered,
                MAX(latest.ingested_at) AS last_ingested,
                COALESCE(SUM(latest.quantity) FILTER (WHERE counted), 0)::bigint AS quantity_total,
                COUNT(*) FILTER (WHERE counted AND latest.quantity IS NULL) AS quantity_missing
           FROM (
                SELECT DISTINCT ON (v.source_record_id)
                       v.source_record_id, v.unit, v.occurred_at, v.ingested_at, v.quantity,
                       (v.occurred_at >= $4 AND v.occurred_at <= $5
                        AND ($6::timestamptz IS NULL OR v.occurred_at > $6)) AS counted
                  FROM source_record_versions v
                  JOIN source_records sr
                    ON sr.tenant_id = v.tenant_id AND sr.id = v.source_record_id
                 WHERE v.tenant_id = $1 AND sr.source_system = $2 AND v.sync_run_id = $3
                 ORDER BY v.source_record_id, v.version DESC
           ) latest",
    )
    .bind(tenant_id)
    .bind(&run.declaration.source_system)
    .bind(&run.declaration.sync_run_id)
    .bind(run.declaration.window_start)
    .bind(effective_end)
    .bind(run.declaration.covered_through)
    .fetch_one(&mut **tx)
    .await?;

    Ok(IngestedRun {
        record_count: row.get("records"),
        units: row.get("units"),
        out_of_window_records: row.get("out_of_window"),
        already_covered_records: row.get("already_covered"),
        last_ingested_at: row.get("last_ingested"),
        quantity_total: row.get("quantity_total"),
        quantity_missing_records: row.get("quantity_missing"),
    })
}

pub(crate) async fn explanations_for_run(
    tx: &mut Tx,
    tenant_id: Uuid,
    run_pk: Uuid,
) -> ApiResult<Vec<SyncExplanation>> {
    let rows = sqlx::query(
        "SELECT dimension, difference, reason, named_owner FROM source_sync_explanations
          WHERE tenant_id = $1 AND sync_run_pk = $2 ORDER BY recorded_at ASC, id ASC",
    )
    .bind(tenant_id)
    .bind(run_pk)
    .fetch_all(&mut **tx)
    .await?;

    rows.iter()
        .map(|row| {
            Ok(SyncExplanation {
                dimension: parse_dimension(row.get("dimension"))
                    .map_err(|error| sync_error(&error))?,
                difference: row.get("difference"),
                reason: row.get("reason"),
                named_owner: row.get("named_owner"),
            })
        })
        .collect()
}

pub(crate) async fn reconciliation_for_run(
    tx: &mut Tx,
    tenant_id: Uuid,
    run: &DeclaredRun,
) -> ApiResult<Reconciliation> {
    let ingested = ingested_for_run(tx, tenant_id, run).await?;
    let explanations = explanations_for_run(tx, tenant_id, run.id).await?;
    reconcile(&run.declaration, &ingested, &explanations).map_err(|error| sync_error(&error))
}

/// Every declared run of the tenant, oldest first, with its reconciliation and
/// the explanations recorded for it: the reconciliation report of final plan
/// section 3 item 12.
pub(crate) async fn reconciliation_report(
    tx: &mut Tx,
    tenant_id: Uuid,
) -> ApiResult<Vec<ReconciliationRow>> {
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM source_sync_runs WHERE tenant_id = $1
          ORDER BY declared_at ASC, id ASC",
    )
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?;

    let mut rows = Vec::with_capacity(ids.len());
    for id in ids {
        let run = load_run(tx, tenant_id, id).await?;
        let reconciliation = reconciliation_for_run(tx, tenant_id, &run).await?;
        let explanations = explanations_for_run(tx, tenant_id, run.id).await?;
        rows.push(ReconciliationRow {
            run,
            reconciliation,
            explanations,
        });
    }
    Ok(rows)
}

/// The checkpoint of one source system: everything at or before it was already
/// counted by a reconciled run.
async fn covered_through_for(
    tx: &mut Tx,
    tenant_id: Uuid,
    source_system: &str,
) -> ApiResult<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(
        "SELECT covered_through FROM source_sync_checkpoints
          WHERE tenant_id = $1 AND source_system = $2",
    )
    .bind(tenant_id)
    .bind(source_system)
    .fetch_optional(&mut **tx)
    .await?)
}

/// Moves the checkpoint forward, and only forward, when a run is reconciled.
///
/// An unreconciled run never advances it, so the next run still has to cover the
/// same range instead of skipping over what was never accounted for.
async fn advance_checkpoint(
    tx: &mut Tx,
    ctx: &ReqCtx,
    run: &DeclaredRun,
    reconciliation: &Reconciliation,
) -> ApiResult<()> {
    if !reconciliation.is_reconciled() {
        return Ok(());
    }
    let boundary = run.declaration.checkpoint_boundary();
    let advanced: Option<DateTime<Utc>> = sqlx::query_scalar(
        "INSERT INTO source_sync_checkpoints
            (tenant_id, source_system, covered_through, last_run_pk, updated_at)
         VALUES ($1,$2,$3,$4,now())
         ON CONFLICT (tenant_id, source_system) DO UPDATE
            SET covered_through = EXCLUDED.covered_through,
                last_run_pk = EXCLUDED.last_run_pk,
                updated_at = now()
          WHERE EXCLUDED.covered_through > source_sync_checkpoints.covered_through
         RETURNING covered_through",
    )
    .bind(ctx.tenant_id())
    .bind(&run.declaration.source_system)
    .bind(boundary)
    .bind(run.id)
    .fetch_optional(&mut **tx)
    .await?;

    if advanced.is_some() {
        append_audit(
            tx,
            AuditParams::new(
                ctx.tenant_id(),
                ctx.actor_kind(),
                ctx.actor_id(),
                "SOURCE_SYNC_CHECKPOINT_ADVANCED",
                "SOURCE",
                json!({
                    "source_system": run.declaration.source_system,
                    "sync_run_id": run.declaration.sync_run_id,
                    "covered_through": boundary,
                }),
            )
            .object("SOURCE_SYNC_RUN", run.id)
            .request(ctx.request_id),
        )
        .await?;
    }
    Ok(())
}

async fn max_age_for(tx: &mut Tx, tenant_id: Uuid, source_system: &str) -> ApiResult<i64> {
    let configured: Option<i64> = sqlx::query_scalar(
        "SELECT max_age_seconds FROM source_freshness_policies
          WHERE tenant_id = $1 AND source_system = $2",
    )
    .bind(tenant_id)
    .bind(source_system)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(configured.unwrap_or(DEFAULT_MAX_AGE_SECONDS))
}

/// Whether the tenant agreed a freshness limit for this source system, as
/// opposed to running on the platform default.
async fn limit_agreed(tx: &mut Tx, tenant_id: Uuid, source_system: &str) -> ApiResult<bool> {
    let configured: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM source_freshness_policies
          WHERE tenant_id = $1 AND source_system = $2",
    )
    .bind(tenant_id)
    .bind(source_system)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(configured.is_some())
}

async fn last_ingested_at(
    tx: &mut Tx,
    tenant_id: Uuid,
    source_system: &str,
) -> ApiResult<Option<DateTime<Utc>>> {
    Ok(sqlx::query_scalar(
        "SELECT MAX(v.ingested_at)
           FROM source_record_versions v
           JOIN source_records sr ON sr.tenant_id = v.tenant_id AND sr.id = v.source_record_id
          WHERE v.tenant_id = $1 AND sr.source_system = $2",
    )
    .bind(tenant_id)
    .bind(source_system)
    .fetch_one(&mut **tx)
    .await?)
}

/// The sync health of every source system an event depends on.
///
/// A declared run that is not reconciled and a feed that has gone silent both
/// have to reach the closure gate: a high risk decision may not rest on data
/// the platform cannot show it holds.
pub async fn source_sync_health(
    tx: &mut Tx,
    tenant_id: Uuid,
    systems: &[String],
    as_of: DateTime<Utc>,
) -> ApiResult<Vec<SourceSyncHealth>> {
    let mut health = Vec::with_capacity(systems.len());
    for system in systems {
        let mut unreconciled_runs = Vec::new();
        for run in declared_runs(tx, tenant_id, system).await? {
            let reconciliation = reconciliation_for_run(tx, tenant_id, &run).await?;
            if !reconciliation.is_reconciled() {
                unreconciled_runs.push(run.declaration.sync_run_id.clone());
            }
        }
        let max_age_seconds = max_age_for(tx, tenant_id, system).await?;
        let last = last_ingested_at(tx, tenant_id, system).await?;
        let (contract_risk, contract_gaps) =
            match crate::routes::contract::load_contract(tx, tenant_id, system).await? {
                None => (None, Vec::new()),
                Some(contract) => {
                    let assessment = crate::routes::contract::assess_system_contract(
                        tx, tenant_id, &contract, None,
                    )
                    .await?;
                    let gaps = assessment
                        .gaps
                        .iter()
                        .map(|gap| gap.code().to_string())
                        .collect();
                    (Some(contract.risk_level), gaps)
                }
            };
        health.push(SourceSyncHealth {
            source_system: system.clone(),
            freshness: assess_freshness(last, max_age_seconds, as_of),
            unreconciled_runs,
            contract_risk,
            contract_gaps,
        });
    }
    Ok(health)
}

// ----------------------------------------------------------------- rendering

/// The checkpoint of one source system, with the run that moved it there.
async fn checkpoint_json(tx: &mut Tx, tenant_id: Uuid, source_system: &str) -> ApiResult<Value> {
    let row = sqlx::query(
        "SELECT c.covered_through, r.sync_run_id
           FROM source_sync_checkpoints c
           JOIN source_sync_runs r ON r.tenant_id = c.tenant_id AND r.id = c.last_run_pk
          WHERE c.tenant_id = $1 AND c.source_system = $2",
    )
    .bind(tenant_id)
    .bind(source_system)
    .fetch_optional(&mut **tx)
    .await?;

    Ok(match row {
        Some(row) => json!({
            "covered_through": row.get::<DateTime<Utc>, _>("covered_through"),
            "last_sync_run_id": row.get::<String, _>("sync_run_id"),
        }),
        None => Value::Null,
    })
}

fn reconciliation_json(reconciliation: &Reconciliation) -> Value {
    json!({
        "declared_record_count": reconciliation.declared_record_count,
        "ingested_record_count": reconciliation.ingested_record_count,
        "difference": reconciliation.difference,
        "explained_difference": reconciliation.explained_difference,
        "declared_quantity": reconciliation.declared_quantity,
        "ingested_quantity": reconciliation.ingested_quantity,
        "quantity_difference": reconciliation.quantity_difference,
        "explained_quantity_difference": reconciliation.explained_quantity_difference,
        "quantity_missing_records": reconciliation.quantity_missing_records,
        "unit_mismatches": reconciliation.unit_mismatches,
        "out_of_window_records": reconciliation.out_of_window_records,
        "already_covered_records": reconciliation.already_covered_records,
        "effective_window_start": reconciliation.effective_window_start,
        "effective_window_end": reconciliation.effective_window_end,
        "status": reconciliation.status.as_str(),
        "reconciled": reconciliation.is_reconciled(),
    })
}

fn run_json(run: &DeclaredRun, reconciliation: &Reconciliation) -> Value {
    json!({
        "id": run.id,
        "source_system": run.declaration.source_system,
        "sync_run_id": run.declaration.sync_run_id,
        "declared_record_count": run.declaration.declared_record_count,
        "declared_quantity": run.declaration.declared_quantity,
        "unit": run.declaration.unit,
        "window_start": run.declaration.window_start,
        "window_end": run.declaration.window_end,
        "run_kind": run.declaration.run_kind.as_str(),
        "snapshot_boundary": run.declaration.snapshot_boundary,
        "covered_through": run.declaration.covered_through,
        "declared_at": run.declared_at,
        "reconciliation": reconciliation_json(reconciliation),
    })
}

fn escalation_json(escalation: &Escalation) -> Value {
    json!({
        "source_system": escalation.source_system,
        "risk_level": escalation.risk_level.as_str(),
        "business_owner": escalation.business_owner,
        "interface_owner": escalation.interface_owner,
        "reasons": escalation
            .reasons
            .iter()
            .map(|reason| match reason {
                EscalationReason::UnreconciledRun { sync_run_id } => json!({
                    "reason": reason.as_str(),
                    "sync_run_id": sync_run_id,
                }),
                EscalationReason::NeverSynced => json!({ "reason": reason.as_str() }),
                EscalationReason::EvidenceStale {
                    age_seconds,
                    max_age_seconds,
                } => json!({
                    "reason": reason.as_str(),
                    "age_seconds": age_seconds,
                    "max_age_seconds": max_age_seconds,
                }),
                EscalationReason::ContractNotReady { gaps } => json!({
                    "reason": reason.as_str(),
                    "gaps": gaps,
                }),
            })
            .collect::<Vec<_>>(),
    })
}

fn freshness_json(
    source_system: &str,
    freshness: FreshnessStatus,
    max_age_seconds: i64,
    last_ingested_at: Option<DateTime<Utc>>,
    declared_run_count: usize,
    unreconciled_runs: &[String],
    responsibility: Option<&SourceResponsibility>,
    escalation: Option<&Escalation>,
    limit_is_agreed: bool,
    checkpoint: Value,
) -> Value {
    let mut rendered = json!({
        "source_system": source_system,
        "max_age_seconds": max_age_seconds,
        "last_ingested_at": last_ingested_at,
        "status": freshness.as_str(),
        "declared_run_count": declared_run_count,
        "unreconciled_runs": unreconciled_runs,
        "freshness_limit_agreed": limit_is_agreed,
        "checkpoint": checkpoint,
        "responsibility": responsibility.map(crate::routes::responsibility::responsibility_json),
        "escalation": escalation.map(escalation_json),
    });
    if let FreshnessStatus::Stale {
        age_seconds,
        max_age_seconds,
    } = freshness
    {
        rendered["age_seconds"] = json!(age_seconds);
        rendered["max_age_seconds"] = json!(max_age_seconds);
    }
    rendered
}

// ------------------------------------------------------------------ handlers

/// `POST /api/v1/sync-runs`
pub async fn declare_sync_run(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(
        &state,
        Action::RecordSourceFact,
        Some("SOURCE_SYNC_RUN"),
        None,
    )
    .await?;

    let mut declaration = SyncDeclaration {
        source_system: req_str(&payload, "source_system")?,
        sync_run_id: req_str(&payload, "sync_run_id")?,
        declared_record_count: req_i64(&payload, "declared_record_count")?,
        declared_quantity: req_i64(&payload, "declared_quantity")?,
        unit: req_str(&payload, "unit")?,
        window_start: req_datetime(&payload, "window_start")?,
        window_end: req_datetime(&payload, "window_end")?,
        run_kind: match opt_str(&payload, "run_kind") {
            Some(raw) => parse_run_kind(&raw).map_err(|error| sync_error(&error))?,
            None => RunKind::Incremental,
        },
        snapshot_boundary: opt_datetime(&payload, "snapshot_boundary")?,
        covered_through: None,
    };
    assert_source_system_allowed(ctx.actor(), &declaration.source_system)
        .map_err(|denial| crate::routes::denial_error(&denial))?;

    let is_dry_run = dry_run(&payload);
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    declaration.covered_through =
        covered_through_for(&mut tx, ctx.tenant_id(), &declaration.source_system).await?;
    validate_declaration(&declaration).map_err(|error| sync_error(&error))?;

    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM source_sync_runs
          WHERE tenant_id = $1 AND source_system = $2 AND sync_run_id = $3",
    )
    .bind(ctx.tenant_id())
    .bind(&declaration.source_system)
    .bind(&declaration.sync_run_id)
    .fetch_optional(&mut *tx)
    .await?;

    if let Some(existing_id) = existing {
        let run = load_run(&mut tx, ctx.tenant_id(), existing_id).await?;
        let same = run.declaration.declared_record_count == declaration.declared_record_count
            && run.declaration.declared_quantity == declaration.declared_quantity
            && run.declaration.unit == declaration.unit
            && run.declaration.window_start == declaration.window_start
            && run.declaration.window_end == declaration.window_end
            && run.declaration.run_kind == declaration.run_kind
            && run.declaration.snapshot_boundary == declaration.snapshot_boundary;
        if !same {
            tx.rollback().await.ok();
            return Err(ApiError::conflict(
                "SYNC_RUN_DECLARATION_CONFLICT",
                "this sync run was already declared with a different count, quantity, unit, window or snapshot boundary",
            ));
        }
        let reconciliation = reconciliation_for_run(&mut tx, ctx.tenant_id(), &run).await?;
        tx.commit().await?;
        return Ok(json_response(
            StatusCode::OK,
            run_json(&run, &reconciliation),
        ));
    }

    let id = Uuid::new_v4();
    let declared_at = Utc::now();
    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "id": id,
                "source_system": declaration.source_system,
                "sync_run_id": declaration.sync_run_id,
                "declared_record_count": declaration.declared_record_count,
                "declared_quantity": declaration.declared_quantity,
                "unit": declaration.unit,
                "window_start": declaration.window_start,
                "window_end": declaration.window_end,
                "run_kind": declaration.run_kind.as_str(),
                "snapshot_boundary": declaration.snapshot_boundary,
                "covered_through": declaration.covered_through,
                "declared_at": declared_at,
                "dry_run": true,
            }),
        ));
    }

    sqlx::query(
        "INSERT INTO source_sync_runs
            (id, tenant_id, source_system, sync_run_id, declared_record_count,
             declared_quantity, unit, window_start, window_end, run_kind, snapshot_boundary,
             covered_through, declared_by_actor_id, declared_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(id)
    .bind(ctx.tenant_id())
    .bind(&declaration.source_system)
    .bind(&declaration.sync_run_id)
    .bind(declaration.declared_record_count)
    .bind(declaration.declared_quantity)
    .bind(&declaration.unit)
    .bind(declaration.window_start)
    .bind(declaration.window_end)
    .bind(declaration.run_kind.as_str())
    .bind(declaration.snapshot_boundary)
    .bind(declaration.covered_through)
    .bind(ctx.actor_id())
    .bind(declared_at)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SYNC_RUN_DECLARED",
            "SOURCE",
            json!({
                "source_system": declaration.source_system,
                "sync_run_id": declaration.sync_run_id,
                "declared_record_count": declaration.declared_record_count,
                "declared_quantity": declaration.declared_quantity,
                "unit": declaration.unit,
                "window_start": declaration.window_start,
                "window_end": declaration.window_end,
                "run_kind": declaration.run_kind.as_str(),
                "snapshot_boundary": declaration.snapshot_boundary,
                "covered_through": declaration.covered_through,
            }),
        )
        .object("SOURCE_SYNC_RUN", id)
        .request(ctx.request_id),
    )
    .await?;

    let run = load_run(&mut tx, ctx.tenant_id(), id).await?;
    let reconciliation = reconciliation_for_run(&mut tx, ctx.tenant_id(), &run).await?;
    advance_checkpoint(&mut tx, &ctx, &run, &reconciliation).await?;
    tx.commit().await?;

    Ok(json_response(
        StatusCode::CREATED,
        run_json(&run, &reconciliation),
    ))
}

/// `GET /api/v1/sync-runs`
pub async fn list_sync_runs(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some("SOURCE_SYNC_RUN"), None)
        .await?;
    let limit = query.resolved(200, 1000);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let ids: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM source_sync_runs WHERE tenant_id = $1
          ORDER BY declared_at DESC, id DESC LIMIT $2",
    )
    .bind(ctx.tenant_id())
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;

    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        let run = load_run(&mut tx, ctx.tenant_id(), id).await?;
        let reconciliation = reconciliation_for_run(&mut tx, ctx.tenant_id(), &run).await?;
        items.push(run_json(&run, &reconciliation));
    }
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `GET /api/v1/sync-runs/{id}`
pub async fn sync_run_detail(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let id = parse_uuid(&id, "id")?;
    ctx.authorize(&state, Action::Read, Some("SOURCE_SYNC_RUN"), Some(id))
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let run = load_run(&mut tx, ctx.tenant_id(), id).await?;
    let reconciliation = reconciliation_for_run(&mut tx, ctx.tenant_id(), &run).await?;
    let explanation_rows = sqlx::query(
        "SELECT id, dimension, difference, reason, named_owner, recorded_at
           FROM source_sync_explanations
          WHERE tenant_id = $1 AND sync_run_pk = $2 ORDER BY recorded_at ASC, id ASC",
    )
    .bind(ctx.tenant_id())
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut rendered = run_json(&run, &reconciliation);
    rendered["explanations"] = json!(explanation_rows
        .iter()
        .map(|row| json!({
            "id": row.get::<Uuid, _>("id"),
            "dimension": row.get::<String, _>("dimension"),
            "difference": row.get::<i64, _>("difference"),
            "reason": row.get::<String, _>("reason"),
            "named_owner": row.get::<String, _>("named_owner"),
            "recorded_at": row.get::<DateTime<Utc>, _>("recorded_at"),
        }))
        .collect::<Vec<_>>());
    Ok(json_response(StatusCode::OK, rendered))
}

/// `POST /api/v1/sync-runs/{id}/explanations`
///
/// Explaining a difference is a human act: an agent or a connector may never
/// sign off on why a source system delivered less than it declared.
pub async fn record_explanation(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    if ctx.actor().kind != IdentityKind::Human {
        security_audit(
            &state,
            &ctx,
            "SECURITY_SYNC_EXPLANATION_REJECTED",
            Some("SOURCE_SYNC_RUN"),
            Some(id),
            json!({ "actor_kind": ctx.actor_kind() }),
        )
        .await;
        return Err(ApiError::forbidden(
            "SYNC_EXPLANATION_HUMAN_ONLY",
            "only a human identity may explain a reconciliation difference",
        ));
    }

    ctx.authorize(
        &state,
        Action::WriteRecord,
        Some("SOURCE_SYNC_RUN"),
        Some(id),
    )
    .await?;

    let explanation = SyncExplanation {
        dimension: parse_dimension(&req_str(&payload, "dimension")?)
            .map_err(|error| sync_error(&error))?,
        difference: req_i64(&payload, "difference")?,
        reason: req_str(&payload, "reason")?,
        named_owner: req_str(&payload, "named_owner")?,
    };
    validate_explanation(&explanation).map_err(|error| sync_error(&error))?;

    let is_dry_run = dry_run(&payload);
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let run = load_run(&mut tx, ctx.tenant_id(), id).await?;
    let before = reconciliation_for_run(&mut tx, ctx.tenant_id(), &run).await?;
    if before.is_reconciled() {
        tx.rollback().await.ok();
        return Err(ApiError::unprocessable(
            "SYNC_EXPLANATION_WITHOUT_DIFFERENCE",
            "an explanation may only be recorded for a difference",
        ));
    }

    // The dimension has to be one that actually differs, so an explanation can
    // never be filed against a gap that does not exist.
    let dimension_difference = match explanation.dimension {
        ExplanationDimension::RecordCount => before.difference,
        ExplanationDimension::Quantity => before.quantity_difference,
    };
    if dimension_difference == 0 {
        tx.rollback().await.ok();
        return Err(ApiError::unprocessable(
            "SYNC_EXPLANATION_WITHOUT_DIFFERENCE",
            "this dimension has no difference to explain",
        ));
    }

    if is_dry_run {
        tx.rollback().await.ok();
        let mut rendered = run_json(&run, &before);
        rendered["dry_run"] = json!(true);
        return Ok(json_response(StatusCode::OK, rendered));
    }

    let explanation_id = Uuid::new_v4();
    let recorded_at = Utc::now();
    sqlx::query(
        "INSERT INTO source_sync_explanations
            (id, tenant_id, sync_run_pk, dimension, difference, reason, named_owner,
             recorded_by_actor_id, recorded_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(explanation_id)
    .bind(ctx.tenant_id())
    .bind(id)
    .bind(explanation.dimension.as_str())
    .bind(explanation.difference)
    .bind(&explanation.reason)
    .bind(&explanation.named_owner)
    .bind(ctx.actor_id())
    .bind(recorded_at)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SYNC_EXPLANATION_RECORDED",
            "SOURCE",
            json!({
                "source_system": run.declaration.source_system,
                "sync_run_id": run.declaration.sync_run_id,
                "dimension": explanation.dimension.as_str(),
                "difference": explanation.difference,
                "reason": explanation.reason,
                "named_owner": explanation.named_owner,
            }),
        )
        .object("SOURCE_SYNC_RUN", id)
        .request(ctx.request_id),
    )
    .await?;

    let reconciliation = reconciliation_for_run(&mut tx, ctx.tenant_id(), &run).await?;
    advance_checkpoint(&mut tx, &ctx, &run, &reconciliation).await?;
    tx.commit().await?;

    let mut rendered = run_json(&run, &reconciliation);
    rendered["explanation"] = json!({
        "id": explanation_id,
        "dimension": explanation.dimension.as_str(),
        "difference": explanation.difference,
        "reason": explanation.reason,
        "named_owner": explanation.named_owner,
        "recorded_at": recorded_at,
    });
    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `GET /api/v1/source-freshness`
pub async fn list_source_freshness(
    State(state): State<AppState>,
    ctx: ReqCtx,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some("SOURCE_FRESHNESS"), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let systems: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT source_system FROM source_records WHERE tenant_id = $1
         UNION SELECT DISTINCT source_system FROM source_sync_runs WHERE tenant_id = $1
         UNION SELECT source_system FROM source_freshness_policies WHERE tenant_id = $1
         ORDER BY 1",
    )
    .bind(ctx.tenant_id())
    .fetch_all(&mut *tx)
    .await?;

    let as_of = Utc::now();
    let mut items = Vec::with_capacity(systems.len());
    for system in &systems {
        let runs = declared_runs(&mut tx, ctx.tenant_id(), system).await?;
        let health = source_sync_health(
            &mut tx,
            ctx.tenant_id(),
            std::slice::from_ref(system),
            as_of,
        )
        .await?
        .remove(0);
        let max_age_seconds = max_age_for(&mut tx, ctx.tenant_id(), system).await?;
        let last = last_ingested_at(&mut tx, ctx.tenant_id(), system).await?;
        let responsibility =
            crate::routes::responsibility::load_responsibility(&mut tx, ctx.tenant_id(), system)
                .await?;
        let escalation = escalation_for(&health, responsibility.as_ref());
        let limit_is_agreed = limit_agreed(&mut tx, ctx.tenant_id(), system).await?;
        let checkpoint = checkpoint_json(&mut tx, ctx.tenant_id(), system).await?;
        items.push(freshness_json(
            system,
            health.freshness,
            max_age_seconds,
            last,
            runs.len(),
            &health.unreconciled_runs,
            responsibility.as_ref(),
            escalation.as_ref(),
            limit_is_agreed,
            checkpoint,
        ));
    }
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "as_of": as_of, "total": items.len() }),
    ))
}

/// `PUT /api/v1/source-freshness/{source_system}`
pub async fn set_freshness_policy(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(source_system): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;

    if ctx.actor().kind != IdentityKind::Human {
        security_audit(
            &state,
            &ctx,
            "SECURITY_FRESHNESS_POLICY_REJECTED",
            Some("SOURCE_FRESHNESS_POLICY"),
            None,
            json!({ "actor_kind": ctx.actor_kind(), "source_system": source_system }),
        )
        .await;
        return Err(ApiError::forbidden(
            "FRESHNESS_POLICY_HUMAN_ONLY",
            "only a human identity may set a source freshness limit",
        ));
    }

    ctx.authorize(
        &state,
        Action::WriteRecord,
        Some("SOURCE_FRESHNESS_POLICY"),
        None,
    )
    .await?;

    let max_age_seconds = req_i64(&payload, "max_age_seconds")?;
    if max_age_seconds <= 0 {
        return Err(ApiError::validation(
            "`max_age_seconds` must be greater than zero",
        ));
    }

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    sqlx::query(
        "INSERT INTO source_freshness_policies
            (tenant_id, source_system, max_age_seconds, set_by_actor_id, set_at)
         VALUES ($1,$2,$3,$4,now())
         ON CONFLICT (tenant_id, source_system)
         DO UPDATE SET max_age_seconds = EXCLUDED.max_age_seconds,
                       set_by_actor_id = EXCLUDED.set_by_actor_id,
                       set_at = now()",
    )
    .bind(ctx.tenant_id())
    .bind(&source_system)
    .bind(max_age_seconds)
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SOURCE_FRESHNESS_POLICY_SET",
            "SOURCE",
            json!({
                "source_system": source_system,
                "max_age_seconds": max_age_seconds,
            }),
        )
        .request(ctx.request_id),
    )
    .await?;
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "source_system": source_system,
            "max_age_seconds": max_age_seconds,
        }),
    ))
}
