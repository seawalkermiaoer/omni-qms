//! Containment commands and receipts, CAPA plans and effectiveness reviews,
//! and recall quantity reconciliation.
//!
//! Sending a command is never a hold: verification requires a matching command
//! id, the actual held state and evidence. Releasing one hold never releases
//! another independent hold.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, cloudevent, insert_outbox, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::interception;
use crate::routes::{
    business_code, dry_run, json_response, opt_bool, opt_datetime, opt_i64, opt_str, opt_uuid,
    parse_body, parse_evidence_refs, parse_uuid, req_datetime, req_i64, req_str, security_audit,
    AuthorizeExt, LimitQuery, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::capa::{
    apply_effectiveness, validate_plan, CapaError, CapaPlan, CapaState, EffectivenessInput,
    EffectivenessOutcome,
};
use qms_kernel::command::{
    assert_target_version, validate_command, AuthorizationBasis, CommandError, ControlCommand,
};
use qms_kernel::containment::{
    apply_manual_fallback, apply_source_ack, escalation_for, initial_state, ActualState,
    ContainmentCommand, ContainmentError, ContainmentState, ManualFallback, ReportedStatus,
    SourceAck,
};
use qms_kernel::gate::{assert_source_system_allowed, Action};
use qms_kernel::recall::{
    check_balance, validate_lot_transition, Explanation, LotAllocation, QuantityCategory,
    RecallError,
};
use qms_kernel::recall_clocks::{assess, RecallLevel, StatutoryMilestones};

// ------------------------------------------------------------------ rendering

fn containment_json(row: &sqlx::postgres::PgRow) -> Value {
    let last_ack = row.get::<Option<Value>, _>("last_ack");
    let actual_state = last_ack
        .as_ref()
        .and_then(|ack| ack.get("actual_state"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let evidence = last_ack
        .as_ref()
        .and_then(|ack| ack.get("evidence"))
        .cloned()
        .unwrap_or_else(|| json!([]));
    // A manual on-site fallback is not a source receipt and must never be
    // presented as one.
    let verification_kind = last_ack
        .as_ref()
        .and_then(|ack| ack.get("kind"))
        .and_then(Value::as_str)
        .map(str::to_string);
    // A command that passed its deadline without being verified must escalate
    // rather than sit silently in the queue.
    let state = ContainmentState::parse(row.get::<String, _>("status").as_str())
        .unwrap_or(ContainmentState::Pending);
    let escalation = escalation_for(
        state,
        row.get::<DateTime<Utc>, _>("deadline_at"),
        Utc::now(),
    );

    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "event_id": row.get::<Uuid, _>("event_id"),
        "action_type": row.get::<String, _>("action_type"),
        "hold_reason": row.get::<String, _>("hold_reason"),
        "target_source_system": row.get::<String, _>("target_source_system"),
        "target_ref": row.get::<String, _>("target_ref"),
        "target_version": row.get::<Option<String>, _>("target_version"),
        "authorization_basis": row.get::<Option<Value>, _>("authorization_basis"),
        "quantity": row.get::<Option<i64>, _>("quantity"),
        "unit": row.get::<Option<String>, _>("unit"),
        "deadline_at": row.get::<DateTime<Utc>, _>("deadline_at"),
        "status": row.get::<String, _>("status"),
        "command_id": row.get::<String, _>("command_id"),
        "outbox_message_id": row.get::<Option<Uuid>, _>("outbox_message_id"),
        "requested_by_actor_id": row.get::<Uuid, _>("requested_by_actor_id"),
        "requested_at": row.get::<DateTime<Utc>, _>("requested_at"),
        "acknowledged_at": row.get::<Option<DateTime<Utc>>, _>("acknowledged_at"),
        "verified_at": row.get::<Option<DateTime<Utc>>, _>("verified_at"),
        "failed_at": row.get::<Option<DateTime<Utc>>, _>("failed_at"),
        "actual_state": actual_state,
        "verification_kind": verification_kind,
        "shipment_block_promised": row.get::<bool, _>("shipment_block_promised"),
        "escalation": escalation.as_str(),
        "evidence": evidence,
    })
}

fn capa_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "event_id": row.get::<Option<Uuid>, _>("event_id"),
        "title": row.get::<String, _>("title"),
        "root_cause": row.get::<String, _>("root_cause"),
        "root_cause_evidence": row.get::<Value, _>("root_cause_evidence"),
        "criteria": row.get::<String, _>("criteria"),
        "metric": row.get::<String, _>("metric"),
        "observation_window_start": row.get::<DateTime<Utc>, _>("observation_window_start"),
        "observation_window_end": row.get::<DateTime<Utc>, _>("observation_window_end"),
        "owner_actor_id": row.get::<Uuid, _>("owner_actor_id"),
        "reviewer_actor_id": row.get::<Uuid, _>("reviewer_actor_id"),
        "due_date": row.get::<Option<DateTime<Utc>>, _>("due_date"),
        "status": row.get::<String, _>("status"),
        "reopened_count": row.get::<i32, _>("reopened_count"),
        "effectiveness_outcome": row.get::<Option<String>, _>("effectiveness_outcome"),
        "effectiveness_reviewed_at": row.get::<Option<DateTime<Utc>>, _>("effectiveness_reviewed_at"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
    })
}

fn statutory_milestones(row: &sqlx::postgres::PgRow) -> StatutoryMilestones {
    let at = |name: &str| row.try_get::<Option<DateTime<Utc>>, _>(name).ok().flatten();
    let flag = |name: &str| row.try_get::<Option<bool>, _>(name).ok().flatten();
    StatutoryMilestones {
        risk_known_at: at("risk_known_at"),
        started_at: at("started_at"),
        plan_reported_at: at("plan_reported_at"),
        completed_at: at("completed_at"),
        summary_reported_at: at("summary_reported_at"),
        last_progress_report_at: at("last_progress_report_at"),
        progress_report_exempt: flag("progress_report_exempt").unwrap_or(false),
        extension_regulator_ref: row
            .try_get::<Option<String>, _>("extension_regulator_ref")
            .ok()
            .flatten(),
        extension_until: at("extension_until"),
        sold_to_consumers: flag("sold_to_consumers"),
        notification_sufficient: flag("notification_sufficient"),
        notification_failed_at: at("notification_failed_at"),
    }
}

