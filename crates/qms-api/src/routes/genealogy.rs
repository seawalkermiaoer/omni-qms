//! Final plan sections 3.2 and 7.2: unified lot semantics and batch genealogy.
//!
//! A lot is identified by its plant, the source system that owns it and the
//! primary key that system uses for the lot, so the same batch number can
//! never silently merge two physical lots. Material and material version are
//! explicit, every timestamp must carry a zone, and a trace with any blocker
//! may never be presented as "everything is safe".

use std::collections::{BTreeMap, BTreeSet};

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    denial_error, dry_run, field, json_response, opt_str, parse_body, req_str, AuthorizeExt, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::gate::{assert_source_system_allowed, Action};
use qms_kernel::genealogy::{
    convert_units, parse_utc, trace_back, trace_forward, Edge, EdgeKind, GenealogyBlocker, Lot,
    LotKind, NodeKey, NodeRef, TraceResult,
};

// ------------------------------------------------------------------- helpers

fn node_json(node: &NodeRef) -> Value {
    json!({
        "site_id": node.key.site_id,
        "source_system": node.key.source_system,
        "lot_key": node.key.lot_key,
        "lot_ref": node.lot_ref,
    })
}

fn blocker_json(blocker: &GenealogyBlocker) -> Value {
    let mut map = Map::new();
    map.insert("code".to_string(), json!(blocker.code()));
    map.insert("message".to_string(), json!(blocker.message()));
    match blocker {
        GenealogyBlocker::RootUnknown { node }
        | GenealogyBlocker::LotUnknown { node }
        | GenealogyBlocker::SourceMissing { node }
        | GenealogyBlocker::UnitUnknown { node, .. }
        | GenealogyBlocker::UnitIncompatible { node, .. }
        | GenealogyBlocker::MaterialVersionMissing { node }
        | GenealogyBlocker::QuantityNotConserved { node, .. }
        | GenealogyBlocker::DownstreamUnknown { node } => {
            map.insert("node".to_string(), node_json(node));
        }
        GenealogyBlocker::ExpiredInput {
            node,
            expiry_at,
            consumed_at,
        } => {
            map.insert("node".to_string(), node_json(node));
            map.insert("expiry_at".to_string(), json!(expiry_at));
            map.insert("consumed_at".to_string(), json!(consumed_at));
        }
        GenealogyBlocker::MaterialVersionMismatch {
            node,
            other,
            material_ref,
            material_version,
            other_material_version,
        } => {
            map.insert("node".to_string(), node_json(node));
            map.insert("other".to_string(), node_json(other));
            map.insert("material_ref".to_string(), json!(material_ref));
            map.insert("material_version".to_string(), json!(material_version));
            map.insert(
                "other_material_version".to_string(),
                json!(other_material_version),
            );
        }
    }
    match blocker {
        GenealogyBlocker::UnitUnknown { unit, .. } => {
            map.insert("unit".to_string(), json!(unit));
        }
        GenealogyBlocker::UnitIncompatible {
            unit, other_unit, ..
        } => {
            map.insert("unit".to_string(), json!(unit));
            map.insert("other_unit".to_string(), json!(other_unit));
        }
        GenealogyBlocker::QuantityNotConserved {
            base_unit,
            charged_in,
            charged_out,
            ..
        } => {
            map.insert("base_unit".to_string(), json!(base_unit));
            map.insert("charged_in".to_string(), json!(charged_in));
            map.insert("charged_out".to_string(), json!(charged_out));
        }
        _ => {}
    }
    Value::Object(map)
}

fn flow_json(flow: &qms_kernel::genealogy::NormalizedFlow) -> Value {
    json!({
        "node": node_json(&flow.node),
        "base_unit": flow.base_unit,
        "quantity": flow.quantity,
        "edge_count": flow.edge_count,
    })
}

