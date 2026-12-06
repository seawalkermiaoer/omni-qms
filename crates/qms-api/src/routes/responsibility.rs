//! Final plan section 3 item 1 and section 9 gate 1: the data source
//! responsibility matrix.
//!
//! A dataset may only support a quality decision when the platform can name the
//! business owner and the interface owner who answer for it. Registering an
//! entry is a human act: an agent or a connector may never declare who is
//! accountable for a source system.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    dry_run, json_response, parse_body, req_str, security_audit, AuthorizeExt, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::gate::{Action, IdentityKind};
use qms_kernel::responsibility::{
    validate_responsibility, ResponsibilityError, RiskLevel, SourceResponsibility,
};

fn responsibility_error(error: &ResponsibilityError) -> ApiError {
    ApiError::unprocessable(error.code(), error.message())
}

pub fn responsibility_json(entry: &SourceResponsibility) -> Value {
    json!({
        "source_system": entry.source_system,
        "dataset": entry.dataset,
        "master_system": entry.master_system,
        "business_owner": entry.business_owner,
        "interface_owner": entry.interface_owner,
        "access_scope": entry.access_scope,
        "quality_purpose": entry.quality_purpose,
        "retention_requirement": entry.retention_requirement,
        "risk_level": entry.risk_level.as_str(),
    })
}

fn entry_from_row(row: &sqlx::postgres::PgRow) -> ApiResult<SourceResponsibility> {
    let risk_level: String = row.get("risk_level");
    let risk_level = RiskLevel::parse(&risk_level).ok_or_else(|| {
        responsibility_error(&ResponsibilityError::RiskLevelInvalid(risk_level.clone()))
    })?;
    Ok(SourceResponsibility {
        source_system: row.get("source_system"),
        dataset: row.get("dataset"),
        master_system: row.get("master_system"),
        business_owner: row.get("business_owner"),
        interface_owner: row.get("interface_owner"),
        access_scope: row.get("access_scope"),
        quality_purpose: row.get("quality_purpose"),
        retention_requirement: row.get("retention_requirement"),
        risk_level,
    })
}

const COLUMNS: &str = "source_system, dataset, master_system, business_owner, interface_owner, \
                       access_scope, quality_purpose, retention_requirement, risk_level";

pub async fn load_responsibility(
    tx: &mut Tx,
    tenant_id: Uuid,
    source_system: &str,
) -> ApiResult<Option<SourceResponsibility>> {
    let row = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM source_responsibilities
          WHERE tenant_id = $1 AND source_system = $2"
    ))
    .bind(tenant_id)
    .bind(source_system)
    .fetch_optional(&mut **tx)
    .await?;

    row.as_ref().map(entry_from_row).transpose()
}

pub async fn list_responsibilities(
    tx: &mut Tx,
    tenant_id: Uuid,
) -> ApiResult<Vec<SourceResponsibility>> {
    let rows = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM source_responsibilities
          WHERE tenant_id = $1 ORDER BY source_system ASC"
    ))
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?;

    rows.iter().map(entry_from_row).collect()
}

/// `GET /api/v1/source-responsibilities`
pub async fn list_source_responsibilities(
    State(state): State<AppState>,
    ctx: ReqCtx,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some("SOURCE_RESPONSIBILITY"), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let entries = list_responsibilities(&mut tx, ctx.tenant_id()).await?;
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "items": entries.iter().map(responsibility_json).collect::<Vec<_>>(),
            "total": entries.len(),
        }),
    ))
}

/// `PUT /api/v1/source-responsibilities/{source_system}`
pub async fn set_source_responsibility(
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
            "SECURITY_RESPONSIBILITY_REJECTED",
            Some("SOURCE_RESPONSIBILITY"),
            None,
            json!({ "actor_kind": ctx.actor_kind(), "source_system": source_system }),
        )
        .await;
        return Err(ApiError::forbidden(
            "RESPONSIBILITY_HUMAN_ONLY",
            "only a human identity may register a data source responsibility",
        ));
    }

    ctx.authorize(
        &state,
        Action::WriteRecord,
        Some("SOURCE_RESPONSIBILITY"),
        None,
    )
    .await?;

    let risk_level_raw = req_str(&payload, "risk_level")?;
    let risk_level = RiskLevel::parse(&risk_level_raw).ok_or_else(|| {
        responsibility_error(&ResponsibilityError::RiskLevelInvalid(
            risk_level_raw.clone(),
        ))
    })?;

    let entry = SourceResponsibility {
        source_system: source_system.clone(),
        dataset: req_str(&payload, "dataset")?,
        master_system: req_str(&payload, "master_system")?,
        business_owner: req_str(&payload, "business_owner")?,
        interface_owner: req_str(&payload, "interface_owner")?,
        access_scope: req_str(&payload, "access_scope")?,
        quality_purpose: req_str(&payload, "quality_purpose")?,
        retention_requirement: req_str(&payload, "retention_requirement")?,
        risk_level,
    };
    validate_responsibility(&entry).map_err(|error| responsibility_error(&error))?;

    let is_dry_run = dry_run(&payload);
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;

    if is_dry_run {
        tx.rollback().await.ok();
        let mut rendered = responsibility_json(&entry);
        rendered["dry_run"] = json!(true);
        return Ok(json_response(StatusCode::OK, rendered));
    }

    sqlx::query(
        "INSERT INTO source_responsibilities
            (tenant_id, source_system, dataset, master_system, business_owner, interface_owner,
             access_scope, quality_purpose, retention_requirement, risk_level,
             set_by_actor_id, set_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,now())
         ON CONFLICT (tenant_id, source_system)
         DO UPDATE SET dataset = EXCLUDED.dataset,
                       master_system = EXCLUDED.master_system,
                       business_owner = EXCLUDED.business_owner,
                       interface_owner = EXCLUDED.interface_owner,
                       access_scope = EXCLUDED.access_scope,
                       quality_purpose = EXCLUDED.quality_purpose,
                       retention_requirement = EXCLUDED.retention_requirement,
                       risk_level = EXCLUDED.risk_level,
                       set_by_actor_id = EXCLUDED.set_by_actor_id,
                       set_at = now()",
    )
    .bind(ctx.tenant_id())
    .bind(&entry.source_system)
    .bind(&entry.dataset)
    .bind(&entry.master_system)
    .bind(&entry.business_owner)
    .bind(&entry.interface_owner)
    .bind(&entry.access_scope)
    .bind(&entry.quality_purpose)
    .bind(&entry.retention_requirement)
    .bind(entry.risk_level.as_str())
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SOURCE_RESPONSIBILITY_SET",
            "SOURCE",
            responsibility_json(&entry),
        )
        .request(ctx.request_id),
    )
    .await?;
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, responsibility_json(&entry)))
}
