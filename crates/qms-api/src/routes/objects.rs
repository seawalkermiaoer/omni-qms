//! Registry-driven object records.
//!
//! The base objects that are not part of the quality event chain are stored
//! here. The object registry stays the single source of truth: states,
//! transitions, required fields, ownership and the gate of every transition
//! come from the kernel, never from a request body.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Map, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::auth::verify_actor_password;
use crate::db::{append_audit, begin_tenant, cloudevent, insert_outbox, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    denial_error, dry_run, json_response, parse_body, parse_uuid, req_str, AuthorizeExt,
    LimitQuery, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::canonical::digest_value;
use qms_kernel::gate::Action;
use qms_kernel::objects::{contract, registry, ObjectContract};
use qms_kernel::signature::SigningMeaning;
use qms_kernel::workflow::{
    check_create, check_transition, create_action, ownership, signing_meaning, transition_action,
    LinkedRecord, Ownership, TransitionRequest, WorkflowError,
};

/// Body keys that belong to the envelope rather than to the record payload.
const RESERVED_KEYS: &[&str] = &["linked_refs", "dry_run", "reason", "payload_patch"];

fn workflow_error(error: &WorkflowError) -> ApiError {
    match error {
        WorkflowError::UnknownObject { .. } => ApiError::not_found(error.code(), error.message()),
        WorkflowError::RequiredFieldsMissing { fields, .. } => {
            ApiError::unprocessable(error.code(), error.message())
                .with_details(json!({ "fields": fields }))
        }
        WorkflowError::SourceBindingRequired { .. } => {
            ApiError::unprocessable(error.code(), error.message())
        }
        WorkflowError::GuardFailed { code, .. } if *code == "SIGNATURE_REQUIRED" => {
            ApiError::precondition_required(error.code(), error.message())
        }
        WorkflowError::Gate(denial) => denial_error(denial),
        _ => ApiError::conflict(error.code(), error.message()),
    }
}

fn ownership_str(object_type: &str) -> &'static str {
    match ownership(object_type) {
        Ownership::QmsOwned => "QMS_OWNED",
        Ownership::SourceOwned => "SOURCE_OWNED",
    }
}

fn audit_category(object_type: &str) -> &'static str {
    match ownership(object_type) {
        Ownership::QmsOwned => "QUALITY",
        Ownership::SourceOwned => "SOURCE",
    }
}

fn contract_json(entry: &ObjectContract) -> Value {
    json!({
        "name": entry.name,
        "version": entry.version,
        "description": entry.description,
        "workflow_status": entry.workflow_status.as_str(),
        "ownership": ownership_str(entry.name),
        "create_action": create_action(entry.name).as_str(),
        "source_systems": entry.source_systems,
        "states": entry.states,
        "initial_state": entry.initial_state,
        "transitions": entry
            .transitions
            .iter()
            .map(|(from, to)| {
                json!({
                    "from": from,
                    "to": to,
                    "action": transition_action(entry.name, from, to).as_str(),
                    "requires_signature": signing_meaning(entry.name, from, to).is_some(),
                    "signing_meaning": signing_meaning(entry.name, from, to)
                        .map(SigningMeaning::as_str),
                })
            })
            .collect::<Vec<_>>(),
        "required_fields": entry.required_fields,
        "traits": entry.traits,
        "schema": (entry.schema)(),
    })
}

/// The business key a guard uses to talk about a record.
fn business_key(object_type: &str, payload: &Value) -> String {
    let key = match object_type {
        "TrainingRecord" => "employee_ref",
        "InspectionSpec" => "spec_no",
        "ComplianceParty" => "party_name",
        "ProductReference" => "product_ref",
        "LotGenealogy" => "lot_ref",
        _ => "title",
    };
    payload
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn version_label(payload: &Value, record_version: i64) -> String {
    payload
        .get("version")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| record_version.to_string())
}