/// Renders one trace.
///
/// A trace only ever establishes coverage. It never establishes that everything
/// is safe, so the claim is refused even when the trace is complete.
fn trace_json(
    result: &TraceResult,
    direction: &str,
    lot_refs: &BTreeMap<NodeKey, String>,
) -> Value {
    let reached: BTreeSet<&str> = result
        .nodes
        .iter()
        .filter_map(|node| lot_refs.get(node).map(String::as_str))
        .collect();
    // Only the batch numbers of this trace are reported, so a report keyed by
    // batch number alone can never silently merge two physical lots.
    let ambiguous: Vec<&String> = result
        .ambiguous_lot_refs
        .iter()
        .filter(|lot_ref| reached.contains(lot_ref.as_str()))
        .collect();

    json!({
        "direction": direction,
        "root": {
            "site_id": result.root.site_id,
            "source_system": result.root.source_system,
            "lot_key": result.root.lot_key,
            "lot_ref": lot_refs.get(&result.root),
        },
        "complete": result.complete,
        "coverage": if result.complete { "COMPLETE" } else { "INCOMPLETE" },
        "all_safe_claim_permitted": false,
        "nodes": result
            .nodes
            .iter()
            .map(|node| json!({
                "site_id": node.site_id,
                "source_system": node.source_system,
                "lot_key": node.lot_key,
                "lot_ref": lot_refs.get(node),
            }))
            .collect::<Vec<_>>(),
        "edges": result
            .edges
            .iter()
            .map(|edge| json!({
                "from": {
                    "site_id": edge.from.site_id,
                    "source_system": edge.from.source_system,
                    "lot_key": edge.from.lot_key,
                },
                "to": {
                    "site_id": edge.to.site_id,
                    "source_system": edge.to.source_system,
                    "lot_key": edge.to.lot_key,
                },
                "edge_kind": edge.kind.as_str(),
                "quantity": edge.quantity,
                "unit": edge.unit,
                "occurred_at": edge.occurred_at,
            }))
            .collect::<Vec<_>>(),
        "inputs": result.inputs.iter().map(flow_json).collect::<Vec<_>>(),
        "outputs": result.outputs.iter().map(flow_json).collect::<Vec<_>>(),
        "blockers": result.blockers.iter().map(blocker_json).collect::<Vec<_>>(),
        "ambiguous_lot_refs": ambiguous,
    })
}

async fn lot_exists(tx: &mut Tx, tenant_id: Uuid, key: &NodeKey) -> ApiResult<bool> {
    let found: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM genealogy_lots
          WHERE tenant_id = $1 AND site_id = $2 AND source_system = $3 AND lot_key = $4",
    )
    .bind(tenant_id)
    .bind(&key.site_id)
    .bind(&key.source_system)
    .bind(&key.lot_key)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(found.is_some())
}

