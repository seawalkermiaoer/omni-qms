//! Outbox visibility and replay for outage recovery.
//!
//! A command that never reached the source system stays visible and replayable
//! with its attempt count; a command that was already delivered is never
//! replayed. Replaying is a human action and is audited.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    dry_run, json_response, opt_str, parse_body, parse_uuid, req_str, AuthorizeExt, LimitQuery,
    ReqCtx,
};
use crate::state::AppState;
use qms_kernel::gate::Action;
use qms_kernel::outbox::{
    record_attempt, DeliveryError, DeliveryOutcome, DeliveryState, DEFAULT_MAX_ATTEMPTS,
};

fn outbox_json(row: &sqlx::postgres::PgRow) -> Value {
    let id: Uuid = row.get("id");
    let tenant_id: Uuid = row.get("tenant_id");
    let status: String = row.get("status");
    let attempts: i32 = row.get("attempts");
    let cloudevent: Value = row.get("cloudevent");
    let created_at: DateTime<Utc> = row.get("created_at");
    let published_at: Option<DateTime<Utc>> = row.get("published_at");
    let last_error: Option<String> = row.get("last_error");
    let dead_lettered_at: Option<DateTime<Utc>> = row.get("dead_lettered_at");
    let expired_at: Option<DateTime<Utc>> = row.try_get("expired_at").ok().flatten();
    let claimed_by: Option<String> = row.get("claimed_by");
    let claim_expires_at: Option<DateTime<Utc>> = row.get("claim_expires_at");
    let next_attempt_at: Option<DateTime<Utc>> = row.get("next_attempt_at");
    json!({
        "id": id,
        "tenant_id": tenant_id,
        "status": status,
        "attempts": attempts,
        "max_attempts": DEFAULT_MAX_ATTEMPTS,
        "cloudevent": cloudevent,
        "created_at": created_at,
        "published_at": published_at,
        "last_error": last_error,
        "dead_lettered_at": dead_lettered_at,
        "expired_at": expired_at,
        "claimed_by": claimed_by,
        "claim_expires_at": claim_expires_at,
        "next_attempt_at": next_attempt_at,
    })
}

fn delivery_error(error: &DeliveryError) -> ApiError {
    match error {
        DeliveryError::AlreadyDelivered => ApiError::conflict(
            "OUTBOX_ALREADY_PUBLISHED",
            "a delivered command is never attempted again",
        ),
        DeliveryError::DeadLettered => ApiError::conflict(
            "OUTBOX_DEAD_LETTERED",
            "a dead letter is never retried automatically; a human replay gives it a fresh budget",
        ),
        DeliveryError::Expired => ApiError::conflict(
            "OUTBOX_EXPIRED",
            "a command that passed its deadline is never delivered again; issue a new command",
        ),
        DeliveryError::InvalidMaxAttempts => ApiError::unprocessable(
            "OUTBOX_INVALID_MAX_ATTEMPTS",
            "the delivery bound must be at least one",
        ),
    }
}

/// `GET /api/v1/outbox?limit=N`
pub async fn list_outbox(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Response> {
    let limit = query.resolved(100, 500);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM outbox_messages
          WHERE tenant_id = $1
          ORDER BY created_at DESC
          LIMIT $2",
    )
    .bind(ctx.tenant_id())
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    let items = rows.iter().map(outbox_json).collect::<Vec<_>>();
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, json!({"items": items})))
}