/// The statutory clocks are computed, never stored: every response carries the
/// assessment as of now. An unknown level is never treated as exempt.
fn clock_assessment_json(row: &sqlx::postgres::PgRow) -> Value {
    let level = row
        .try_get::<String, _>("recall_level")
        .ok()
        .and_then(|value| RecallLevel::parse(&value));

    let Some(level) = level else {
        return json!({
            "known_level": false,
            "public_notice_required": true,
            "findings": [],
        });
    };

    let assessment = assess(level, &statutory_milestones(row), Utc::now());
    json!({
        "known_level": true,
        "level": level.as_str(),
        "public_notice_required": assessment.public_notice_required,
        "findings": assessment.findings.iter().map(|finding| json!({
            "code": finding.code,
            "message": finding.message,
            "deadline": finding.deadline,
            "overdue": finding.overdue,
        })).collect::<Vec<Value>>(),
    })
}

fn recall_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "recall_no": row.get::<String, _>("recall_no"),
        "recall_level": row.get::<String, _>("recall_level"),
        "scope": row.get::<String, _>("scope"),
        "status": row.get::<String, _>("status"),
        "started_at": row.get::<DateTime<Utc>, _>("started_at"),
        "created_by_actor_id": row.get::<Uuid, _>("created_by_actor_id"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
        "clock_assessment": clock_assessment_json(row),
    })
}

fn containment_error(error: &ContainmentError) -> ApiError {
    match error {
        ContainmentError::CommandMismatch { .. }
        | ContainmentError::SourceSystemMismatch { .. }
        | ContainmentError::AlreadyVerified => ApiError::conflict(error.code(), error.message()),
        _ => ApiError::unprocessable(error.code(), error.message()),
    }
}

fn capa_error(error: &CapaError) -> ApiError {
    ApiError::unprocessable(error.code(), error.message())
}

fn command_error(error: &CommandError) -> ApiError {
    match error {
        CommandError::DuplicateCommandId { .. }
        | CommandError::Expired { .. }
        | CommandError::TargetVersionMismatch { .. } => {
            ApiError::conflict(error.code(), error.message())
        }
        _ => ApiError::unprocessable(error.code(), error.message()),
    }
}

fn recall_error(error: &RecallError) -> ApiError {
    ApiError::unprocessable(error.code(), error.message())
}

async fn load_containment(
    tx: &mut Tx,
    tenant_id: Uuid,
    action_id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    sqlx::query("SELECT * FROM containment_actions WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(action_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "CONTAINMENT_ACTION_NOT_FOUND",
                "the containment action does not exist",
            )
        })
}

async fn load_containment_for_update(
    tx: &mut Tx,
    tenant_id: Uuid,
    action_id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    // A source receipt is a read-modify-write on the hold state, so the row is
    // locked for the whole transaction: a receipt that races a verification
    // must observe the committed state instead of overwriting it.
    sqlx::query("SELECT * FROM containment_actions WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
        .bind(tenant_id)
        .bind(action_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "CONTAINMENT_ACTION_NOT_FOUND",
                "the containment action does not exist",
            )
        })
}

