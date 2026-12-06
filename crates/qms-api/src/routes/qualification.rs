//! Final plan section 7.1: the qualification findings recorded against a person.
//!
//! A qualification event names its subject through the source record's
//! `subject_ref`. While such a finding is open, that person is blocked from the
//! G3 approvals; everyone else is unaffected.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::begin_tenant;
use crate::error::ApiResult;
use crate::routes::{json_response, ReqCtx};
use crate::state::AppState;
use qms_kernel::qualification::{evaluate, Finding, Qualification, BLOCKING_RULES};

/// Every qualification finding recorded against one actor, newest first.
pub async fn findings_for(
    state: &AppState,
    tenant_id: Uuid,
    actor_id: Uuid,
) -> ApiResult<Vec<Finding>> {
    let mut tx = begin_tenant(state.pool(), tenant_id).await?;
    let rows = sqlx::query(
        "SELECT id, rule_id, status FROM quality_events
          WHERE tenant_id = $1 AND subject_actor_id = $2 AND rule_id = ANY($3)
          ORDER BY created_at DESC",
    )
    .bind(tenant_id)
    .bind(actor_id)
    .bind(BLOCKING_RULES.map(str::to_string).to_vec())
    .fetch_all(&mut *tx)
    .await?;
    tx.rollback().await.ok();

    Ok(rows
        .into_iter()
        .map(|row| Finding {
            rule_id: row.get("rule_id"),
            event_id: row.get("id"),
            status: row.get("status"),
        })
        .collect())
}

/// The kernel verdict for one actor.
pub async fn qualification_of(
    state: &AppState,
    tenant_id: Uuid,
    actor_id: Uuid,
) -> ApiResult<Qualification> {
    Ok(evaluate(&findings_for(state, tenant_id, actor_id).await?))
}

pub fn findings_json(qualification: &Qualification) -> Value {
    json!(qualification
        .findings()
        .iter()
        .map(|finding| json!({
            "rule_id": finding.rule_id,
            "event_id": finding.event_id,
            "status": finding.status,
        }))
        .collect::<Vec<_>>())
}

/// `GET /api/v1/qualification/blocks`
pub async fn my_blocks(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    let qualification = qualification_of(&state, ctx.tenant_id(), ctx.actor_id()).await?;
    Ok(json_response(
        StatusCode::OK,
        json!({
            "blocked": qualification.is_blocked(),
            "findings": findings_json(&qualification),
        }),
    ))
}