/// `POST /api/v1/outbox/{id}/replay`
pub async fn replay_outbox(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let message_id = parse_uuid(&id, "id")?;

    ctx.authorize(
        &state,
        Action::IssueContainmentCommand,
        Some("OUTBOX_MESSAGE"),
        Some(message_id),
    )
    .await?;

    let reason = req_str(&payload, "reason")?;
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = sqlx::query("SELECT * FROM outbox_messages WHERE tenant_id = $1 AND id = $2")
        .bind(ctx.tenant_id())
        .bind(message_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "OUTBOX_MESSAGE_NOT_FOUND",
                "the outbox message does not exist",
            )
        })?;

    let published_at = row.get::<Option<DateTime<Utc>>, _>("published_at");
    if row.get::<String, _>("status") == "PUBLISHED" || published_at.is_some() {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "OUTBOX_ALREADY_PUBLISHED",
            "a delivered command is never replayed",
        ));
    }

    // A command that passed its deadline is never revived: the decision it
    // carried no longer covers the target, so a new command has to be issued.
    if row.get::<String, _>("status") == DeliveryState::Expired.as_str() {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "OUTBOX_EXPIRED",
            "a command that passed its deadline is never replayed; issue a new command",
        ));
    }

    let attempts = row.get::<i32, _>("attempts");
    // A dead letter has exhausted its bound, so a human replay gives it a fresh
    // budget; any other undelivered message simply counts one more attempt.
    let dead_letter = row.get::<String, _>("status") == "DEAD_LETTER";
    let next_attempts = if dead_letter { 0 } else { attempts + 1 };

    if is_dry_run {
        let mut preview = outbox_json(&row);
        preview["status"] = json!("PENDING");
        preview["attempts"] = json!(next_attempts);
        preview["dry_run"] = json!(true);
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, preview));
    }

    let updated = sqlx::query(
        "UPDATE outbox_messages
            SET attempts = $3,
                status = 'PENDING',
                last_error = CASE WHEN $4 THEN NULL ELSE last_error END,
                dead_lettered_at = CASE WHEN $4 THEN NULL ELSE dead_lettered_at END,
                claimed_by = NULL,
                claimed_at = NULL,
                claim_expires_at = NULL,
                next_attempt_at = NULL
          WHERE tenant_id = $1 AND id = $2
          RETURNING *",
    )
    .bind(ctx.tenant_id())
    .bind(message_id)
    .bind(next_attempts)
    .bind(dead_letter)
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "OUTBOX_REPLAYED",
            "PLATFORM",
            json!({
                "outbox_message_id": message_id,
                "reason": reason,
                "attempts": next_attempts,
                "previous_attempts": attempts,
                "reset_budget": dead_letter,
            }),
        )
        .object("OUTBOX_MESSAGE", message_id)
        .request(ctx.request_id),
    )
    .await?;

    let rendered = outbox_json(&updated);
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, rendered))
}

/// `POST /api/v1/outbox/{id}/delivery-attempt`
///
/// A connector records the outcome of one delivery attempt. Retries are bounded:
/// once the bound is exhausted the message is dead-lettered and is never retried
/// automatically, so a failure cannot be hidden behind unlimited retries.
pub async fn delivery_attempt(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let message_id = parse_uuid(&id, "id")?;

    ctx.authorize(
        &state,
        Action::AcknowledgeCommand,
        Some("OUTBOX_MESSAGE"),
        Some(message_id),
    )
    .await?;

    let outcome_raw = req_str(&payload, "outcome")?;
    let outcome = DeliveryOutcome::parse(&outcome_raw).ok_or_else(|| {
        ApiError::validation(format!("`{outcome_raw}` is not a known delivery outcome"))
    })?;
    let detail = opt_str(&payload, "detail").unwrap_or_default();
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row =
        sqlx::query("SELECT * FROM outbox_messages WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
            .bind(ctx.tenant_id())
            .bind(message_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                ApiError::not_found(
                    "OUTBOX_MESSAGE_NOT_FOUND",
                    "the outbox message does not exist",
                )
            })?;

    let current = DeliveryState::parse(row.get::<String, _>("status").as_str())
        .unwrap_or(DeliveryState::Pending);
    let attempts = row.get::<i32, _>("attempts");
    let decision = record_attempt(current, attempts, DEFAULT_MAX_ATTEMPTS, outcome)
        .map_err(|error| delivery_error(&error))?;

    if is_dry_run {
        let mut preview = outbox_json(&row);
        preview["status"] = json!(decision.state.as_str());
        preview["attempts"] = json!(decision.attempts);
        preview["dry_run"] = json!(true);
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, preview));
    }

    let failed = matches!(outcome, DeliveryOutcome::Failed | DeliveryOutcome::Expired);
    let updated = sqlx::query(
        "UPDATE outbox_messages
            SET status = $3,
                attempts = $4,
                last_error = CASE WHEN $5 THEN $6 ELSE NULL END,
                published_at = CASE WHEN $3 = 'PUBLISHED' THEN COALESCE(published_at, now()) ELSE published_at END,
                dead_lettered_at = CASE WHEN $3 = 'DEAD_LETTER' THEN now() ELSE dead_lettered_at END,
                expired_at = CASE WHEN $3 = 'EXPIRED' THEN now() ELSE expired_at END,
                claimed_by = NULL,
                claimed_at = NULL,
                claim_expires_at = NULL,
                next_attempt_at = NULL
          WHERE tenant_id = $1 AND id = $2
          RETURNING *",
    )
    .bind(ctx.tenant_id())
    .bind(message_id)
    .bind(decision.state.as_str())
    .bind(decision.attempts)
    .bind(failed)
    .bind(&detail)
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "OUTBOX_DELIVERY_ATTEMPT",
            "PLATFORM",
            json!({
                "outbox_message_id": message_id,
                "outcome": outcome.as_str(),
                "detail": detail,
                "attempts": decision.attempts,
                "max_attempts": DEFAULT_MAX_ATTEMPTS,
                "status": decision.state.as_str(),
            }),
        )
        .object("OUTBOX_MESSAGE", message_id)
        .request(ctx.request_id),
    )
    .await?;

    let rendered = outbox_json(&updated);
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, rendered))
}
