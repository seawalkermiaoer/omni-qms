//! Final plan section 3 item 11 and section 6: the shipment block promise.
//!
//! A source system may only be promised to block shipments when it intercepts a
//! concurrent shipment atomically, and an atomic capability only counts together
//! with the race test that proves it. Where it does not, the platform records
//! the rectification or the named on-site fallback that stands behind the hold
//! and never states that shipments were blocked automatically.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    dry_run, json_response, opt_str, parse_body, req_str, security_audit, AuthorizeExt, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::gate::{Action, IdentityKind};
use qms_kernel::interception::{
    assess_interception, validate_interception, InterceptionAssessment, InterceptionBlocker,
    InterceptionCapability, InterceptionError, OnsiteFallback, SourceInterception,
};

fn interception_error(error: &InterceptionError) -> ApiError {
    ApiError::unprocessable(error.code(), error.message())
}

pub fn blocker_json(blocker: &InterceptionBlocker) -> Value {
    json!({
        "code": blocker.code(),
        "message": blocker.message(),
    })
}

pub fn blockers_json(blockers: &[InterceptionBlocker]) -> Vec<Value> {
    blockers.iter().map(blocker_json).collect()
}

fn entry_json(entry: Option<&SourceInterception>) -> Value {
    let Some(entry) = entry else {
        return Value::Null;
    };
    json!({
        "source_system": entry.source_system,
        "capability": entry.capability.as_str(),
        "concurrency_test_ref": entry.concurrency_test_ref,
        "remediation": entry.remediation,
        "onsite_fallback": entry.onsite_fallback.as_ref().map(|fallback| json!({
            "owner_name": fallback.owner_name,
            "instruction": fallback.instruction,
        })),
        "established_at": entry.established_at,
    })
}

fn assessment_json(
    assessment: &InterceptionAssessment,
    entry: Option<&SourceInterception>,
) -> Value {
    json!({
        "source_system": assessment.source_system,
        "may_promise_blocked": assessment.may_promise_blocked,
        "blockers": blockers_json(&assessment.blockers),
        "entry": entry_json(entry),
    })
}

const COLUMNS: &str = "source_system, capability, concurrency_test_ref, remediation, \
                       onsite_fallback_owner, onsite_fallback_instruction, set_at";

fn entry_from_row(row: &sqlx::postgres::PgRow) -> ApiResult<SourceInterception> {
    let capability: String = row.get("capability");
    let capability = InterceptionCapability::parse(&capability).ok_or_else(|| {
        interception_error(&InterceptionError::CapabilityInvalid(capability.clone()))
    })?;
    let owner: Option<String> = row.get("onsite_fallback_owner");
    let instruction: Option<String> = row.get("onsite_fallback_instruction");
    let onsite_fallback = match (owner, instruction) {
        (Some(owner_name), Some(instruction)) => Some(OnsiteFallback {
            owner_name,
            instruction,
        }),
        _ => None,
    };
    Ok(SourceInterception {
        source_system: row.get("source_system"),
        capability,
        concurrency_test_ref: row.get("concurrency_test_ref"),
        remediation: row.get("remediation"),
        onsite_fallback,
        established_at: row.get::<Option<DateTime<Utc>>, _>("set_at"),
    })
}

pub async fn load_interception(
    tx: &mut Tx,
    tenant_id: Uuid,
    source_system: &str,
) -> ApiResult<Option<SourceInterception>> {
    let row = sqlx::query(&format!(
        "SELECT {COLUMNS} FROM source_interception
          WHERE tenant_id = $1 AND source_system = $2"
    ))
    .bind(tenant_id)
    .bind(source_system)
    .fetch_optional(&mut **tx)
    .await?;

    row.as_ref().map(entry_from_row).transpose()
}

/// What a tenant may promise about one source system right now.
pub async fn assess_for(
    tx: &mut Tx,
    tenant_id: Uuid,
    source_system: &str,
) -> ApiResult<InterceptionAssessment> {
    let entry = load_interception(tx, tenant_id, source_system).await?;
    Ok(assess_interception(source_system, entry.as_ref()))
}