async fn load_capa(
    tx: &mut Tx,
    tenant_id: Uuid,
    capa_id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    sqlx::query("SELECT * FROM capas WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(capa_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| ApiError::not_found("CAPA_NOT_FOUND", "the CAPA does not exist"))
}

async fn load_recall(
    tx: &mut Tx,
    tenant_id: Uuid,
    recall_id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    sqlx::query("SELECT * FROM recalls WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(recall_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| ApiError::not_found("RECALL_NOT_FOUND", "the recall does not exist"))
}

async fn require_event(tx: &mut Tx, tenant_id: Uuid, event_id: Uuid) -> ApiResult<()> {
    let exists: Option<Uuid> =
        sqlx::query_scalar("SELECT id FROM quality_events WHERE tenant_id = $1 AND id = $2")
            .bind(tenant_id)
            .bind(event_id)
            .fetch_optional(&mut **tx)
            .await?;
    if exists.is_none() {
        return Err(ApiError::not_found(
            "QUALITY_EVENT_NOT_FOUND",
            "the quality event does not exist",
        ));
    }
    Ok(())
}

// ----------------------------------------------------------------- containment

/// `POST /api/v1/containment-actions`
///
/// Issuing a command is never a hold. The action starts as `PENDING`.
pub async fn create_containment(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(
        &state,
        Action::IssueContainmentCommand,
        Some("CONTAINMENT_ACTION"),
        None,
    )
    .await?;

    let event_id = crate::routes::req_uuid(&payload, "event_id")?;
    let action_type = req_str(&payload, "action_type")?;
    let hold_reason = req_str(&payload, "hold_reason")?;
    let target_source_system = req_str(&payload, "target_source_system")?;
    let target_ref = req_str(&payload, "target_ref")?;
    let quantity = opt_i64(&payload, "quantity");
    let unit = opt_str(&payload, "unit");
    let deadline_at = req_datetime(&payload, "deadline_at")?;
    let is_dry_run = dry_run(&payload);
    // Item 11: the platform may only promise that shipments are blocked when
    // the source system intercepts a concurrent shipment atomically.
    let promise_shipment_block = opt_bool(&payload, "promise_shipment_block").unwrap_or(false);

    // Item 9: the command carries the version of the target the decision was
    // taken against and the authorization basis it was issued under. A caller may
    // supply the command id so that the same id is never issued twice.
    let basis = crate::routes::field(&payload, "authorization_basis")
        .cloned()
        .unwrap_or(Value::Null);
    let command = ControlCommand {
        command_id: opt_str(&payload, "command_id")
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| business_code("CMD")),
        target_source_system: target_source_system.clone(),
        target_ref: target_ref.clone(),
        target_version: opt_str(&payload, "target_version")
            .unwrap_or_default()
            .to_string(),
        authorization: AuthorizationBasis {
            kind: basis
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            reference: basis
                .get("reference")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        },
        deadline_at,
    };
    let authorization_basis = json!({
        "kind": command.authorization.kind,
        "reference": command.authorization.reference,
    });

    let action_id = Uuid::new_v4();
    let command_id = command.command_id.clone();
    let requested_at = Utc::now();

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    require_event(&mut tx, ctx.tenant_id(), event_id).await?;

    let issued: Vec<String> = sqlx::query_scalar(
        "SELECT command_id FROM containment_actions WHERE tenant_id = $1 AND command_id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(&command_id)
    .fetch_all(&mut *tx)
    .await?;
    validate_command(&command, &issued, requested_at).map_err(|error| command_error(&error))?;

    if promise_shipment_block {
        let assessment =
            interception::assess_for(&mut tx, ctx.tenant_id(), &target_source_system).await?;
        if !assessment.may_promise_blocked {
            let blockers = interception::blockers_json(&assessment.blockers);
            tx.rollback().await.ok();
            security_audit(
                &state,
                &ctx,
                "SECURITY_INTERCEPTION_PROMISE_REJECTED",
                Some("CONTAINMENT_ACTION"),
                None,
                json!({
                    "target_source_system": target_source_system,
                    "command_id": command_id,
                    "blockers": blockers,
                }),
            )
            .await;
            return Err(ApiError::unprocessable(
                "INTERCEPTION_PROMISE_REFUSED",
                "the platform may not promise that shipments are blocked for this source system",
            )
            .with_details(json!({
                "target_source_system": target_source_system,
                "blockers": blockers,
            })));
        }
    }

    if is_dry_run {
        let preview = json!({
            "id": action_id,
            "event_id": event_id,
            "action_type": action_type,
            "hold_reason": hold_reason,
            "target_source_system": target_source_system,
            "target_ref": target_ref,
            "target_version": command.target_version,
            "authorization_basis": authorization_basis,
            "quantity": quantity,
            "unit": unit,
            "deadline_at": deadline_at,
            "status": initial_state().as_str(),
            "command_id": command_id,
            "requested_at": requested_at,
            "shipment_block_promised": promise_shipment_block,
            "dry_run": true,
        });
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, preview));
    }

    sqlx::query(
        "INSERT INTO containment_actions
            (id, tenant_id, event_id, action_type, hold_reason, target_source_system,
             target_ref, target_version, authorization_basis, quantity, unit, deadline_at,
             status, command_id, requested_by_actor_id, requested_at, shipment_block_promised)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17)",
    )
    .bind(action_id)
    .bind(ctx.tenant_id())
    .bind(event_id)
    .bind(&action_type)
    .bind(&hold_reason)
    .bind(&target_source_system)
    .bind(&target_ref)
    .bind(&command.target_version)
    .bind(&authorization_basis)
    .bind(quantity)
    .bind(&unit)
    .bind(deadline_at)
    .bind(initial_state().as_str())
    .bind(&command_id)
    .bind(ctx.actor_id())
    .bind(requested_at)
    .bind(promise_shipment_block)
    .execute(&mut *tx)
    .await?;

    let outbox_message_id = insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.containment.command_issued",
            ctx.tenant_id(),
            &action_id.to_string(),
            json!({
                "action_id": action_id,
                "event_id": event_id,
                "command_id": command_id,
                "target_source_system": target_source_system,
                "target_ref": target_ref,
                "target_version": command.target_version,
                "authorization_basis": authorization_basis,
                "quantity": quantity,
                "unit": unit,
                "deadline_at": deadline_at,
                "hold_reason": hold_reason,
                "shipment_block_promised": promise_shipment_block,
            }),
        ),
    )
    .await?;

    sqlx::query(
        "UPDATE containment_actions SET outbox_message_id = $3
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(action_id)
    .bind(outbox_message_id)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "CONTAINMENT_COMMAND_ISSUED",
            "CONTAINMENT",
            json!({
                "event_id": event_id,
                "command_id": command_id,
                "action_type": action_type,
                "hold_reason": hold_reason,
                "target_source_system": target_source_system,
                "target_ref": target_ref,
                "target_version": command.target_version,
                "authorization_basis": authorization_basis,
                "quantity": quantity,
                "unit": unit,
                "deadline_at": deadline_at,
                "outbox_message_id": outbox_message_id,
                "status": initial_state().as_str(),
                "shipment_block_promised": promise_shipment_block,
            }),
        )
        .object("CONTAINMENT_ACTION", action_id)
        .request(ctx.request_id),
    )
    .await?;

    let row = load_containment(&mut tx, ctx.tenant_id(), action_id).await?;
    let rendered = containment_json(&row);
    tx.commit().await?;

    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `GET /api/v1/containment-actions`
