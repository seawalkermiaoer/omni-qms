//! Final plan section 3 items 3 and 8: the source data contract and the
//! readiness diagnostic.
//!
//! Agreeing what a record must contain is a human act: an agent or a connector
//! may never declare the completeness denominator or the latency a dataset has
//! to meet. The diagnostic then measures what was actually ingested against that
//! contract and reports field anomalies, unmapped fields and the failure
//! samples behind them.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    dry_run, field, json_response, opt_datetime, opt_i64, opt_str, parse_body, req_i64, req_str,
    security_audit, AuthorizeExt, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::change_identification::ChangeScheme;
use qms_kernel::contract::{
    assess_contract, validate_contract, CompletenessDenominator, ContractAssessment, ContractError,
    ContractRecord, DataContract, FieldKind, ReadinessGap, RequiredField,
};
use qms_kernel::gate::{Action, IdentityKind};
use qms_kernel::responsibility::RiskLevel;

/// The diagnostic returns the first anomalies as failure samples instead of an
/// unbounded list; the total stays exact.
const FAILURE_SAMPLE_LIMIT: usize = 50;

const COLUMNS: &str = "source_system, dataset, risk_level, required_fields, mapped_fields, \
                       denominator, minimum_completeness_bps, max_age_seconds, history_from, \
                       history_to, version_scheme";

fn contract_error(error: &ContractError) -> ApiError {
    ApiError::unprocessable(error.code(), error.message())
}

fn required_fields_from(value: &Value) -> ApiResult<Vec<RequiredField>> {
    let items = value.as_array().ok_or_else(|| {
        ApiError::validation("`required_fields` has to be an array of {path, kind} objects")
    })?;

    items
        .iter()
        .map(|item| {
            let path = item
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::validation("every required field needs a `path`"))?;
            let raw_kind = item
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| ApiError::validation("every required field needs a `kind`"))?;
            let kind = FieldKind::parse(raw_kind).ok_or_else(|| {
                contract_error(&ContractError::FieldKindInvalid(raw_kind.to_string()))
            })?;
            Ok(RequiredField {
                path: path.to_string(),
                kind,
            })
        })
        .collect()
}

fn mapped_fields_from(value: &Value) -> ApiResult<Vec<String>> {
    let items = value
        .as_array()
        .ok_or_else(|| ApiError::validation("`mapped_fields` has to be an array of paths"))?;

    items
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_string)
                .ok_or_else(|| ApiError::validation("every mapped field has to be a path string"))
        })
        .collect()
}

fn contract_json(contract: &DataContract) -> Value {
    json!({
        "source_system": contract.source_system,
        "dataset": contract.dataset,
        "risk_level": contract.risk_level.as_str(),
        "required_fields": contract
            .required_fields
            .iter()
            .map(|field| json!({ "path": field.path, "kind": field.kind.as_str() }))
            .collect::<Vec<_>>(),
        "mapped_fields": contract.mapped_fields,
        "denominator": contract.denominator.as_str(),
        "minimum_completeness_bps": contract.minimum_completeness_bps,
        "max_age_seconds": contract.max_age_seconds,
        "history_from": contract.history_from,
        "history_to": contract.history_to,
        "version_scheme": contract.version_scheme.as_str(),
    })
}

