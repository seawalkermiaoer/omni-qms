//! Final plan section 8: retention rules, legal holds and disposal approval.
//!
//! Retention is never a single system-wide period. Rules are versioned per
//! record category, product and entity; a record may only be disposed of when
//! every applicable rule is satisfied and no hold is open. Approving a disposal
//! records the approval and never deletes evidence.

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
    dry_run, json_response, opt_i64, opt_str, parse_body, parse_uuid, req_str, req_uuid,
    AuthorizeExt, LimitQuery, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::gate::Action;
use qms_kernel::retention::{
    evaluate, RecordFacts, RetentionBlocker, RetentionDecision, RetentionRule,
};

const RETENTION_OBJECT_TYPES: [&str; 2] = ["OBJECT_RECORD", "SOURCE_RECORD"];

fn rule_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "record_category": row.get::<String, _>("record_category"),
        "product_ref": row.get::<Option<String>, _>("product_ref"),
        "entity_ref": row.get::<Option<String>, _>("entity_ref"),
        "regulation_ref": row.get::<String, _>("regulation_ref"),
        "version": row.get::<i32, _>("version"),
        "months_after_shelf_life": row.get::<Option<i32>, _>("months_after_shelf_life"),
        "minimum_years": row.get::<Option<i32>, _>("minimum_years"),
        "created_by_actor_id": row.get::<Uuid, _>("created_by_actor_id"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
    })
}

fn hold_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "object_type": row.get::<String, _>("object_type"),
        "object_id": row.get::<Uuid, _>("object_id"),
        "hold_kind": row.get::<String, _>("hold_kind"),
        "reason": row.get::<String, _>("reason"),
        "placed_by_actor_id": row.get::<Uuid, _>("placed_by_actor_id"),
        "placed_at": row.get::<DateTime<Utc>, _>("placed_at"),
        "released_at": row.get::<Option<DateTime<Utc>>, _>("released_at"),
        "released_by_actor_id": row.get::<Option<Uuid>, _>("released_by_actor_id"),
        "release_reason": row.get::<Option<String>, _>("release_reason"),
    })
}

fn disposal_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "object_type": row.get::<String, _>("object_type"),
        "object_id": row.get::<Uuid, _>("object_id"),
        "reason": row.get::<String, _>("reason"),
        "retain_until": row.get::<DateTime<Utc>, _>("retain_until"),
        "applied_rules": row.get::<Value, _>("applied_rules"),
        "approved_by_actor_id": row.get::<Uuid, _>("approved_by_actor_id"),
        "approved_at": row.get::<DateTime<Utc>, _>("approved_at"),
    })
}

fn blocker_json(blocker: &RetentionBlocker) -> Value {
    json!({
        "code": blocker.code(),
        "message": blocker.message(),
    })
}

fn decision_json(decision: &RetentionDecision) -> Value {
    json!({
        "retain_until": decision.retain_until,
        "disposable": decision.disposable,
        "blockers": decision.blockers.iter().map(blocker_json).collect::<Vec<_>>(),
        "applied_rules": decision.applied_rules,
    })
}

fn payload_str(payload: &Value, key: &str) -> Option<String> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|value| !value.trim().is_empty())
}

fn payload_datetime(payload: &Value, key: &str) -> Option<DateTime<Utc>> {
    let raw = payload.get(key).and_then(Value::as_str)?;
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|value| value.with_timezone(&Utc))
}