pub async fn list_containment(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Response> {
    let limit = query.resolved(200, 1000);
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM containment_actions
          WHERE tenant_id = $1 ORDER BY requested_at ASC, id ASC LIMIT $2",
    )
    .bind(ctx.tenant_id())
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(containment_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `POST /api/v1/containment-actions/{id}/source-ack`
pub async fn source_ack(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let action_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    ctx.authorize(
        &state,
        Action::AcknowledgeCommand,
        Some("CONTAINMENT_ACTION"),
        Some(action_id),
    )
    .await?;

    let command_id = req_str(&payload, "command_id")?;
    let source_system = req_str(&payload, "source_system")?;
    let status_raw = req_str(&payload, "status")?;
    let actual_raw = req_str(&payload, "actual_state")?;
    let evidence = parse_evidence_refs(&payload, "evidence")?;
    let is_dry_run = dry_run(&payload);
    // Item 9: a receipt states the version of the target the source acted on, so
    // a target that moved on after the decision is refused instead of being
    // reported as isolated.
    let receipt_target_version = opt_str(&payload, "target_version").unwrap_or_default();

    let reported = ReportedStatus::parse(&status_raw).ok_or_else(|| {
        ApiError::validation(format!("`{status_raw}` is not a known reported status"))
    })?;
    let actual = ActualState::parse(&actual_raw).ok_or_else(|| {
        ApiError::validation(format!("`{actual_raw}` is not a known actual state"))
    })?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_containment_for_update(&mut tx, ctx.tenant_id(), action_id).await?;

    let current = ContainmentState::parse(row.get::<String, _>("status").as_str())
        .unwrap_or(ContainmentState::Pending);
    let command = ContainmentCommand {
        command_id: row.get("command_id"),
        source_system: row.get("target_source_system"),
        deadline_at: row.get("deadline_at"),
    };
    let precondition = row
        .get::<Option<String>, _>("target_version")
        .unwrap_or_default();
    assert_target_version(&precondition, &receipt_target_version)
        .map_err(|error| command_error(&error))?;

    let received_at = Utc::now();
    let ack = SourceAck {
        command_id: command_id.clone(),
        source_system: source_system.clone(),
        status: reported,
        actual_state: actual,
        evidence: evidence.clone(),
        received_at,
    };

    let next =
        apply_source_ack(current, &command, &ack).map_err(|error| containment_error(&error))?;

    // The acting source-system identity may only speak for its own systems.
    assert_source_system_allowed(ctx.actor(), &source_system)
        .map_err(|denial| crate::routes::denial_error(&denial))?;

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "id": action_id,
                "command_id": command.command_id,
                "source_system": source_system,
                "status": next.as_str(),
                "previous_status": current.as_str(),
                "dry_run": true,
            }),
        ));
    }

    let evidence_json = serde_json::to_value(&evidence)
        .map_err(|error| ApiError::internal(format!("evidence is not serialisable: {error}")))?;
    let ack_json = json!({
        "command_id": command_id,
        "source_system": source_system,
        "target_version": receipt_target_version,
        "reported_status": reported,
        "actual_state": actual,
        "evidence": evidence_json,
        "received_at": received_at,
        "resulting_state": next.as_str(),
    });

    sqlx::query(
        "INSERT INTO containment_acks
            (id, tenant_id, action_id, command_id, source_system, target_version,
             reported_status, actual_state, evidence, resulting_state, received_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.tenant_id())
    .bind(action_id)
    .bind(&command_id)
    .bind(&source_system)
    .bind(&receipt_target_version)
    .bind(reported_str(&reported))
    .bind(actual_str(&actual))
    .bind(&evidence_json)
    .bind(next.as_str())
    .bind(received_at)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "UPDATE containment_actions
            SET status = $3,
                acknowledged_at = COALESCE(acknowledged_at, CASE WHEN $3 = 'ACKNOWLEDGED' THEN now() END),
                verified_at = COALESCE(verified_at, CASE WHEN $3 = 'VERIFIED' THEN now() END),
                failed_at = COALESCE(failed_at, CASE WHEN $3 = 'FAILED' THEN now() END),
                last_ack = $4,
                updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(action_id)
    .bind(next.as_str())
    .bind(&ack_json)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "CONTAINMENT_SOURCE_ACKNOWLEDGED",
            "CONTAINMENT",
            json!({
                "command_id": command_id,
                "source_system": source_system,
                "target_version": receipt_target_version,
                "reported_status": reported_str(&reported),
                "actual_state": actual_str(&actual),
                "evidence": evidence_json,
                "previous_status": current.as_str(),
                "resulting_status": next.as_str(),
            }),
        )
        .object("CONTAINMENT_ACTION", action_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.containment.source_acknowledged",
            ctx.tenant_id(),
            &action_id.to_string(),
            json!({
                "action_id": action_id,
                "command_id": command_id,
                "status": next.as_str(),
            }),
        ),
    )
    .await?;

    let row = load_containment(&mut tx, ctx.tenant_id(), action_id).await?;
    let mut rendered = containment_json(&row);
    rendered["previous_status"] = json!(current.as_str());
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, rendered))
}