fn contract_from_row(row: &sqlx::postgres::PgRow) -> ApiResult<DataContract> {
    let risk_level: String = row.get("risk_level");
    let risk_level = RiskLevel::parse(&risk_level)
        .ok_or_else(|| contract_error(&ContractError::RiskLevelInvalid(risk_level.clone())))?;

    let denominator: String = row.get("denominator");
    let denominator = CompletenessDenominator::parse(&denominator)
        .ok_or_else(|| contract_error(&ContractError::DenominatorInvalid(denominator.clone())))?;

    let version_scheme: String = row.get("version_scheme");
    let version_scheme = ChangeScheme::parse(&version_scheme).ok_or_else(|| {
        contract_error(&ContractError::VersionSchemeInvalid(version_scheme.clone()))
    })?;

    Ok(DataContract {
        source_system: row.get("source_system"),
        dataset: row.get("dataset"),
        risk_level,
        required_fields: required_fields_from(&row.get::<Value, _>("required_fields"))?,
        mapped_fields: mapped_fields_from(&row.get::<Value, _>("mapped_fields"))?,
        denominator,
        minimum_completeness_bps: row.get("minimum_completeness_bps"),
        max_age_seconds: row.get("max_age_seconds"),
        history_from: row.get("history_from"),
        history_to: row.get("history_to"),
        version_scheme,
    })
}

pub async fn load_contract(
    tx: &mut Tx,
    tenant_id: Uuid,
    source_system: &str,
) -> ApiResult<Option<DataContract>> {
    let row = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM source_data_contracts
          WHERE tenant_id = $1 AND source_system = $2"
    ))
    .bind(tenant_id)
    .bind(source_system)
    .fetch_optional(&mut **tx)
    .await?;

    row.as_ref().map(contract_from_row).transpose()
}

/// `GET /api/v1/source-contracts`
pub async fn list_source_contracts(
    State(state): State<AppState>,
    ctx: ReqCtx,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some("SOURCE_CONTRACT"), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM source_data_contracts
          WHERE tenant_id = $1 ORDER BY source_system ASC"
    ))
    .bind(ctx.tenant_id())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        items.push(contract_json(&contract_from_row(row)?));
    }

    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `PUT /api/v1/source-contracts/{source_system}`
pub async fn set_source_contract(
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
            "SECURITY_CONTRACT_REJECTED",
            Some("SOURCE_CONTRACT"),
            None,
            json!({ "actor_kind": ctx.actor_kind(), "source_system": source_system }),
        )
        .await;
        return Err(ApiError::forbidden(
            "CONTRACT_HUMAN_ONLY",
            "only a human identity may agree a source data contract",
        ));
    }

    ctx.authorize(&state, Action::WriteRecord, Some("SOURCE_CONTRACT"), None)
        .await?;

    let risk_level_raw = req_str(&payload, "risk_level")?;
    let risk_level = RiskLevel::parse(&risk_level_raw)
        .ok_or_else(|| contract_error(&ContractError::RiskLevelInvalid(risk_level_raw.clone())))?;

    let denominator_raw = req_str(&payload, "denominator")?;
    let denominator = CompletenessDenominator::parse(&denominator_raw).ok_or_else(|| {
        contract_error(&ContractError::DenominatorInvalid(denominator_raw.clone()))
    })?;

    let required_fields = required_fields_from(
        field(&payload, "required_fields")
            .ok_or_else(|| ApiError::validation("`required_fields` is required"))?,
    )?;
    let mapped_fields = mapped_fields_from(
        field(&payload, "mapped_fields")
            .ok_or_else(|| ApiError::validation("`mapped_fields` is required"))?,
    )?;

    // A source system that reports no version has to say so in its contract;
    // without that declaration the platform refuses versionless records rather
    // than inventing a version for them.
    let version_scheme = match opt_str(&payload, "version_scheme") {
        Some(raw) => ChangeScheme::parse(raw.trim())
            .ok_or_else(|| contract_error(&ContractError::VersionSchemeInvalid(raw.clone())))?,
        None => ChangeScheme::SourceVersion,
    };

    let contract = DataContract {
        source_system: source_system.clone(),
        dataset: req_str(&payload, "dataset")?,
        risk_level,
        required_fields,
        mapped_fields,
        denominator,
        minimum_completeness_bps: req_i64(&payload, "minimum_completeness_bps")?,
        max_age_seconds: opt_i64(&payload, "max_age_seconds"),
        history_from: opt_datetime(&payload, "history_from")?,
        history_to: opt_datetime(&payload, "history_to")?,
        version_scheme,
    };
    validate_contract(&contract).map_err(|error| contract_error(&error))?;

    let is_dry_run = dry_run(&payload);
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;

    if is_dry_run {
        tx.rollback().await.ok();
        let mut rendered = contract_json(&contract);
        rendered["dry_run"] = json!(true);
        return Ok(json_response(StatusCode::OK, rendered));
    }

    sqlx::query(
        "INSERT INTO source_data_contracts
            (tenant_id, source_system, dataset, risk_level, required_fields, mapped_fields,
             denominator, minimum_completeness_bps, max_age_seconds, history_from, history_to,
             version_scheme, set_by_actor_id, set_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,now())
         ON CONFLICT (tenant_id, source_system)
         DO UPDATE SET dataset = EXCLUDED.dataset,
                       risk_level = EXCLUDED.risk_level,
                       required_fields = EXCLUDED.required_fields,
                       mapped_fields = EXCLUDED.mapped_fields,
                       denominator = EXCLUDED.denominator,
                       minimum_completeness_bps = EXCLUDED.minimum_completeness_bps,
                       max_age_seconds = EXCLUDED.max_age_seconds,
                       history_from = EXCLUDED.history_from,
                       history_to = EXCLUDED.history_to,
                       version_scheme = EXCLUDED.version_scheme,
                       set_by_actor_id = EXCLUDED.set_by_actor_id,
                       set_at = now()",
    )
    .bind(ctx.tenant_id())
    .bind(&contract.source_system)
    .bind(&contract.dataset)
    .bind(contract.risk_level.as_str())
    .bind(contract_json(&contract)["required_fields"].clone())
    .bind(contract_json(&contract)["mapped_fields"].clone())
    .bind(contract.denominator.as_str())
    .bind(contract.minimum_completeness_bps)
    .bind(contract.max_age_seconds)
    .bind(contract.history_from)
    .bind(contract.history_to)
    .bind(contract.version_scheme.as_str())
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SOURCE_CONTRACT_SET",
            "SOURCE",
            contract_json(&contract),
        )
        .request(ctx.request_id),
    )
    .await?;
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, contract_json(&contract)))
}