/// Loads the retention facts of one record from the stored record itself, so a
/// caller can never supply a category or a shelf life that shortens retention.
async fn load_facts(
    tx: &mut Tx,
    tenant_id: Uuid,
    object_type: &str,
    object_id: Uuid,
) -> ApiResult<RecordFacts> {
    if !RETENTION_OBJECT_TYPES.contains(&object_type) {
        return Err(ApiError::not_found(
            "RETENTION_OBJECT_TYPE_UNSUPPORTED",
            format!(
                "`{object_type}` is not a retention-addressable record kind; expected one of {}",
                RETENTION_OBJECT_TYPES.join(", ")
            ),
        ));
    }

    let (payload, category, recorded_at) = if object_type == "OBJECT_RECORD" {
        let row = sqlx::query(
            "SELECT object_type, payload, created_at
               FROM object_records
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(object_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "RETENTION_OBJECT_NOT_FOUND",
                "the record does not exist in this tenant",
            )
        })?;
        (
            row.get::<Value, _>("payload"),
            Some(row.get::<String, _>("object_type")),
            row.get::<DateTime<Utc>, _>("created_at"),
        )
    } else {
        let row = sqlx::query(
            "SELECT r.object_type AS linked_object_type,
                    (SELECT v.payload
                       FROM source_record_versions v
                      WHERE v.tenant_id = r.tenant_id AND v.source_record_id = r.id
                      ORDER BY v.version DESC
                      LIMIT 1) AS latest_payload,
                    (SELECT v.occurred_at
                       FROM source_record_versions v
                      WHERE v.tenant_id = r.tenant_id AND v.source_record_id = r.id
                      ORDER BY v.version ASC
                      LIMIT 1) AS first_occurred_at
               FROM source_records r
              WHERE r.tenant_id = $1 AND r.id = $2",
        )
        .bind(tenant_id)
        .bind(object_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "RETENTION_OBJECT_NOT_FOUND",
                "the source record does not exist in this tenant",
            )
        })?;

        let payload = row
            .get::<Option<Value>, _>("latest_payload")
            .ok_or_else(|| {
                ApiError::not_found(
                    "RETENTION_OBJECT_NOT_FOUND",
                    "the source record has no stored version",
                )
            })?;
        let recorded_at = row
            .get::<Option<DateTime<Utc>>, _>("first_occurred_at")
            .ok_or_else(|| {
                ApiError::not_found(
                    "RETENTION_OBJECT_NOT_FOUND",
                    "the source record has no stored version",
                )
            })?;
        (
            payload,
            row.get::<Option<String>, _>("linked_object_type"),
            recorded_at,
        )
    };

    let legal_hold: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM retention_holds
              WHERE tenant_id = $1 AND object_type = $2 AND object_id = $3
                AND released_at IS NULL AND hold_kind = 'LEGAL_HOLD')",
    )
    .bind(tenant_id)
    .bind(object_type)
    .bind(object_id)
    .fetch_one(&mut **tx)
    .await?;
    let investigation_open: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM retention_holds
              WHERE tenant_id = $1 AND object_type = $2 AND object_id = $3
                AND released_at IS NULL AND hold_kind = 'INVESTIGATION')",
    )
    .bind(tenant_id)
    .bind(object_type)
    .bind(object_id)
    .fetch_one(&mut **tx)
    .await?;

    Ok(RecordFacts {
        record_category: payload_str(&payload, "record_category").or(category),
        product_ref: payload_str(&payload, "product_ref"),
        entity_ref: payload_str(&payload, "entity_ref"),
        recorded_at,
        shelf_life_end: payload_datetime(&payload, "shelf_life_end"),
        legal_hold,
        investigation_open,
    })
}