/// `POST /api/v1/containment-actions/{id}/manual-fallback`
///
/// An authorized human attests the actual on-site state when the source system
/// cannot be reached. It is not a source receipt and never fabricates one, it
/// requires a reason and evidence, and it never downgrades a verified hold.
pub async fn manual_fallback(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let action_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    ctx.authorize(
        &state,
        Action::Sign,
        Some("CONTAINMENT_ACTION"),
        Some(action_id),
    )
    .await?;

    let reason = req_str(&payload, "reason")?.to_string();
    let actual_raw = req_str(&payload, "actual_state")?;
    let evidence = parse_evidence_refs(&payload, "evidence")?;
    let is_dry_run = dry_run(&payload);

    let actual = ActualState::parse(&actual_raw).ok_or_else(|| {
        ApiError::validation(format!("`{actual_raw}` is not a known actual state"))
    })?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_containment_for_update(&mut tx, ctx.tenant_id(), action_id).await?;
    let current = ContainmentState::parse(row.get::<String, _>("status").as_str())
        .unwrap_or(ContainmentState::Pending);

    let performed_at = Utc::now();
    let fallback = ManualFallback {
        actual_state: actual,
        reason: reason.clone(),
        evidence: evidence.clone(),
        performed_at,
    };
    let next =
        apply_manual_fallback(current, &fallback).map_err(|error| containment_error(&error))?;

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "id": action_id,
                "status": next.as_str(),
                "previous_status": current.as_str(),
                "dry_run": true,
            }),
        ));
    }

    let evidence_json = serde_json::to_value(&evidence)
        .map_err(|error| ApiError::internal(format!("evidence is not serialisable: {error}")))?;
    let fallback_json = json!({
        "kind": "MANUAL_FALLBACK",
        "reason": reason,
        "actual_state": actual_str(&actual),
        "evidence": evidence_json,
        "performed_by": ctx.actor_id(),
        "performed_at": performed_at,
        "resulting_state": next.as_str(),
    });

    sqlx::query(
        "UPDATE containment_actions
            SET status = $3,
                acknowledged_at = COALESCE(acknowledged_at, CASE WHEN $3 = 'ACKNOWLEDGED' THEN now() END),
                verified_at = COALESCE(verified_at, CASE WHEN $3 = 'VERIFIED' THEN now() END),
                failed_at = COALESCE(failed_at, CASE WHEN $3 = 'FAILED' THEN now() END),
                last_ack = $4,
                updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(action_id)
    .bind(next.as_str())
    .bind(&fallback_json)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "CONTAINMENT_MANUAL_FALLBACK",
            "CONTAINMENT",
            json!({
                "reason": reason,
                "actual_state": actual_str(&actual),
                "evidence": evidence_json,
                "previous_status": current.as_str(),
                "resulting_status": next.as_str(),
            }),
        )
        .object("CONTAINMENT_ACTION", action_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.containment.manual_fallback",
            ctx.tenant_id(),
            &action_id.to_string(),
            json!({
                "action_id": action_id,
                "status": next.as_str(),
                "actual_state": actual_str(&actual),
            }),
        ),
    )
    .await?;

    let row = load_containment(&mut tx, ctx.tenant_id(), action_id).await?;
    let mut rendered = containment_json(&row);
    rendered["previous_status"] = json!(current.as_str());
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, rendered))
}

fn reported_str(status: &ReportedStatus) -> &'static str {
    match status {
        ReportedStatus::Accepted => "ACCEPTED",
        ReportedStatus::Rejected => "REJECTED",
        ReportedStatus::Failed => "FAILED",
        ReportedStatus::Verified => "VERIFIED",
    }
}

fn actual_str(state: &ActualState) -> &'static str {
    match state {
        ActualState::Held => "HELD",
        ActualState::NotHeld => "NOT_HELD",
        ActualState::Unknown => "UNKNOWN",
    }
}

// ----------------------------------------------------------------------- CAPA

#[derive(Debug, Deserialize, Default)]
pub struct CapaListQuery {
    pub event_id: Option<Uuid>,
}

/// `GET /api/v1/capas`
pub async fn list_capas(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
    Query(filter): Query<CapaListQuery>,
) -> ApiResult<Response> {
    let limit = query.resolved(200, 1000);
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM capas
          WHERE tenant_id = $1 AND ($2::uuid IS NULL OR event_id = $2)
          ORDER BY created_at DESC, id DESC LIMIT $3",
    )
    .bind(ctx.tenant_id())
    .bind(filter.event_id)
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(capa_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `POST /api/v1/capas`
pub async fn create_capa(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(&state, Action::WriteRecord, Some("CAPA"), None)
        .await?;

    let event_id = opt_uuid(&payload, "event_id")?;
    let title = req_str(&payload, "title")?;
    let root_cause = req_str(&payload, "root_cause")?;
    let root_cause_evidence = parse_evidence_refs(&payload, "root_cause_evidence")?;
    let criteria = req_str(&payload, "criteria")?;
    let metric = req_str(&payload, "metric")?;
    let window_start = req_datetime(&payload, "observation_window_start")?;
    let window_end = req_datetime(&payload, "observation_window_end")?;
    let owner_actor_id = crate::routes::req_uuid(&payload, "owner_actor_id")?;
    let reviewer_actor_id = crate::routes::req_uuid(&payload, "reviewer_actor_id")?;
    let due_date = opt_datetime(&payload, "due_date")?.unwrap_or(window_end);
    let is_dry_run = dry_run(&payload);

    let plan = CapaPlan {
        root_cause: root_cause.clone(),
        root_cause_evidence: root_cause_evidence.clone(),
        criteria: criteria.clone(),
        metric: metric.clone(),
        observation_window_start: window_start,
        observation_window_end: window_end,
        owner_actor_id,
        reviewer_actor_id,
        due_date,
    };
    validate_plan(&plan).map_err(|error| capa_error(&error))?;

    let evidence_json = serde_json::to_value(&root_cause_evidence)
        .map_err(|error| ApiError::internal(format!("evidence is not serialisable: {error}")))?;

    let capa_id = Uuid::new_v4();
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;

    if let Some(event_id) = event_id {
        require_event(&mut tx, ctx.tenant_id(), event_id).await?;
    }

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "id": capa_id,
                "event_id": event_id,
                "title": title,
                "root_cause": root_cause,
                "root_cause_evidence": evidence_json,
                "criteria": criteria,
                "metric": metric,
                "observation_window_start": window_start,
                "observation_window_end": window_end,
                "owner_actor_id": owner_actor_id,
                "reviewer_actor_id": reviewer_actor_id,
                "due_date": due_date,
                "status": CapaState::InProgress.as_str(),
                "reopened_count": 0,
                "dry_run": true,
            }),
        ));
    }

    sqlx::query(
        "INSERT INTO capas
            (id, tenant_id, event_id, title, root_cause, root_cause_evidence, criteria, metric,
             observation_window_start, observation_window_end, owner_actor_id,
             reviewer_actor_id, due_date, status, created_by_actor_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)",
    )
    .bind(capa_id)
    .bind(ctx.tenant_id())
    .bind(event_id)
    .bind(&title)
    .bind(&root_cause)
    .bind(&evidence_json)
    .bind(&criteria)
    .bind(&metric)
    .bind(window_start)
    .bind(window_end)
    .bind(owner_actor_id)
    .bind(reviewer_actor_id)
    .bind(due_date)
    .bind(CapaState::InProgress.as_str())
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "CAPA_CREATED",
            "CAPA",
            json!({
                "event_id": event_id,
                "title": title,
                "root_cause": root_cause,
                "criteria": criteria,
                "metric": metric,
                "observation_window_start": window_start,
                "observation_window_end": window_end,
                "owner_actor_id": owner_actor_id,
                "reviewer_actor_id": reviewer_actor_id,
            }),
        )
        .object("CAPA", capa_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.capa.created",
            ctx.tenant_id(),
            &capa_id.to_string(),
            json!({"capa_id": capa_id, "event_id": event_id, "status": "IN_PROGRESS"}),
        ),
    )
    .await?;

    let row = load_capa(&mut tx, ctx.tenant_id(), capa_id).await?;
    let rendered = capa_json(&row);
    tx.commit().await?;

    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `POST /api/v1/capas/{id}/effectiveness`