#[derive(Debug, Deserialize, Default)]
pub struct ReadinessQuery {
    pub sync_run_id: Option<String>,
}

fn gap_json(gap: &ReadinessGap) -> Value {
    match gap {
        ReadinessGap::DenominatorUnknown => json!({ "code": gap.code() }),
        ReadinessGap::CompletenessBelowMinimum {
            completeness_bps,
            minimum_bps,
        } => json!({
            "code": gap.code(),
            "completeness_bps": completeness_bps,
            "minimum_bps": minimum_bps,
        }),
        ReadinessGap::FieldAnomalies { count } => json!({ "code": gap.code(), "count": count }),
        ReadinessGap::UnmappedFields { fields } => {
            json!({ "code": gap.code(), "fields": fields })
        }
        ReadinessGap::HistoryNotCovered {
            required_from,
            required_to,
            covered_from,
            covered_to,
        } => json!({
            "code": gap.code(),
            "required_from": required_from,
            "required_to": required_to,
            "covered_from": covered_from,
            "covered_to": covered_to,
        }),
    }
}

fn readiness_json(
    contract: &DataContract,
    sync_run_id: Option<&str>,
    assessment: &ContractAssessment,
) -> Value {
    json!({
        "source_system": contract.source_system,
        "dataset": contract.dataset,
        "risk_level": contract.risk_level.as_str(),
        "sync_run_id": sync_run_id,
        "denominator_basis": assessment.denominator_basis.as_str(),
        "denominator": assessment.denominator,
        "assessed_records": assessment.assessed_records,
        "complete_records": assessment.complete_records,
        "completeness_bps": assessment.completeness_bps,
        "minimum_completeness_bps": contract.minimum_completeness_bps,
        "field_anomaly_total": assessment.field_anomalies.len(),
        "failure_samples": assessment
            .field_anomalies
            .iter()
            .take(FAILURE_SAMPLE_LIMIT)
            .map(|anomaly| json!({
                "source_record_id": anomaly.source_record_id,
                "path": anomaly.path,
                "kind": anomaly.kind.as_str(),
            }))
            .collect::<Vec<_>>(),
        "unmapped_fields": assessment.unmapped_fields,
        "gaps": assessment.gaps.iter().map(gap_json).collect::<Vec<_>>(),
        "ready": assessment.is_ready(),
    })
}