fn record_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "object_type": row.get::<String, _>("object_type"),
        "status": row.get::<String, _>("status"),
        "version": row.get::<i32, _>("version"),
        "site_id": row.get::<Option<String>, _>("site_id"),
        "payload": row.get::<Value, _>("payload"),
        "linked_refs": row.get::<Value, _>("linked_refs"),
        "source_system": row.get::<Option<String>, _>("source_system"),
        "source_record_ref": row.get::<Option<String>, _>("source_record_ref"),
        "created_by_actor_id": row.get::<Uuid, _>("created_by_actor_id"),
        "created_by_kind": row.get::<String, _>("created_by_kind"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
        "updated_at": row.get::<DateTime<Utc>, _>("updated_at"),
    })
}

fn require_contract(object_type: &str) -> ApiResult<&'static ObjectContract> {
    contract(object_type).ok_or_else(|| {
        ApiError::not_found(
            "OBJECT_UNKNOWN",
            format!("`{object_type}` is not a known base object"),
        )
    })
}

fn payload_from_body(body: &Value) -> Value {
    let mut map = Map::new();
    if let Some(object) = body.as_object() {
        for (key, value) in object {
            if !RESERVED_KEYS.contains(&key.as_str()) {
                map.insert(key.clone(), value.clone());
            }
        }
    }
    Value::Object(map)
}

fn merge_patch(payload: &Value, patch: &Value) -> Value {
    let mut merged = payload.as_object().cloned().unwrap_or_default();
    if let Some(object) = patch.as_object() {
        for (key, value) in object {
            merged.insert(key.clone(), value.clone());
        }
    }
    Value::Object(merged)
}

async fn load_record(
    tx: &mut Tx,
    tenant_id: Uuid,
    object_type: &str,
    id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    sqlx::query(
        "SELECT * FROM object_records WHERE tenant_id = $1 AND object_type = $2 AND id = $3",
    )
    .bind(tenant_id)
    .bind(object_type)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or_else(|| {
        ApiError::not_found(
            "OBJECT_RECORD_NOT_FOUND",
            "the record does not exist in this tenant",
        )
    })
}

async fn validate_linked_refs(tx: &mut Tx, tenant_id: Uuid, refs: &Value) -> ApiResult<Value> {
    let items = refs
        .as_array()
        .ok_or_else(|| ApiError::validation("`linked_refs` must be an array"))?;

    let mut normalized = Vec::new();
    for item in items {
        let object_type = item
            .get("object_type")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                ApiError::validation("every linked ref needs an `object_type` string")
            })?;
        let raw_id = item
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiError::validation("every linked ref needs an `id` string"))?;
        let id = parse_uuid(raw_id, "linked_refs.id")?;

        let stored =
            sqlx::query("SELECT object_type FROM object_records WHERE tenant_id = $1 AND id = $2")
                .bind(tenant_id)
                .bind(id)
                .fetch_optional(&mut **tx)
                .await?;
        match stored {
            Some(row) if row.get::<String, _>("object_type") == object_type => {}
            _ => {
                return Err(ApiError::unprocessable(
                    "LINKED_REF_INVALID",
                    format!("{object_type} {id} does not exist in this tenant"),
                ))
            }
        }
        normalized.push(json!({"object_type": object_type, "id": id.to_string()}));
    }

    Ok(Value::Array(normalized))
}