pub async fn capa_effectiveness(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let capa_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    ctx.authorize(
        &state,
        Action::ApproveEffectiveness,
        Some("CAPA"),
        Some(capa_id),
    )
    .await?;

    let outcome_raw = req_str(&payload, "outcome")?;
    let outcome = EffectivenessOutcome::parse(&outcome_raw).ok_or_else(|| {
        ApiError::validation(format!(
            "`{outcome_raw}` is not a known effectiveness outcome"
        ))
    })?;
    let evidence = parse_evidence_refs(&payload, "evidence")?;
    let reviewer_actor_id = crate::routes::req_uuid(&payload, "reviewer_actor_id")?;
    let reviewed_at = req_datetime(&payload, "reviewed_at")?;
    let metric_result = opt_str(&payload, "metric_result").unwrap_or_default();
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_capa(&mut tx, ctx.tenant_id(), capa_id).await?;

    let status_raw: String = row.get("status");
    let current = CapaState::parse(&status_raw).unwrap_or(CapaState::InProgress);

    let plan = CapaPlan {
        root_cause: row.get("root_cause"),
        root_cause_evidence: Vec::new(),
        criteria: row.get("criteria"),
        metric: row.get("metric"),
        observation_window_start: row.get("observation_window_start"),
        observation_window_end: row.get("observation_window_end"),
        owner_actor_id: row.get("owner_actor_id"),
        reviewer_actor_id: row.get("reviewer_actor_id"),
        due_date: row
            .get::<Option<DateTime<Utc>>, _>("due_date")
            .unwrap_or_else(|| row.get("observation_window_end")),
    };

    let input = EffectivenessInput {
        outcome,
        evidence: evidence.clone(),
        reviewer_actor_id,
        reviewed_at,
        metric_result: metric_result.clone(),
    };

    let result = apply_effectiveness(current, &plan, &input).map_err(|error| capa_error(&error))?;

    let evidence_json = serde_json::to_value(&evidence)
        .map_err(|error| ApiError::internal(format!("evidence is not serialisable: {error}")))?;
    let reopened_count = row.get::<i32, _>("reopened_count") + i32::from(result.reopen);

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "id": capa_id,
                "status": result.resulting_state.as_str(),
                "reopen": result.reopen,
                "escalate": result.escalate,
                "reopened_count": reopened_count,
                "outcome": outcome.as_str(),
                "dry_run": true,
            }),
        ));
    }

    sqlx::query(
        "UPDATE capas
            SET status = $3,
                reopened_count = $4,
                effectiveness_outcome = $5,
                effectiveness_evidence = $6,
                effectiveness_reviewer_actor = $7,
                effectiveness_reviewed_at = $8,
                effectiveness_metric_result = $9,
                updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(capa_id)
    .bind(result.resulting_state.as_str())
    .bind(reopened_count)
    .bind(outcome.as_str())
    .bind(&evidence_json)
    .bind(reviewer_actor_id)
    .bind(reviewed_at)
    .bind(&metric_result)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "CAPA_EFFECTIVENESS_REVIEWED",
            "CAPA",
            json!({
                "outcome": outcome.as_str(),
                "reviewer_actor_id": reviewer_actor_id,
                "reviewed_at": reviewed_at,
                "metric_result": metric_result,
                "evidence": evidence_json,
                "previous_status": current.as_str(),
                "status": result.resulting_state.as_str(),
                "reopen": result.reopen,
                "escalate": result.escalate,
                "reopened_count": reopened_count,
            }),
        )
        .object("CAPA", capa_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.capa.effectiveness_reviewed",
            ctx.tenant_id(),
            &capa_id.to_string(),
            json!({
                "capa_id": capa_id,
                "outcome": outcome.as_str(),
                "status": result.resulting_state.as_str(),
                "reopen": result.reopen,
                "escalate": result.escalate,
            }),
        ),
    )
    .await?;

    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "id": capa_id,
            "status": result.resulting_state.as_str(),
            "outcome": outcome.as_str(),
            "reopen": result.reopen,
            "escalate": result.escalate,
            "reopened_count": reopened_count,
            "reviewer_actor_id": reviewer_actor_id,
            "reviewed_at": reviewed_at,
            "metric_result": metric_result,
            "evidence": evidence_json,
        }),
    ))
}

// --------------------------------------------------------------------- recall