async fn load_lots(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<Vec<Lot>> {
    let rows = sqlx::query(
        "SELECT site_id, source_system, lot_key, lot_ref, lot_kind, material_ref,
                material_version, supplier_lot_ref, expiry_at
           FROM genealogy_lots
          WHERE tenant_id = $1
          ORDER BY site_id ASC, source_system ASC, lot_key ASC",
    )
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(rows
        .iter()
        .map(|row| {
            let kind = row.get::<String, _>("lot_kind");
            Lot {
                key: NodeKey {
                    site_id: row.get::<String, _>("site_id"),
                    source_system: row.get::<String, _>("source_system"),
                    lot_key: row.get::<String, _>("lot_key"),
                },
                lot_ref: row.get::<String, _>("lot_ref"),
                kind: LotKind::parse(&kind).unwrap_or(LotKind::Intermediate),
                // A lot registered before unified lot semantics carries no
                // material, which the kernel reports as a blocker.
                material_ref: row
                    .get::<Option<String>, _>("material_ref")
                    .unwrap_or_default(),
                material_version: row
                    .get::<Option<String>, _>("material_version")
                    .unwrap_or_default(),
                supplier_lot_ref: row.get::<Option<String>, _>("supplier_lot_ref"),
                expiry_at: row.get::<Option<DateTime<Utc>>, _>("expiry_at"),
            }
        })
        .collect())
}

async fn load_edges(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<Vec<Edge>> {
    let rows = sqlx::query(
        "SELECT from_site_id, from_source_system, from_lot_key,
                to_site_id, to_source_system, to_lot_key,
                edge_kind, quantity, unit, occurred_at
           FROM genealogy_edges
          WHERE tenant_id = $1
          ORDER BY occurred_at ASC, id ASC",
    )
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(rows
        .iter()
        .map(|row| {
            let kind = row.get::<String, _>("edge_kind");
            Edge {
                from: NodeKey {
                    site_id: row.get::<String, _>("from_site_id"),
                    source_system: row.get::<String, _>("from_source_system"),
                    lot_key: row.get::<String, _>("from_lot_key"),
                },
                to: NodeKey {
                    site_id: row.get::<String, _>("to_site_id"),
                    source_system: row.get::<String, _>("to_source_system"),
                    lot_key: row.get::<String, _>("to_lot_key"),
                },
                kind: EdgeKind::parse(&kind).unwrap_or(EdgeKind::Consumption),
                quantity: row.get::<f64, _>("quantity"),
                unit: row.get::<String, _>("unit"),
                occurred_at: row.get::<DateTime<Utc>, _>("occurred_at"),
            }
        })
        .collect())
}

#[derive(Debug, Deserialize, Default)]
pub struct TraceQuery {
    pub site_id: Option<String>,
    pub source_system: Option<String>,
    pub lot_key: Option<String>,
}

fn trace_query(query: &TraceQuery) -> ApiResult<NodeKey> {
    let required = |value: &Option<String>, name: &str| -> ApiResult<String> {
        let trimmed = value.clone().unwrap_or_default().trim().to_string();
        if trimmed.is_empty() {
            return Err(ApiError::validation(format!(
                "`{name}` is required and must be a query parameter"
            )));
        }
        Ok(trimmed)
    };
    Ok(NodeKey {
        site_id: required(&query.site_id, "site_id")?,
        source_system: required(&query.source_system, "source_system")?,
        lot_key: required(&query.lot_key, "lot_key")?,
    })
}

/// A genealogy timestamp must carry an explicit zone; a naive local time would
/// make every later comparison depend on the reader's machine.
fn timestamp(payload: &Value, name: &str, required: bool) -> ApiResult<Option<DateTime<Utc>>> {
    match field(payload, name) {
        None | Some(Value::Null) if !required => Ok(None),
        None | Some(Value::Null) => Err(ApiError::validation(format!("`{name}` is required"))),
        Some(value) => {
            let text = value.as_str().ok_or_else(|| {
                ApiError::validation(format!("`{name}` must be an RFC 3339 timestamp"))
            })?;
            parse_utc(text).map(Some).ok_or_else(|| {
                ApiError::unprocessable(
                    "GENEALOGY_TIMEZONE_REQUIRED",
                    format!("`{name}` must be an RFC 3339 timestamp with an explicit zone offset"),
                )
            })
        }
    }
}

async fn trace(
    state: &AppState,
    ctx: &ReqCtx,
    query: &TraceQuery,
    forward: bool,
) -> ApiResult<Response> {
    ctx.authorize(state, Action::Read, Some("GENEALOGY_LOT"), None)
        .await?;
    let root = trace_query(query)?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    if !lot_exists(&mut tx, ctx.tenant_id(), &root).await? {
        tx.rollback().await.ok();
        return Err(ApiError::not_found(
            "GENEALOGY_LOT_NOT_FOUND",
            "this lot is not registered at this plant in this source system in this tenant",
        )
        .with_details(json!({
            "site_id": root.site_id,
            "source_system": root.source_system,
            "lot_key": root.lot_key,
        })));
    }
    let lots = load_lots(&mut tx, ctx.tenant_id()).await?;
    let edges = load_edges(&mut tx, ctx.tenant_id()).await?;
    tx.commit().await?;

    let lot_refs: BTreeMap<NodeKey, String> = lots
        .iter()
        .map(|lot| (lot.key.clone(), lot.lot_ref.clone()))
        .collect();

    let result = if forward {
        trace_forward(&lots, &edges, &root)
    } else {
        trace_back(&lots, &edges, &root)
    };
    let direction = if forward { "FORWARD" } else { "BACKWARD" };

    Ok(json_response(
        StatusCode::OK,
        trace_json(&result, direction, &lot_refs),
    ))
}

// ------------------------------------------------------------------- writes

/// `POST /api/v1/genealogy/lots`
pub async fn register_lot(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(
        &state,
        Action::RecordSourceFact,
        Some("GENEALOGY_LOT"),
        None,
    )
    .await?;

    let site_id = req_str(&payload, "site_id")?;
    let source_system = req_str(&payload, "source_system")?;
    let lot_key = req_str(&payload, "lot_key")?;
    let lot_ref = req_str(&payload, "lot_ref")?;
    let kind_raw = req_str(&payload, "lot_kind")?;
    let lot_kind = LotKind::parse(&kind_raw).ok_or_else(|| {
        ApiError::unprocessable(
            "GENEALOGY_LOT_KIND_UNKNOWN",
            format!("`lot_kind` must be RAW, INTERMEDIATE or FINISHED, not {kind_raw}"),
        )
    })?;
    let material_ref = req_str(&payload, "material_ref")?;
    let material_version = req_str(&payload, "material_version")?;
    let supplier_lot_ref = opt_str(&payload, "supplier_lot_ref");
    let expiry_at = timestamp(&payload, "expiry_at", false)?;
    let is_dry_run = dry_run(&payload);

    assert_source_system_allowed(ctx.actor(), &source_system)
        .map_err(|denial| denial_error(&denial))?;

    let id = Uuid::new_v4();
    let rendered = json!({
        "id": id,
        "tenant_id": ctx.tenant_id(),
        "site_id": site_id,
        "source_system": source_system,
        "lot_key": lot_key,
        "lot_ref": lot_ref,
        "lot_kind": lot_kind.as_str(),
        "material_ref": material_ref,
        "material_version": material_version,
        "supplier_lot_ref": supplier_lot_ref,
        "expiry_at": expiry_at,
        "dry_run": is_dry_run,
    });

    if is_dry_run {
        return Ok(json_response(StatusCode::OK, rendered));
    }

    let key = NodeKey {
        site_id: site_id.clone(),
        source_system: source_system.clone(),
        lot_key: lot_key.clone(),
    };

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    if lot_exists(&mut tx, ctx.tenant_id(), &key).await? {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "GENEALOGY_LOT_EXISTS",
            "this lot is already registered under this plant, source system and lot key",
        )
        .with_details(json!({
            "site_id": site_id,
            "source_system": source_system,
            "lot_key": lot_key,
        })));
    }

    sqlx::query(
        "INSERT INTO genealogy_lots
            (id, tenant_id, site_id, source_system, lot_key, lot_ref, lot_kind,
             material_ref, material_version, supplier_lot_ref, expiry_at,
             recorded_by_actor_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(id)
    .bind(ctx.tenant_id())
    .bind(&site_id)
    .bind(&source_system)
    .bind(&lot_key)
    .bind(&lot_ref)
    .bind(lot_kind.as_str())
    .bind(&material_ref)
    .bind(&material_version)
    .bind(&supplier_lot_ref)
    .bind(expiry_at)
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "GENEALOGY_LOT_REGISTERED",
            "GENEALOGY",
            json!({
                "site_id": site_id,
                "source_system": source_system,
                "lot_key": lot_key,
                "lot_ref": lot_ref,
                "lot_kind": lot_kind.as_str(),
                "material_ref": material_ref,
                "material_version": material_version,
                "supplier_lot_ref": supplier_lot_ref,
                "expiry_at": expiry_at,
            }),
        )
        .object("GENEALOGY_LOT", id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `POST /api/v1/genealogy/edges`
pub async fn record_edge(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(
        &state,
        Action::RecordSourceFact,
        Some("GENEALOGY_EDGE"),
        None,
    )
    .await?;

    let from = NodeKey {
        site_id: req_str(&payload, "from_site_id")?,
        source_system: req_str(&payload, "from_source_system")?,
        lot_key: req_str(&payload, "from_lot_key")?,
    };
    let to = NodeKey {
        site_id: req_str(&payload, "to_site_id")?,
        source_system: req_str(&payload, "to_source_system")?,
        lot_key: req_str(&payload, "to_lot_key")?,
    };
    let kind_raw = req_str(&payload, "edge_kind")?;
    let edge_kind = EdgeKind::parse(&kind_raw).ok_or_else(|| {
        ApiError::unprocessable(
            "GENEALOGY_EDGE_KIND_UNKNOWN",
            format!("`edge_kind` must be CONSUMPTION, SPLIT or MIX, not {kind_raw}"),
        )
    })?;
    let quantity = field(&payload, "quantity")
        .and_then(Value::as_f64)
        .ok_or_else(|| ApiError::validation("`quantity` is required and must be a number"))?;
    if !quantity.is_finite() || quantity <= 0.0 {
        return Err(ApiError::unprocessable(
            "GENEALOGY_QUANTITY_INVALID",
            "`quantity` must be a positive finite number",
        ));
    }
    let unit = req_str(&payload, "unit")?;
    // An unknown unit is refused at write time rather than stored and silently
    // dropped from every later comparison.
    if convert_units(1.0, &unit, &unit).is_none() {
        return Err(ApiError::unprocessable(
            "GENEALOGY_UNIT_UNKNOWN",
            format!("`unit` {unit} is not a known mass or volume unit"),
        ));
    }
    let occurred_at =
        timestamp(&payload, "occurred_at", true)?.expect("a required timestamp is present");
    let source_system = req_str(&payload, "source_system")?;
    let is_dry_run = dry_run(&payload);

    assert_source_system_allowed(ctx.actor(), &source_system)
        .map_err(|denial| denial_error(&denial))?;

    let id = Uuid::new_v4();
    let rendered = json!({
        "id": id,
        "tenant_id": ctx.tenant_id(),
        "from": {
            "site_id": from.site_id,
            "source_system": from.source_system,
            "lot_key": from.lot_key,
        },
        "to": {
            "site_id": to.site_id,
            "source_system": to.source_system,
            "lot_key": to.lot_key,
        },
        "edge_kind": edge_kind.as_str(),
        "quantity": quantity,
        "unit": unit,
        "occurred_at": occurred_at,
        "source_system": source_system,
        "dry_run": is_dry_run,
    });

    if is_dry_run {
        return Ok(json_response(StatusCode::OK, rendered));
    }

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    // A lot that was never registered can never be charged into anything.
    for key in [&from, &to] {
        if !lot_exists(&mut tx, ctx.tenant_id(), key).await? {
            tx.rollback().await.ok();
            return Err(ApiError::unprocessable(
                "GENEALOGY_LOT_NOT_REGISTERED",
                "an edge may only connect lots that are registered under their own plant, source system and lot key",
            )
            .with_details(json!({
                "site_id": key.site_id,
                "source_system": key.source_system,
                "lot_key": key.lot_key,
            })));
        }
    }

    sqlx::query(
        "INSERT INTO genealogy_edges
            (id, tenant_id, from_site_id, from_source_system, from_lot_key,
             to_site_id, to_source_system, to_lot_key,
             edge_kind, quantity, unit, occurred_at, source_system, recorded_by_actor_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)",
    )
    .bind(id)
    .bind(ctx.tenant_id())
    .bind(&from.site_id)
    .bind(&from.source_system)
    .bind(&from.lot_key)
    .bind(&to.site_id)
    .bind(&to.source_system)
    .bind(&to.lot_key)
    .bind(edge_kind.as_str())
    .bind(quantity)
    .bind(&unit)
    .bind(occurred_at)
    .bind(&source_system)
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "GENEALOGY_EDGE_RECORDED",
            "GENEALOGY",
            json!({
                "from": {
                    "site_id": from.site_id,
                    "source_system": from.source_system,
                    "lot_key": from.lot_key,
                },
                "to": {
                    "site_id": to.site_id,
                    "source_system": to.source_system,
                    "lot_key": to.lot_key,
                },
                "edge_kind": edge_kind.as_str(),
                // The canonical form rejects floats, so the exact decimal is
                // recorded as text together with its unit.
                "quantity": quantity.to_string(),
                "unit": unit,
                "occurred_at": occurred_at,
                "source_system": source_system,
            }),
        )
        .object("GENEALOGY_EDGE", id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

// -------------------------------------------------------------------- traces

/// `GET /api/v1/genealogy/trace-back?site_id=..&source_system=..&lot_key=..`
pub async fn trace_back_endpoint(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<TraceQuery>,
) -> ApiResult<Response> {
    trace(&state, &ctx, &query, false).await
}

/// `GET /api/v1/genealogy/trace-forward?site_id=..&source_system=..&lot_key=..`
pub async fn trace_forward_endpoint(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<TraceQuery>,
) -> ApiResult<Response> {
    trace(&state, &ctx, &query, true).await
}