async fn resolve_linked(
    tx: &mut Tx,
    tenant_id: Uuid,
    refs: &Value,
) -> ApiResult<Vec<LinkedRecord>> {
    let mut resolved = Vec::new();
    let Some(items) = refs.as_array() else {
        return Ok(resolved);
    };

    for item in items {
        let object_type = item
            .get("object_type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let raw_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        let Ok(id) = Uuid::parse_str(raw_id) else {
            continue;
        };
        let row = sqlx::query(
            "SELECT object_type, status, version, payload
               FROM object_records
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(tenant_id)
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?;
        let Some(row) = row else { continue };
        let stored_type: String = row.get("object_type");
        if stored_type != object_type {
            continue;
        }
        let payload: Value = row.get("payload");
        let version: i32 = row.get("version");
        resolved.push(LinkedRecord {
            id: raw_id.to_string(),
            object_type: stored_type.clone(),
            status: row.get("status"),
            business_key: business_key(&stored_type, &payload),
            version: version_label(&payload, i64::from(version)),
        });
    }

    Ok(resolved)
}

async fn insert_revision(
    tx: &mut Tx,
    ctx: &ReqCtx,
    record_id: Uuid,
    version: i64,
    status: &str,
    payload: &Value,
    reason: &str,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO object_record_revisions
            (id, tenant_id, object_record_id, version, status, payload, reason,
             changed_by_actor_id, changed_by_kind)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.tenant_id())
    .bind(record_id)
    .bind(version as i32)
    .bind(status)
    .bind(payload)
    .bind(reason)
    .bind(ctx.actor_id())
    .bind(ctx.actor_kind())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

fn require_if_match(header: Option<&str>, current: i64) -> ApiResult<()> {
    let Some(raw) = header else {
        return Ok(());
    };
    let expected = raw.trim().trim_matches('"');
    if expected != current.to_string() {
        return Err(ApiError::conflict(
            "VERSION_MISMATCH",
            format!("the record is at version {current}"),
        ));
    }
    Ok(())
}

/// `GET /api/v1/objects`
pub async fn list_contracts(_ctx: ReqCtx) -> ApiResult<Response> {
    let items: Vec<Value> = registry().iter().map(contract_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `POST /api/v1/objects/{object_type}/records`
pub async fn create_record(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(object_type): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let contract = require_contract(&object_type)?;
    let body = parse_body(&body)?;
    let payload = payload_from_body(&body);
    let is_dry_run = dry_run(&body);

    ctx.authorize(
        &state,
        create_action(&object_type),
        Some(&object_type),
        None,
    )
    .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;

    let linked_refs = match body.get("linked_refs") {
        Some(refs) => validate_linked_refs(&mut tx, ctx.tenant_id(), refs).await?,
        None => Value::Array(vec![]),
    };

    if let Err(error) = check_create(ctx.actor(), &object_type, &payload) {
        tx.rollback().await.ok();
        return Err(workflow_error(&error));
    }

    let id = Uuid::new_v4();
    let status = contract.initial_state;
    let source_system = payload
        .get("source_system")
        .and_then(Value::as_str)
        .map(str::to_string);
    let source_record_ref = payload
        .get("source_record_ref")
        .and_then(Value::as_str)
        .map(str::to_string);
    let site_id = body
        .get("site_id")
        .or_else(|| payload.get("site_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    if let Some(ref site) = site_id {
        if !ctx.auth.site_scope.is_empty() && !ctx.auth.site_scope.iter().any(|s| s == site) {
            tx.rollback().await.ok();
            return Err(ApiError::forbidden(
                "SITE_SCOPE_DENIED",
                format!("actor is not permitted to create records for site `{site}`"),
            ));
        }
    }

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "dry_run": true,
                "id": id,
                "object_type": object_type,
                "status": status,
                "version": 1,
                "site_id": site_id,
                "payload": payload,
                "linked_refs": linked_refs,
            }),
        ));
    }

    sqlx::query(
        "INSERT INTO object_records
            (id, tenant_id, object_type, status, version, site_id, payload, linked_refs,
             source_system, source_record_ref, created_by_actor_id, created_by_kind)
         VALUES ($1, $2, $3, $4, 1, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(id)
    .bind(ctx.tenant_id())
    .bind(&object_type)
    .bind(status)
    .bind(&site_id)
    .bind(&payload)
    .bind(&linked_refs)
    .bind(&source_system)
    .bind(&source_record_ref)
    .bind(ctx.actor_id())
    .bind(ctx.actor_kind())
    .execute(&mut *tx)
    .await?;

    insert_revision(&mut tx, &ctx, id, 1, status, &payload, "created").await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "OBJECT_RECORD_CREATED",
            audit_category(&object_type),
            json!({
                "object_type": object_type,
                "status": status,
                "source_system": source_system,
                "source_record_ref": source_record_ref,
            }),
        )
        .object(object_type.clone(), id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.object_record.created",
            ctx.tenant_id(),
            &id.to_string(),
            json!({"object_type": object_type, "record_id": id, "status": status}),
        ),
    )
    .await?;

    let row = load_record(&mut tx, ctx.tenant_id(), &object_type, id).await?;
    let rendered = record_json(&row);
    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