/// `POST /api/v1/recalls`
pub async fn create_recall(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(&state, Action::StartRecall, Some("RECALL"), None)
        .await?;

    let recall_level = req_str(&payload, "recall_level")?;
    let scope = req_str(&payload, "scope")?;
    let started_at = req_datetime(&payload, "started_at")?;
    let is_dry_run = dry_run(&payload);

    let recall_id = Uuid::new_v4();
    let recall_no = business_code("RC");

    if is_dry_run {
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "id": recall_id,
                "recall_no": recall_no,
                "recall_level": recall_level,
                "scope": scope,
                "status": "OPEN",
                "started_at": started_at,
                "dry_run": true,
            }),
        ));
    }

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;

    sqlx::query(
        "INSERT INTO recalls
            (id, tenant_id, recall_no, recall_level, scope, status, started_at,
             created_by_actor_id)
         VALUES ($1,$2,$3,$4,$5,'OPEN',$6,$7)",
    )
    .bind(recall_id)
    .bind(ctx.tenant_id())
    .bind(&recall_no)
    .bind(&recall_level)
    .bind(&scope)
    .bind(started_at)
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "RECALL_STARTED",
            "RECALL",
            json!({
                "recall_no": recall_no,
                "recall_level": recall_level,
                "scope": scope,
                "started_at": started_at,
            }),
        )
        .object("RECALL", recall_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.recall.started",
            ctx.tenant_id(),
            &recall_id.to_string(),
            json!({"recall_id": recall_id, "recall_no": recall_no, "level": recall_level}),
        ),
    )
    .await?;

    let row = load_recall(&mut tx, ctx.tenant_id(), recall_id).await?;
    let rendered = recall_json(&row);
    tx.commit().await?;

    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `GET /api/v1/recalls`