async fn load_rules(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<Vec<RetentionRule>> {
    let rows = sqlx::query(
        "SELECT record_category, product_ref, entity_ref, regulation_ref, version,
                months_after_shelf_life, minimum_years
           FROM retention_rules
          WHERE tenant_id = $1
          ORDER BY created_at DESC",
    )
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(rows
        .iter()
        .map(|row| RetentionRule {
            record_category: row.get("record_category"),
            product_ref: row.get("product_ref"),
            entity_ref: row.get("entity_ref"),
            regulation_ref: row.get("regulation_ref"),
            version: row.get("version"),
            months_after_shelf_life: row
                .get::<Option<i32>, _>("months_after_shelf_life")
                .map(i64::from),
            minimum_years: row.get::<Option<i32>, _>("minimum_years").map(i64::from),
        })
        .collect())
}

struct Evaluation {
    facts: RecordFacts,
    decision: RetentionDecision,
}

async fn evaluate_object(
    tx: &mut Tx,
    tenant_id: Uuid,
    object_type: &str,
    object_id: Uuid,
    now: DateTime<Utc>,
) -> ApiResult<Evaluation> {
    let facts = load_facts(tx, tenant_id, object_type, object_id).await?;
    let rules = load_rules(tx, tenant_id).await?;
    let decision = evaluate(&rules, &facts, now);
    Ok(Evaluation { facts, decision })
}

async fn active_holds(
    tx: &mut Tx,
    tenant_id: Uuid,
    object_type: &str,
    object_id: Uuid,
) -> ApiResult<Vec<Value>> {
    let rows = sqlx::query(
        "SELECT * FROM retention_holds
          WHERE tenant_id = $1 AND object_type = $2 AND object_id = $3 AND released_at IS NULL
          ORDER BY placed_at DESC",
    )
    .bind(tenant_id)
    .bind(object_type)
    .bind(object_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(hold_json).collect())
}

async fn disposal_approvals(
    tx: &mut Tx,
    tenant_id: Uuid,
    object_type: &str,
    object_id: Uuid,
) -> ApiResult<Vec<Value>> {
    let rows = sqlx::query(
        "SELECT * FROM retention_disposals
          WHERE tenant_id = $1 AND object_type = $2 AND object_id = $3
          ORDER BY approved_at DESC",
    )
    .bind(tenant_id)
    .bind(object_type)
    .bind(object_id)
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(disposal_json).collect())
}

/// `POST /api/v1/retention/rules`
pub async fn create_rule(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(
        &state,
        Action::ConfigureRetention,
        Some("RETENTION_RULE"),
        None,
    )
    .await?;

    let record_category = req_str(&payload, "record_category")?;
    let regulation_ref = req_str(&payload, "regulation_ref")?;
    let version = crate::routes::req_i64(&payload, "version")?;
    if version < 1 {
        return Err(ApiError::validation("`version` must be at least 1"));
    }
    let months_after_shelf_life = opt_i64(&payload, "months_after_shelf_life");
    let minimum_years = opt_i64(&payload, "minimum_years");
    if months_after_shelf_life
        .map(|value| value < 0)
        .unwrap_or(true)
        && minimum_years.map(|value| value < 0).unwrap_or(true)
    {
        return Err(ApiError::unprocessable(
            "RETENTION_RULE_INVALID",
            "a retention rule must state at least one non-negative requirement",
        ));
    }
    let product_ref = opt_str(&payload, "product_ref");
    let entity_ref = opt_str(&payload, "entity_ref");
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rule_id = Uuid::new_v4();
    let inserted = sqlx::query(
        "INSERT INTO retention_rules
            (id, tenant_id, record_category, product_ref, entity_ref, regulation_ref, version,
             months_after_shelf_life, minimum_years, created_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
         RETURNING *",
    )
    .bind(rule_id)
    .bind(ctx.tenant_id())
    .bind(&record_category)
    .bind(&product_ref)
    .bind(&entity_ref)
    .bind(&regulation_ref)
    .bind(version as i32)
    .bind(months_after_shelf_life.map(|value| value as i32))
    .bind(minimum_years.map(|value| value as i32))
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await;

    let row = match inserted {
        Ok(row) => row,
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("23505") => {
            tx.rollback().await.ok();
            return Err(ApiError::conflict(
                "RETENTION_RULE_VERSION_EXISTS",
                "this regulation version is already registered for the same scope",
            ));
        }
        Err(error) => return Err(error.into()),
    };

    let rendered = rule_json(&row);
    if is_dry_run {
        tx.rollback().await.ok();
        let mut preview = rendered;
        preview["dry_run"] = json!(true);
        return Ok(json_response(StatusCode::OK, preview));
    }

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "RETENTION_RULE_REGISTERED",
            "PLATFORM",
            json!({
                "retention_rule_id": rule_id,
                "record_category": record_category,
                "product_ref": product_ref,
                "entity_ref": entity_ref,
                "regulation_ref": regulation_ref,
                "version": version,
                "months_after_shelf_life": months_after_shelf_life,
                "minimum_years": minimum_years,
            }),
        )
        .object("RETENTION_RULE", rule_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `GET /api/v1/retention/rules?limit=N`
pub async fn list_rules(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some("RETENTION_RULE"), None)
        .await?;
    let limit = query.resolved(100, 500);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM retention_rules
          WHERE tenant_id = $1
          ORDER BY created_at DESC
          LIMIT $2",
    )
    .bind(ctx.tenant_id())
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    let items = rows.iter().map(rule_json).collect::<Vec<_>>();
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, json!({ "items": items })))
}