/// `GET /api/v1/source-interception/{source_system}`
pub async fn get_source_interception(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(source_system): Path<String>,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some("SOURCE_INTERCEPTION"), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let entry = load_interception(&mut tx, ctx.tenant_id(), &source_system).await?;
    let assessment = assess_interception(&source_system, entry.as_ref());
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        assessment_json(&assessment, entry.as_ref()),
    ))
}

/// `PUT /api/v1/source-interception/{source_system}`
pub async fn set_source_interception(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(source_system): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;

    // Establishing what a source system does when a hold races with a shipment
    // is a human act; an agent or a connector may never declare it.
    if ctx.actor().kind != IdentityKind::Human {
        security_audit(
            &state,
            &ctx,
            "SECURITY_INTERCEPTION_REJECTED",
            Some("SOURCE_INTERCEPTION"),
            None,
            json!({ "actor_kind": ctx.actor_kind(), "source_system": source_system }),
        )
        .await;
        return Err(ApiError::forbidden(
            "INTERCEPTION_HUMAN_ONLY",
            "only a human identity may establish how a source system intercepts shipments",
        ));
    }

    ctx.authorize(
        &state,
        Action::WriteRecord,
        Some("SOURCE_INTERCEPTION"),
        None,
    )
    .await?;

    let capability_raw = req_str(&payload, "capability")?;
    let capability = InterceptionCapability::parse(&capability_raw).ok_or_else(|| {
        interception_error(&InterceptionError::CapabilityInvalid(
            capability_raw.clone(),
        ))
    })?;

    let fallback = crate::routes::field(&payload, "onsite_fallback")
        .filter(|value| !value.is_null())
        .map(|value| OnsiteFallback {
            owner_name: value
                .get("owner_name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            instruction: value
                .get("instruction")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        });

    let entry = SourceInterception {
        source_system: source_system.clone(),
        capability,
        concurrency_test_ref: opt_str(&payload, "concurrency_test_ref"),
        remediation: opt_str(&payload, "remediation"),
        onsite_fallback: fallback,
        established_at: None,
    };
    validate_interception(&entry).map_err(|error| interception_error(&error))?;

    let is_dry_run = dry_run(&payload);
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;

    if is_dry_run {
        let assessment = assess_interception(&source_system, Some(&entry));
        tx.rollback().await.ok();
        let mut rendered = assessment_json(&assessment, Some(&entry));
        rendered["dry_run"] = json!(true);
        return Ok(json_response(StatusCode::OK, rendered));
    }

    sqlx::query(
        "INSERT INTO source_interception
            (tenant_id, source_system, capability, concurrency_test_ref, remediation,
             onsite_fallback_owner, onsite_fallback_instruction, set_by_actor_id, set_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,now())
         ON CONFLICT (tenant_id, source_system)
         DO UPDATE SET capability = EXCLUDED.capability,
                       concurrency_test_ref = EXCLUDED.concurrency_test_ref,
                       remediation = EXCLUDED.remediation,
                       onsite_fallback_owner = EXCLUDED.onsite_fallback_owner,
                       onsite_fallback_instruction = EXCLUDED.onsite_fallback_instruction,
                       set_by_actor_id = EXCLUDED.set_by_actor_id,
                       set_at = now()",
    )
    .bind(ctx.tenant_id())
    .bind(&entry.source_system)
    .bind(entry.capability.as_str())
    .bind(&entry.concurrency_test_ref)
    .bind(&entry.remediation)
    .bind(entry.onsite_fallback.as_ref().map(|f| f.owner_name.clone()))
    .bind(
        entry
            .onsite_fallback
            .as_ref()
            .map(|f| f.instruction.clone()),
    )
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SOURCE_INTERCEPTION_SET",
            "SOURCE",
            json!({
                "source_system": entry.source_system,
                "capability": entry.capability.as_str(),
                "concurrency_test_ref": entry.concurrency_test_ref,
                "remediation": entry.remediation,
                "onsite_fallback_owner": entry.onsite_fallback.as_ref().map(|f| f.owner_name.clone()),
            }),
        )
        .request(ctx.request_id),
    )
    .await?;

    let stored = load_interception(&mut tx, ctx.tenant_id(), &source_system).await?;
    let assessment = assess_interception(&source_system, stored.as_ref());
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        assessment_json(&assessment, stored.as_ref()),
    ))
}