pub async fn list_recalls(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Response> {
    let limit = query.resolved(200, 1000);
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM recalls WHERE tenant_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2",
    )
    .bind(ctx.tenant_id())
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(recall_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `POST /api/v1/recalls/{id}/statutory`
///
/// Records statutory milestones and evidence. The clocks are never stored, so
/// the response always carries the assessment as of now. A dry run writes
/// nothing but still previews the assessment the recorded facts would produce.
pub async fn record_statutory(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let recall_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    ctx.authorize(&state, Action::StartRecall, Some("RECALL"), Some(recall_id))
        .await?;

    let is_dry_run = dry_run(&payload);

    let risk_known_at = opt_datetime(&payload, "risk_known_at")?;
    let plan_reported_at = opt_datetime(&payload, "plan_reported_at")?;
    let completed_at = opt_datetime(&payload, "completed_at")?;
    let summary_reported_at = opt_datetime(&payload, "summary_reported_at")?;
    let last_progress_report_at = opt_datetime(&payload, "last_progress_report_at")?;
    let extension_until = opt_datetime(&payload, "extension_until")?;
    let notification_failed_at = opt_datetime(&payload, "notification_failed_at")?;
    let progress_report_exempt = opt_bool(&payload, "progress_report_exempt");
    let sold_to_consumers = opt_bool(&payload, "sold_to_consumers");
    let notification_sufficient = opt_bool(&payload, "notification_sufficient");
    let extension_regulator_ref = opt_str(&payload, "extension_regulator_ref");

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    load_recall(&mut tx, ctx.tenant_id(), recall_id).await?;

    sqlx::query(
        "UPDATE recalls
            SET risk_known_at = COALESCE($3, risk_known_at),
                plan_reported_at = COALESCE($4, plan_reported_at),
                completed_at = COALESCE($5, completed_at),
                summary_reported_at = COALESCE($6, summary_reported_at),
                last_progress_report_at = COALESCE($7, last_progress_report_at),
                progress_report_exempt = COALESCE($8, progress_report_exempt),
                extension_regulator_ref = COALESCE($9, extension_regulator_ref),
                extension_until = COALESCE($10, extension_until),
                sold_to_consumers = COALESCE($11, sold_to_consumers),
                notification_sufficient = COALESCE($12, notification_sufficient),
                notification_failed_at = COALESCE($13, notification_failed_at),
                updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(recall_id)
    .bind(risk_known_at)
    .bind(plan_reported_at)
    .bind(completed_at)
    .bind(summary_reported_at)
    .bind(last_progress_report_at)
    .bind(progress_report_exempt)
    .bind(extension_regulator_ref.clone())
    .bind(extension_until)
    .bind(sold_to_consumers)
    .bind(notification_sufficient)
    .bind(notification_failed_at)
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "RECALL_STATUTORY_RECORDED",
            "RECALL",
            json!({
                "risk_known_at": risk_known_at,
                "plan_reported_at": plan_reported_at,
                "completed_at": completed_at,
                "summary_reported_at": summary_reported_at,
                "last_progress_report_at": last_progress_report_at,
                "progress_report_exempt": progress_report_exempt,
                "extension_regulator_ref": extension_regulator_ref,
                "extension_until": extension_until,
                "sold_to_consumers": sold_to_consumers,
                "notification_sufficient": notification_sufficient,
                "notification_failed_at": notification_failed_at,
            }),
        )
        .object("RECALL", recall_id)
        .request(ctx.request_id),
    )
    .await?;

    let row = load_recall(&mut tx, ctx.tenant_id(), recall_id).await?;
    let mut rendered = recall_json(&row);

    if is_dry_run {
        tx.rollback().await.ok();
        if let Value::Object(map) = &mut rendered {
            map.insert("dry_run".to_string(), json!(true));
        }
        return Ok(json_response(StatusCode::OK, rendered));
    }

    tx.commit().await?;
    Ok(json_response(StatusCode::OK, rendered))
}

#[derive(Debug, Deserialize)]
struct AllocationInput {
    lot_ref: String,
    quantity: i64,
    unit: String,
    category: String,
}

#[derive(Debug, Deserialize)]
struct ExplanationInput {
    difference: i64,
    reason: String,
    named_owner: String,
}

/// `POST /api/v1/recalls/{id}/quantities`
pub async fn recall_quantities(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let recall_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    ctx.authorize(&state, Action::WriteRecord, Some("RECALL"), Some(recall_id))
        .await?;

    let as_of = req_datetime(&payload, "as_of")?;
    let affected_quantity = req_i64(&payload, "affected_quantity")?;
    let unit = req_str(&payload, "unit")?;
    let is_dry_run = dry_run(&payload);

    let raw_allocations: Vec<AllocationInput> = crate::routes::req_list(&payload, "allocations")?;
    let raw_explanations: Vec<ExplanationInput> =
        crate::routes::req_list(&payload, "explanations")?;

    let mut allocations = Vec::with_capacity(raw_allocations.len());
    for item in &raw_allocations {
        let category = QuantityCategory::parse(&item.category).ok_or_else(|| {
            ApiError::validation(format!(
                "`{}` is not a known recall quantity category",
                item.category
            ))
        })?;
        allocations.push(LotAllocation {
            lot_ref: item.lot_ref.clone(),
            quantity: item.quantity,
            unit: item.unit.clone(),
            category,
        });
    }

    let explanations: Vec<Explanation> = raw_explanations
        .iter()
        .map(|item| Explanation {
            difference: item.difference,
            reason: item.reason.clone(),
            named_owner: item.named_owner.clone(),
        })
        .collect();

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    load_recall(&mut tx, ctx.tenant_id(), recall_id).await?;

    // Lot state migrations are validated before the balance, so that a lot may
    // never silently change quantity while it moves between categories.
    let existing_rows = sqlx::query(
        "SELECT lot_ref, quantity, unit, category FROM recall_lot_allocations
          WHERE tenant_id = $1 AND recall_id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(recall_id)
    .fetch_all(&mut *tx)
    .await?;

    let existing: Vec<LotAllocation> = existing_rows
        .iter()
        .map(|row| LotAllocation {
            lot_ref: row.get("lot_ref"),
            quantity: row.get("quantity"),
            unit: row.get("unit"),
            category: QuantityCategory::parse(row.get::<String, _>("category").as_str())
                .unwrap_or(QuantityCategory::Unrecovered),
        })
        .collect();

    for proposed in &allocations {
        if let Some(current) = existing
            .iter()
            .find(|item| item.lot_ref == proposed.lot_ref)
        {
            validate_lot_transition(current, proposed).map_err(|error| recall_error(&error))?;
        }
    }

    let balance = check_balance(affected_quantity, &unit, &allocations, &explanations)
        .map_err(|error| recall_error(&error))?;

    let categories_json = serde_json::to_value(&balance.categories)
        .map_err(|error| ApiError::internal(format!("categories are not serialisable: {error}")))?;
    let allocations_json = json!(allocations
        .iter()
        .map(|item| json!({
            "lot_ref": item.lot_ref,
            "quantity": item.quantity,
            "unit": item.unit,
            "category": item.category.as_str(),
        }))
        .collect::<Vec<_>>());
    let explanations_json = json!(explanations
        .iter()
        .map(|item| json!({
            "difference": item.difference,
            "reason": item.reason,
            "named_owner": item.named_owner,
        }))
        .collect::<Vec<_>>());

    let snapshot_id = Uuid::new_v4();
    let balanced = balance.difference == 0;

    let rendered = json!({
        "id": snapshot_id,
        "recall_id": recall_id,
        "as_of": as_of,
        "affected_quantity": balance.affected,
        "unit": balance.unit,
        "difference": balance.difference,
        "balanced": balanced,
        "categories": categories_json,
        "allocations": allocations_json,
        "explanations": explanations_json,
        "explanations_count": explanations.len(),
        "dry_run": is_dry_run,
    });

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, rendered));
    }

    sqlx::query(
        "INSERT INTO recall_quantity_snapshots
            (id, tenant_id, recall_id, as_of, affected_quantity, unit, difference, balanced,
             categories, allocations, explanations, created_by_actor)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(snapshot_id)
    .bind(ctx.tenant_id())
    .bind(recall_id)
    .bind(as_of)
    .bind(balance.affected)
    .bind(&balance.unit)
    .bind(balance.difference)
    .bind(balanced)
    .bind(&categories_json)
    .bind(&allocations_json)
    .bind(&explanations_json)
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    for item in &allocations {
        sqlx::query(
            "INSERT INTO recall_lot_allocations
                (tenant_id, recall_id, lot_ref, quantity, unit, category, snapshot_id, updated_at)
             VALUES ($1,$2,$3,$4,$5,$6,$7, now())
             ON CONFLICT (tenant_id, recall_id, lot_ref)
             DO UPDATE SET quantity = EXCLUDED.quantity,
                           unit = EXCLUDED.unit,
                           category = EXCLUDED.category,
                           snapshot_id = EXCLUDED.snapshot_id,
                           updated_at = now()",
        )
        .bind(ctx.tenant_id())
        .bind(recall_id)
        .bind(&item.lot_ref)
        .bind(item.quantity)
        .bind(&item.unit)
        .bind(item.category.as_str())
        .bind(snapshot_id)
        .execute(&mut *tx)
        .await?;
    }

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "RECALL_QUANTITIES_RECORDED",
            "RECALL",
            json!({
                "recall_id": recall_id,
                "as_of": as_of,
                "affected_quantity": balance.affected,
                "unit": balance.unit,
                "difference": balance.difference,
                "balanced": balanced,
                "categories": categories_json,
                "explanations_count": explanations.len(),
            }),
        )
        .object("RECALL", recall_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.recall.quantities_recorded",
            ctx.tenant_id(),
            &recall_id.to_string(),
            json!({
                "recall_id": recall_id,
                "snapshot_id": snapshot_id,
                "difference": balance.difference,
                "balanced": balanced,
            }),
        ),
    )
    .await?;

    tx.commit().await?;

    Ok(json_response(StatusCode::CREATED, rendered))
}