/// `GET /api/v1/retention/objects/{object_type}/{object_id}`
pub async fn evaluate_object_endpoint(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path((object_type, object_id)): Path<(String, String)>,
) -> ApiResult<Response> {
    let id = parse_uuid(&object_id, "object_id")?;
    ctx.authorize(&state, Action::Read, Some(&object_type), Some(id))
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let evaluation =
        evaluate_object(&mut tx, ctx.tenant_id(), &object_type, id, Utc::now()).await?;
    let holds = active_holds(&mut tx, ctx.tenant_id(), &object_type, id).await?;
    let disposals = disposal_approvals(&mut tx, ctx.tenant_id(), &object_type, id).await?;
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "object_type": object_type,
            "object_id": id,
            "facts": evaluation.facts,
            "decision": decision_json(&evaluation.decision),
            "holds": holds,
            "disposals": disposals,
        }),
    ))
}

/// `POST /api/v1/retention/holds`
pub async fn place_hold(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let object_type = req_str(&payload, "object_type")?;
    let object_id = req_uuid(&payload, "object_id")?;
    ctx.authorize(
        &state,
        Action::ConfigureRetention,
        Some(&object_type),
        Some(object_id),
    )
    .await?;

    let hold_kind = req_str(&payload, "hold_kind")?;
    if hold_kind != "LEGAL_HOLD" && hold_kind != "INVESTIGATION" {
        return Err(ApiError::validation(
            "`hold_kind` must be LEGAL_HOLD or INVESTIGATION",
        ));
    }
    let reason = req_str(&payload, "reason")?;
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    // The record must exist before a hold can be placed on it.
    load_facts(&mut tx, ctx.tenant_id(), &object_type, object_id).await?;

    let hold_id = Uuid::new_v4();
    let row = sqlx::query(
        "INSERT INTO retention_holds
            (id, tenant_id, object_type, object_id, hold_kind, reason, placed_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7)
         RETURNING *",
    )
    .bind(hold_id)
    .bind(ctx.tenant_id())
    .bind(&object_type)
    .bind(object_id)
    .bind(&hold_kind)
    .bind(&reason)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;

    let rendered = hold_json(&row);
    if is_dry_run {
        tx.rollback().await.ok();
        let mut preview = rendered;
        preview["dry_run"] = json!(true);
        return Ok(json_response(StatusCode::OK, preview));
    }

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "RETENTION_HOLD_PLACED",
            "PLATFORM",
            json!({
                "retention_hold_id": hold_id,
                "object_type": object_type,
                "object_id": object_id,
                "hold_kind": hold_kind,
                "reason": reason,
            }),
        )
        .object(&object_type, object_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `POST /api/v1/retention/holds/{id}/release`
pub async fn release_hold(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let hold_id = parse_uuid(&id, "id")?;
    ctx.authorize(
        &state,
        Action::ConfigureRetention,
        Some("RETENTION_HOLD"),
        Some(hold_id),
    )
    .await?;

    let reason = req_str(&payload, "reason")?;
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let existing =
        sqlx::query("SELECT * FROM retention_holds WHERE tenant_id = $1 AND id = $2 FOR UPDATE")
            .bind(ctx.tenant_id())
            .bind(hold_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| {
                ApiError::not_found(
                    "RETENTION_HOLD_NOT_FOUND",
                    "the hold does not exist in this tenant",
                )
            })?;

    if existing
        .get::<Option<DateTime<Utc>>, _>("released_at")
        .is_some()
    {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "RETENTION_HOLD_ALREADY_RELEASED",
            "a released hold can never be released again",
        ));
    }

    let row = sqlx::query(
        "UPDATE retention_holds
            SET released_at = now(),
                released_by_actor_id = $3,
                release_reason = $4
          WHERE tenant_id = $1 AND id = $2
          RETURNING *",
    )
    .bind(ctx.tenant_id())
    .bind(hold_id)
    .bind(ctx.actor_id())
    .bind(&reason)
    .fetch_one(&mut *tx)
    .await?;

    let rendered = hold_json(&row);
    if is_dry_run {
        tx.rollback().await.ok();
        let mut preview = rendered;
        preview["dry_run"] = json!(true);
        return Ok(json_response(StatusCode::OK, preview));
    }

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "RETENTION_HOLD_RELEASED",
            "PLATFORM",
            json!({
                "retention_hold_id": hold_id,
                "object_type": rendered["object_type"],
                "object_id": rendered["object_id"],
                "hold_kind": rendered["hold_kind"],
                "reason": reason,
            }),
        )
        .object("RETENTION_HOLD", hold_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::OK, rendered))
}

