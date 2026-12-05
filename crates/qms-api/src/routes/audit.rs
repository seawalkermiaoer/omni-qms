//! Audit export, SM3 chain verification and Auto-OQ evidence.
//!
//! The chain detects unsynchronized changes to already recorded entries. It is
//! not proof of source truth and it does not resist a privileged whole-chain
//! rewrite without an external anchor; every verification response says so.

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{begin_tenant, load_chain};
use crate::error::{ApiError, ApiResult};
use crate::routes::{json_response, LimitQuery, ReqCtx};
use crate::state::AppState;
use qms_kernel::audit::{genesis_hash, verify_chain, AuditRecord, AUDIT_LIMITATION_NOTE};
use qms_kernel::fsm::{check_transition, EventState, TransitionContext};
use qms_kernel::gate::{Actor, Gate, IdentityKind};
use qms_kernel::recall::{check_balance, Explanation, LotAllocation, QuantityCategory};

fn audit_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "seq": row.get::<i64, _>("seq"),
        "occurred_at": row.get::<DateTime<Utc>, _>("occurred_at"),
        "actor_kind": row.get::<String, _>("actor_kind"),
        "actor_id": row.get::<Uuid, _>("actor_id"),
        "action": row.get::<String, _>("action"),
        "category": row.get::<String, _>("category"),
        "object_type": row.get::<Option<String>, _>("object_type"),
        "object_id": row.get::<Option<Uuid>, _>("object_id"),
        "request_id": row.get::<Option<Uuid>, _>("request_id"),
        "correlation_id": row.get::<Option<Uuid>, _>("correlation_id"),
        "payload": row.get::<Value, _>("payload"),
        "prev_hash": row.get::<String, _>("prev_hash"),
        "record_hash": row.get::<String, _>("record_hash"),
    })
}