#[derive(Debug, serde::Deserialize, Default)]
pub struct ObjectsListQuery {
    pub limit: Option<i64>,
    pub site_id: Option<String>,
}

/// `GET /api/v1/objects/{object_type}/records?limit=N&site_id=CODE`
pub async fn list_records(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(object_type): Path<String>,
    Query(query): Query<ObjectsListQuery>,
) -> ApiResult<Response> {
    require_contract(&object_type)?;
    let limit = LimitQuery { limit: query.limit }.resolved(100, 1000);
    let site_filter = query
        .site_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    ctx.authorize(&state, Action::Read, Some(&object_type), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = if let Some(ref site_code) = site_filter {
        sqlx::query(
            "SELECT * FROM object_records
              WHERE tenant_id = $1 AND object_type = $2 AND site_id = $3
              ORDER BY created_at DESC
              LIMIT $4",
        )
        .bind(ctx.tenant_id())
        .bind(&object_type)
        .bind(site_code)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await?
    } else {
        sqlx::query(
            "SELECT * FROM object_records
              WHERE tenant_id = $1 AND object_type = $2
              ORDER BY created_at DESC
              LIMIT $3",
        )
        .bind(ctx.tenant_id())
        .bind(&object_type)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await?
    };
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(record_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `GET /api/v1/objects/{object_type}/records/{id}`
pub async fn record_detail(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path((object_type, id)): Path<(String, String)>,
) -> ApiResult<Response> {
    require_contract(&object_type)?;
    let record_id = parse_uuid(&id, "id")?;

    ctx.authorize(&state, Action::Read, Some(&object_type), Some(record_id))
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_record(&mut tx, ctx.tenant_id(), &object_type, record_id).await?;

    let revisions = sqlx::query(
        "SELECT version, status, payload, reason, changed_by_actor_id, changed_by_kind, created_at
           FROM object_record_revisions
          WHERE tenant_id = $1 AND object_record_id = $2
          ORDER BY version ASC",
    )
    .bind(ctx.tenant_id())
    .bind(record_id)
    .fetch_all(&mut *tx)
    .await?;

    let signatures = sqlx::query(
        "SELECT id, object_version, signer_actor_id, signer_kind, signing_meaning,
                record_digest, signed_at
           FROM signatures
          WHERE tenant_id = $1 AND object_type = $2 AND object_id = $3
          ORDER BY signed_at ASC",
    )
    .bind(ctx.tenant_id())
    .bind(&object_type)
    .bind(record_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut rendered = record_json(&row);
    rendered["revisions"] = json!(revisions
        .iter()
        .map(|revision| json!({
            "version": revision.get::<i32, _>("version"),
            "status": revision.get::<String, _>("status"),
            "payload": revision.get::<Value, _>("payload"),
            "reason": revision.get::<String, _>("reason"),
            "changed_by_actor_id": revision.get::<Uuid, _>("changed_by_actor_id"),
            "changed_by_kind": revision.get::<String, _>("changed_by_kind"),
            "created_at": revision.get::<DateTime<Utc>, _>("created_at"),
        }))
        .collect::<Vec<_>>());
    rendered["signatures"] = json!(signatures
        .iter()
        .map(|signature| json!({
            "id": signature.get::<Uuid, _>("id"),
            "object_version": signature.get::<i32, _>("object_version"),
            "signer_actor_id": signature.get::<Uuid, _>("signer_actor_id"),
            "signer_kind": signature.get::<String, _>("signer_kind"),
            "signing_meaning": signature.get::<String, _>("signing_meaning"),
            "record_digest": signature.get::<String, _>("record_digest"),
            "signed_at": signature.get::<DateTime<Utc>, _>("signed_at"),
        }))
        .collect::<Vec<_>>());

    Ok(json_response(StatusCode::OK, rendered))
}

/// `PATCH /api/v1/objects/{object_type}/records/{id}`
pub async fn revise_record(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path((object_type, id)): Path<(String, String)>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> ApiResult<Response> {
    require_contract(&object_type)?;
    let record_id = parse_uuid(&id, "id")?;
    let body = parse_body(&body)?;
    let reason = req_str(&body, "reason")?;
    let is_dry_run = dry_run(&body);

    ctx.authorize(
        &state,
        create_action(&object_type),
        Some(&object_type),
        Some(record_id),
    )
    .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_record(&mut tx, ctx.tenant_id(), &object_type, record_id).await?;
    let version = i64::from(row.get::<i32, _>("version"));
    require_if_match(
        headers
            .get("if-match")
            .and_then(|value| value.to_str().ok()),
        version,
    )?;

    let merged = merge_patch(&row.get::<Value, _>("payload"), &payload_from_body(&body));
    let linked_refs = match body.get("linked_refs") {
        Some(refs) => validate_linked_refs(&mut tx, ctx.tenant_id(), refs).await?,
        None => row.get::<Value, _>("linked_refs"),
    };

    if let Err(error) = check_create(ctx.actor(), &object_type, &merged) {
        tx.rollback().await.ok();
        return Err(workflow_error(&error));
    }

    if is_dry_run {
        let mut rendered = record_json(&row);
        rendered["dry_run"] = json!(true);
        rendered["payload"] = merged;
        rendered["linked_refs"] = linked_refs;
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, rendered));
    }

    let new_version = version + 1;
    let status: String = row.get("status");
    sqlx::query(
        "UPDATE object_records
            SET payload = $4, linked_refs = $5, version = $6, updated_at = now()
          WHERE tenant_id = $1 AND object_type = $2 AND id = $3",
    )
    .bind(ctx.tenant_id())
    .bind(&object_type)
    .bind(record_id)
    .bind(&merged)
    .bind(&linked_refs)
    .bind(new_version as i32)
    .execute(&mut *tx)
    .await?;

    insert_revision(
        &mut tx,
        &ctx,
        record_id,
        new_version,
        &status,
        &merged,
        &reason,
    )
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "OBJECT_RECORD_REVISED",
            audit_category(&object_type),
            json!({
                "object_type": object_type,
                "version": new_version,
                "reason": reason,
            }),
        )
        .object(object_type.clone(), record_id)
        .request(ctx.request_id),
    )
    .await?;

    let row = load_record(&mut tx, ctx.tenant_id(), &object_type, record_id).await?;
    let rendered = record_json(&row);
    tx.commit().await?;
    Ok(json_response(StatusCode::OK, rendered))
}

struct TransitionPlan {
    from: String,
    to: String,
    payload: Value,
    linked_refs: Value,
    version: i64,
}

async fn plan_transition(
    tx: &mut Tx,
    ctx: &ReqCtx,
    object_type: &str,
    record_id: Uuid,
    body: &Value,
    to_state: &str,
) -> ApiResult<TransitionPlan> {
    let row = load_record(tx, ctx.tenant_id(), object_type, record_id).await?;
    let from: String = row.get("status");
    let version = i64::from(row.get::<i32, _>("version"));

    let payload = match body.get("payload_patch") {
        Some(patch) => merge_patch(&row.get::<Value, _>("payload"), patch),
        None => row.get::<Value, _>("payload"),
    };
    let linked_refs = match body.get("linked_refs") {
        Some(refs) => validate_linked_refs(tx, ctx.tenant_id(), refs).await?,
        None => row.get::<Value, _>("linked_refs"),
    };

    Ok(TransitionPlan {
        from,
        to: to_state.to_string(),
        payload,
        linked_refs,
        version,
    })
}

async fn apply_transition(
    tx: &mut Tx,
    ctx: &ReqCtx,
    object_type: &str,
    record_id: Uuid,
    plan: &TransitionPlan,
    reason: &str,
) -> ApiResult<()> {
    let new_version = plan.version + 1;
    sqlx::query(
        "UPDATE object_records
            SET status = $4, payload = $5, linked_refs = $6, version = $7, updated_at = now()
          WHERE tenant_id = $1 AND object_type = $2 AND id = $3",
    )
    .bind(ctx.tenant_id())
    .bind(object_type)
    .bind(record_id)
    .bind(&plan.to)
    .bind(&plan.payload)
    .bind(&plan.linked_refs)
    .bind(new_version as i32)
    .execute(&mut **tx)
    .await?;

    insert_revision(
        tx,
        ctx,
        record_id,
        new_version,
        &plan.to,
        &plan.payload,
        reason,
    )
    .await?;

    append_audit(
        tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "OBJECT_RECORD_TRANSITIONED",
            audit_category(object_type),
            json!({
                "object_type": object_type,
                "from": plan.from,
                "to": plan.to,
                "reason": reason,
            }),
        )
        .object(object_type.to_string(), record_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.object_record.transitioned",
            ctx.tenant_id(),
            &record_id.to_string(),
            json!({"object_type": object_type, "record_id": record_id, "from": plan.from, "to": plan.to}),
        ),
    )
    .await?;

    Ok(())
}