/// `POST /api/v1/retention/disposals`
///
/// Approving a disposal records the approval. It never deletes evidence: the
/// record, its revisions, its signatures and its audit trail all stay.
pub async fn approve_disposal(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let object_type = req_str(&payload, "object_type")?;
    let object_id = req_uuid(&payload, "object_id")?;
    ctx.authorize(
        &state,
        Action::ApproveDisposal,
        Some(&object_type),
        Some(object_id),
    )
    .await?;

    let reason = req_str(&payload, "reason")?;
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let evaluation = evaluate_object(
        &mut tx,
        ctx.tenant_id(),
        &object_type,
        object_id,
        Utc::now(),
    )
    .await?;

    if !evaluation.decision.disposable {
        let blockers = evaluation
            .decision
            .blockers
            .iter()
            .map(blocker_json)
            .collect::<Vec<_>>();
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "RETENTION_DISPOSAL_BLOCKED",
            "the record may not be disposed of yet",
        )
        .with_details(json!({ "blockers": blockers })));
    }

    let retain_until = evaluation.decision.retain_until.ok_or_else(|| {
        ApiError::conflict(
            "RETENTION_DISPOSAL_BLOCKED",
            "the record may not be disposed of yet",
        )
    })?;
    let applied_rules =
        serde_json::to_value(&evaluation.decision.applied_rules).unwrap_or_else(|_| json!([]));

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "object_type": object_type,
                "object_id": object_id,
                "reason": reason,
                "retain_until": retain_until,
                "applied_rules": applied_rules,
                "dry_run": true,
            }),
        ));
    }

    let disposal_id = Uuid::new_v4();
    let row = sqlx::query(
        "INSERT INTO retention_disposals
            (id, tenant_id, object_type, object_id, reason, retain_until, applied_rules,
             approved_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING *",
    )
    .bind(disposal_id)
    .bind(ctx.tenant_id())
    .bind(&object_type)
    .bind(object_id)
    .bind(&reason)
    .bind(retain_until)
    .bind(&applied_rules)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "RETENTION_DISPOSAL_APPROVED",
            "PLATFORM",
            json!({
                "retention_disposal_id": disposal_id,
                "object_type": object_type,
                "object_id": object_id,
                "reason": reason,
                "retain_until": retain_until,
                "applied_rules": applied_rules,
            }),
        )
        .object(&object_type, object_id)
        .request(ctx.request_id),
    )
    .await?;

    let rendered = disposal_json(&row);
    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}