/// Measures what was ingested against the agreed contract.
///
/// Without `sync_run_id` every ingested record of the system is measured and a
/// declared denominator stays unknown instead of being invented.
pub async fn assess_system_contract(
    tx: &mut Tx,
    tenant_id: Uuid,
    contract: &DataContract,
    sync_run_id: Option<&str>,
) -> ApiResult<ContractAssessment> {
    let declared_record_count = match sync_run_id {
        Some(sync_run_id) => Some(
            sqlx::query_scalar::<_, i64>(
                "SELECT declared_record_count FROM source_sync_runs
                  WHERE tenant_id = $1 AND source_system = $2 AND sync_run_id = $3",
            )
            .bind(tenant_id)
            .bind(&contract.source_system)
            .bind(sync_run_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or_else(|| {
                ApiError::not_found("SYNC_RUN_NOT_FOUND", "the sync run does not exist")
            })?,
        ),
        None => None,
    };

    let rows = sqlx::query(
        "SELECT r.source_record_id, v.payload, v.occurred_at
           FROM source_records r
           JOIN source_record_versions v
             ON v.tenant_id = r.tenant_id
            AND v.source_record_id = r.id
            AND v.version = r.current_version
          WHERE r.tenant_id = $1 AND r.source_system = $2
            AND r.deleted_at IS NULL
            AND ($3::text IS NULL OR v.sync_run_id = $3)
          ORDER BY r.source_record_id ASC",
    )
    .bind(tenant_id)
    .bind(&contract.source_system)
    .bind(sync_run_id)
    .fetch_all(&mut **tx)
    .await?;

    let mut records = Vec::with_capacity(rows.len());
    let mut covered_from: Option<DateTime<Utc>> = None;
    let mut covered_to: Option<DateTime<Utc>> = None;
    for row in &rows {
        let occurred_at: DateTime<Utc> = row.get("occurred_at");
        covered_from = Some(covered_from.map_or(occurred_at, |current| current.min(occurred_at)));
        covered_to = Some(covered_to.map_or(occurred_at, |current| current.max(occurred_at)));
        records.push(ContractRecord {
            source_record_id: row.get("source_record_id"),
            payload: row.get("payload"),
        });
    }

    assess_contract(
        contract,
        &records,
        declared_record_count,
        covered_from,
        covered_to,
    )
    .map_err(|error| contract_error(&error))
}

/// `GET /api/v1/source-contracts/{source_system}/readiness`
///
/// Without `sync_run_id` the diagnostic measures every ingested record of the
/// system and reports that a declared denominator is unknown rather than
/// inventing one.
pub async fn contract_readiness(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(source_system): Path<String>,
    Query(query): Query<ReadinessQuery>,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some("SOURCE_CONTRACT"), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let contract = load_contract(&mut tx, ctx.tenant_id(), &source_system)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "SOURCE_CONTRACT_NOT_FOUND",
                "no data contract is registered for this source system",
            )
        })?;

    let assessment = assess_system_contract(
        &mut tx,
        ctx.tenant_id(),
        &contract,
        query.sync_run_id.as_deref(),
    )
    .await?;
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        readiness_json(&contract, query.sync_run_id.as_deref(), &assessment),
    ))
}