/// `GET /api/v1/audit?limit=N`
pub async fn list_audit(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Response> {
    let limit = query.resolved(200, 5000);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT id, tenant_id, seq, occurred_at, actor_kind, actor_id, action, category,
                object_type, object_id, request_id, correlation_id, payload, prev_hash, record_hash
           FROM audit_records
          WHERE tenant_id = $1
          ORDER BY seq DESC
          LIMIT $2",
    )
    .bind(ctx.tenant_id())
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let items: Vec<Value> = rows.iter().map(audit_json).collect();
    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

/// `GET /api/v1/audit/verify`
pub async fn verify_audit(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let records = load_chain(&mut tx, ctx.tenant_id()).await?;
    tx.commit().await?;

    let verification = verify_chain(ctx.tenant_id(), &records);

    Ok(json_response(
        StatusCode::OK,
        json!({
            "valid": verification.valid,
            "checked": verification.checked,
            "broken_at_seq": verification.broken_at_seq,
            "reason": verification.reason,
            "limitation": AUDIT_LIMITATION_NOTE,
            "tenant_id": ctx.tenant_id(),
        }),
    ))
}

fn check(id: &str, passed: bool, detail: String) -> Value {
    json!({
        "id": id,
        "result": if passed { "PASS" } else { "FAIL" },
        "detail": detail,
    })
}

/// `GET /api/v1/auto-oq/run`
///
/// Runs deterministic self-checks and reports their evidence. It is not a
/// certification.
pub async fn auto_oq(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    let mut checks: Vec<Value> = Vec::new();

    // 1. The state machine is deterministic.
    let actor = Actor {
        id: Uuid::nil(),
        tenant_id: ctx.tenant_id(),
        kind: IdentityKind::Human,
        display_name: "auto-oq".to_string(),
        roles: vec!["QA_MANAGER".to_string()],
        max_gate: Gate::G3,
        allowed_source_systems: Vec::new(),
    };
    let context = TransitionContext::default();
    let first = check_transition(
        &actor,
        EventState::Open,
        EventState::Investigation,
        &context,
    );
    let second = check_transition(
        &actor,
        EventState::Open,
        EventState::Investigation,
        &context,
    );
    checks.push(check(
        "KERNEL_FSM_DETERMINISM",
        first == second && first.is_ok(),
        "identical inputs produced identical transition outcomes".to_string(),
    ));

    // 2. The audit chain detects a tampered record.
    let probe_tenant = Uuid::new_v4();
    let genesis = genesis_hash(probe_tenant);
    let base = AuditRecord::new(
        probe_tenant,
        1,
        Utc::now(),
        "SYSTEM".to_string(),
        Uuid::nil(),
        "AUTO_OQ_PROBE".to_string(),
        "SELF_TEST".to_string(),
        None,
        None,
        None,
        None,
        json!({"probe": true}),
        genesis,
    )
    .map_err(|error| ApiError::internal(format!("probe record: {error}")))?;
    let second_record = AuditRecord::new(
        probe_tenant,
        2,
        Utc::now(),
        "SYSTEM".to_string(),
        Uuid::nil(),
        "AUTO_OQ_PROBE".to_string(),
        "SELF_TEST".to_string(),
        None,
        None,
        None,
        None,
        json!({"probe": true}),
        base.record_hash.clone(),
    )
    .map_err(|error| ApiError::internal(format!("probe record: {error}")))?;

    let intact = verify_chain(probe_tenant, &[base.clone(), second_record.clone()]);
    let mut tampered = base.clone();
    tampered.payload = json!({"probe": false});
    let detected = verify_chain(probe_tenant, &[tampered, second_record]);
    checks.push(check(
        "KERNEL_AUDIT_CHAIN_SELF_TEST",
        intact.valid && !detected.valid && detected.broken_at_seq == Some(1),
        "an intact probe chain verifies and a tampered probe chain is detected".to_string(),
    ));

    // 3. The recall balance formula holds.
    let allocations = vec![
        LotAllocation {
            lot_ref: "LOT-A".to_string(),
            quantity: 100,
            unit: "kg".to_string(),
            category: QuantityCategory::InventoryHeld,
        },
        LotAllocation {
            lot_ref: "LOT-B".to_string(),
            quantity: 100,
            unit: "kg".to_string(),
            category: QuantityCategory::Unrecovered,
        },
    ];
    let balanced = check_balance(200, "kg", &allocations, &[]);
    let unbalanced = check_balance(
        260,
        "kg",
        &allocations,
        &[Explanation {
            difference: 0,
            reason: "probe".to_string(),
            named_owner: "probe".to_string(),
        }],
    );
    checks.push(check(
        "KERNEL_RECALL_BALANCE_FORMULA",
        balanced.is_ok()
            && balanced.as_ref().map(|value| value.difference) == Ok(0)
            && unbalanced.is_err(),
        "affected = sum of mutually exclusive categories; an unexplained difference is refused"
            .to_string(),
    ));

    // 4. Row level security is actually enabled in the database.
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rls_tables: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint
           FROM pg_class c
           JOIN pg_namespace n ON n.oid = c.relnamespace
          WHERE n.nspname = 'public' AND c.relkind = 'r' AND c.relrowsecurity",
    )
    .fetch_one(&mut *tx)
    .await?;
    let policies: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint
           FROM pg_policy p
           JOIN pg_class c ON c.oid = p.polrelid
           JOIN pg_namespace n ON n.oid = c.relnamespace
          WHERE n.nspname = 'public'",
    )
    .fetch_one(&mut *tx)
    .await?;
    checks.push(check(
        "DATABASE_RLS_POLICIES_PRESENT",
        rls_tables >= 20 && policies >= 20,
        format!("{rls_tables} public tables have row level security and {policies} policies exist"),
    ));

    // 5. The acting tenant's own chain verifies.
    let records = load_chain(&mut tx, ctx.tenant_id()).await?;
    tx.commit().await?;
    let verification = verify_chain(ctx.tenant_id(), &records);
    checks.push(check(
        "TENANT_AUDIT_CHAIN_VERIFIED",
        verification.valid,
        format!(
            "verified {} audit records for this tenant",
            verification.checked
        ),
    ));

    let passed = checks
        .iter()
        .filter(|item| item["result"] == "PASS")
        .count();

    Ok(json_response(
        StatusCode::OK,
        json!({
            "disclaimer": "This Auto-OQ report is automated test evidence only. It is not a \
        certification, not a validation, and not a regulatory attestation. Every check reports the \
        evidence it produced; a human remains accountable for the qualification decision.",
            "generated_at": Utc::now(),
            "tenant_id": ctx.tenant_id(),
            "checks": checks,
            "passed": passed,
            "total": checks.len(),
            "limitation": AUDIT_LIMITATION_NOTE,
        }),
    ))
}