/// `POST /api/v1/objects/{object_type}/records/{id}/transition`
pub async fn transition_record(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path((object_type, id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult<Response> {
    require_contract(&object_type)?;
    let record_id = parse_uuid(&id, "id")?;
    let body = parse_body(&body)?;
    let to_state = req_str(&body, "to_state")?;
    let reason = req_str(&body, "reason")?;
    let is_dry_run = dry_run(&body);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let plan = plan_transition(&mut tx, &ctx, &object_type, record_id, &body, &to_state).await?;

    ctx.authorize(
        &state,
        transition_action(&object_type, &plan.from, &plan.to),
        Some(&object_type),
        Some(record_id),
    )
    .await?;

    let linked = resolve_linked(&mut tx, ctx.tenant_id(), &plan.linked_refs).await?;
    let request = TransitionRequest {
        object: &object_type,
        from: &plan.from,
        to: &plan.to,
        reason: &reason,
        payload: &plan.payload,
        linked: &linked,
        signature_present: false,
    };
    if let Err(error) = check_transition(ctx.actor(), &request) {
        tx.rollback().await.ok();
        return Err(workflow_error(&error));
    }

    if is_dry_run {
        let row = load_record(&mut tx, ctx.tenant_id(), &object_type, record_id).await?;
        let mut rendered = record_json(&row);
        rendered["dry_run"] = json!(true);
        rendered["planned_state"] = json!(plan.to);
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, rendered));
    }

    apply_transition(&mut tx, &ctx, &object_type, record_id, &plan, &reason).await?;

    let row = load_record(&mut tx, ctx.tenant_id(), &object_type, record_id).await?;
    let rendered = record_json(&row);
    tx.commit().await?;
    Ok(json_response(StatusCode::OK, rendered))
}

/// `POST /api/v1/objects/{object_type}/records/{id}/esign`
///
/// Human only. The password re-authentication, the signature, its audit record
/// and the optional state change commit in one transaction.
pub async fn esign_record(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path((object_type, id)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult<Response> {
    require_contract(&object_type)?;
    let record_id = parse_uuid(&id, "id")?;
    let body = parse_body(&body)?;
    let password = req_str(&body, "password")?;
    let meaning_raw = req_str(&body, "signing_meaning")?;
    let meaning = SigningMeaning::parse(&meaning_raw).ok_or_else(|| {
        ApiError::validation(format!("`{meaning_raw}` is not a known signing meaning"))
    })?;
    let to_state = body
        .get("to_state")
        .and_then(Value::as_str)
        .map(str::to_string);
    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("signed")
        .to_string();
    let is_dry_run = dry_run(&body);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let plan = match &to_state {
        Some(target) => {
            Some(plan_transition(&mut tx, &ctx, &object_type, record_id, &body, target).await?)
        }
        None => None,
    };

    let action = match &plan {
        Some(plan) => transition_action(&object_type, &plan.from, &plan.to),
        None => Action::Sign,
    };
    ctx.authorize(&state, action, Some(&object_type), Some(record_id))
        .await?;

    verify_actor_password(&state, ctx.tenant_id(), ctx.actor_id(), &password).await?;

    if let Some(plan) = &plan {
        let required = signing_meaning(&object_type, &plan.from, &plan.to).ok_or_else(|| {
            ApiError::conflict(
                "SIGNATURE_NOT_APPLICABLE",
                "this transition does not take a signature; use the transition endpoint",
            )
        })?;
        if required != meaning {
            return Err(ApiError::validation(format!(
                "this transition requires the {} signing meaning",
                required.as_str()
            )));
        }

        let linked = resolve_linked(&mut tx, ctx.tenant_id(), &plan.linked_refs).await?;
        let request = TransitionRequest {
            object: &object_type,
            from: &plan.from,
            to: &plan.to,
            reason: &reason,
            payload: &plan.payload,
            linked: &linked,
            signature_present: true,
        };
        if let Err(error) = check_transition(ctx.actor(), &request) {
            tx.rollback().await.ok();
            return Err(workflow_error(&error));
        }
    }

    let row = load_record(&mut tx, ctx.tenant_id(), &object_type, record_id).await?;
    let signed_status = plan
        .as_ref()
        .map(|plan| plan.to.clone())
        .unwrap_or_else(|| row.get::<String, _>("status"));
    let signed_payload = plan
        .as_ref()
        .map(|plan| plan.payload.clone())
        .unwrap_or_else(|| row.get::<Value, _>("payload"));
    let signed_version = plan
        .as_ref()
        .map(|plan| plan.version + 1)
        .unwrap_or_else(|| i64::from(row.get::<i32, _>("version")));

    if is_dry_run {
        let mut rendered = record_json(&row);
        rendered["dry_run"] = json!(true);
        rendered["planned_state"] = json!(signed_status);
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, rendered));
    }

    let digest = digest_value(&json!({
        "object_type": object_type,
        "object_id": record_id,
        "status": signed_status,
        "version": signed_version,
        "payload": signed_payload,
    }))
    .map_err(|error| {
        ApiError::internal(format!("the record could not be canonicalised: {error}"))
    })?;

    let audit_id = append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "OBJECT_RECORD_SIGNED",
            audit_category(&object_type),
            json!({
                "object_type": object_type,
                "signing_meaning": meaning.as_str(),
                "object_version": signed_version,
                "record_digest": digest,
                "to_state": to_state,
            }),
        )
        .object(object_type.clone(), record_id)
        .request(ctx.request_id),
    )
    .await?;

    let signature_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO signatures
            (id, tenant_id, object_type, object_id, object_version, signer_actor_id,
             signer_kind, signing_meaning, record_digest, audit_record_id, request_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
    )
    .bind(signature_id)
    .bind(ctx.tenant_id())
    .bind(&object_type)
    .bind(record_id)
    .bind(signed_version as i32)
    .bind(ctx.actor_id())
    .bind(ctx.actor_kind())
    .bind(meaning.as_str())
    .bind(&digest)
    .bind(audit_id)
    .bind(ctx.request_id)
    .execute(&mut *tx)
    .await?;

    if let Some(plan) = &plan {
        apply_transition(&mut tx, &ctx, &object_type, record_id, plan, &reason).await?;
    }

    let row = load_record(&mut tx, ctx.tenant_id(), &object_type, record_id).await?;
    let mut rendered = record_json(&row);
    rendered["signature"] = json!({
        "id": signature_id,
        "signing_meaning": meaning.as_str(),
        "record_digest": digest,
        "object_version": signed_version,
    });
    tx.commit().await?;
    Ok(json_response(StatusCode::OK, rendered))
}
