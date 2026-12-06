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
use qms_kernel::canonical::digest_value;
use qms_kernel::citation::{
    validate_citations, Citation, CitationError, CitationIndex, RefType, ResolvableRef,
};
use qms_kernel::fsm::{check_transition, EventState, TransitionContext};
use qms_kernel::gate::{authorize, Action, Actor, Denial, Gate, IdentityKind};
use qms_kernel::idempotency::fingerprint;
use qms_kernel::recall::{check_balance, Explanation, LotAllocation, QuantityCategory};
use qms_kernel::signature::{Signature, SigningMeaning, SIGNER_KIND_HUMAN};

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
    let total = checks.len();

    let golden = golden_loop(
        &state,
        &ctx,
        intact.valid && !detected.valid && detected.broken_at_seq == Some(1),
        passed,
        total,
    )
    .await?;
    let golden_passed = golden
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
            "total": total,
            "golden_loop": golden,
            "golden_loop_passed": golden_passed,
            "golden_loop_total": golden.len(),
            "golden_loop_note": GOLDEN_LOOP_NOTE,
            "substitutes_for_customer_acceptance": false,
            "limitation": AUDIT_LIMITATION_NOTE,
        }),
    ))
}

/// Final plan section 5: the technical golden closed loop may never be
/// presented as the customer's real-data acceptance.
pub const GOLDEN_LOOP_NOTE: &str = "The golden loop A-F is technical test evidence only. It does \
not substitute for the five real-data acceptance gates of plan section 9, which need the \
customer's own batches, environment, samples, owners and sign-off.";

fn golden_step(
    step: &str,
    name: &str,
    self_test: &str,
    self_test_passed: bool,
    measurements: Value,
    passed: bool,
) -> Value {
    json!({
        "step": step,
        "name": name,
        "self_test": self_test,
        "self_test_passed": self_test_passed,
        "measurements": measurements,
        "result": if passed { "PASS" } else { "FAIL" },
    })
}

fn probe_actor(tenant: Uuid, kind: IdentityKind, max_gate: Gate) -> Actor {
    Actor {
        id: Uuid::nil(),
        tenant_id: tenant,
        kind,
        display_name: "auto-oq-probe".to_string(),
        roles: Vec::new(),
        max_gate,
        allowed_source_systems: Vec::new(),
    }
}

/// A: an agent draft is refused without resolvable, applicable citations.
fn citation_self_test(tenant: Uuid) -> bool {
    let effective_id = Uuid::new_v4();
    let superseded_id = Uuid::new_v4();
    let index = CitationIndex::new(vec![
        ResolvableRef {
            ref_type: RefType::ControlledDocument,
            ref_id: effective_id,
            version: "1.0".to_string(),
            applicable: true,
            applicable_from: None,
            applicable_until: None,
            tenant_id: tenant,
        },
        ResolvableRef {
            ref_type: RefType::ControlledDocument,
            ref_id: superseded_id,
            version: "0.9".to_string(),
            applicable: false,
            applicable_from: None,
            applicable_until: None,
            tenant_id: tenant,
        },
    ]);
    let as_of = Utc::now();
    let cite = |ref_id: Uuid, version: &str| Citation {
        ref_type: RefType::ControlledDocument,
        ref_id,
        version: version.to_string(),
        quote: None,
    };

    matches!(
        validate_citations(tenant, &[], &index, as_of),
        Err(CitationError::NoCitations)
    ) && matches!(
        validate_citations(tenant, &[cite(Uuid::new_v4(), "1.0")], &index, as_of),
        Err(CitationError::NotFound { .. })
    ) && matches!(
        validate_citations(tenant, &[cite(superseded_id, "0.9")], &index, as_of),
        Err(CitationError::VersionNotApplicable { .. })
    ) && validate_citations(tenant, &[cite(effective_id, "1.0")], &index, as_of).is_ok()
}

/// B: the fingerprint binds method, path and body bytes.
fn idempotency_self_test() -> bool {
    let first = fingerprint("POST", "/api/v1/source-records", br#"{"a":1}"#);
    let replay = fingerprint("POST", "/api/v1/source-records", br#"{"a":1}"#);
    let other_body = fingerprint("POST", "/api/v1/source-records", br#"{"a":2}"#);
    let other_path = fingerprint("POST", "/api/v1/events", br#"{"a":1}"#);
    first == replay && first != other_body && first != other_path && first.len() == 64
}

/// C: an agent may never sign, and a G2 human may not sign either.
fn g3_self_test(tenant: Uuid) -> bool {
    let agent = authorize(
        &probe_actor(tenant, IdentityKind::Agent, Gate::G1),
        Action::Sign,
    );
    let human_g2 = authorize(
        &probe_actor(tenant, IdentityKind::Human, Gate::G2),
        Action::Sign,
    );
    let human_g3 = authorize(
        &probe_actor(tenant, IdentityKind::Human, Gate::G3),
        Action::Sign,
    );

    matches!(agent, Err(Denial::AgentHighRiskRejected { .. }))
        && matches!(human_g2, Err(Denial::InsufficientGate { .. }))
        && human_g3 == Ok(Gate::G3)
        && agent
            .as_ref()
            .err()
            .is_some_and(Denial::requires_security_audit)
}

/// D: a signature is human only and binds the digest of the record version.
fn signature_self_test() -> Result<bool, ApiError> {
    let first = digest_value(&json!({"version": 1, "status": "OPEN"}))
        .map_err(|error| ApiError::internal(format!("digest probe: {error}")))?;
    let second = digest_value(&json!({"version": 2, "status": "OPEN"}))
        .map_err(|error| ApiError::internal(format!("digest probe: {error}")))?;
    let signature = Signature::human(Uuid::nil(), SigningMeaning::Approval, 2, second.clone());
    Ok(signature.signer_kind == SIGNER_KIND_HUMAN
        && signature.object_version == 2
        && signature.record_digest == second
        && first != second)
}

/// The six steps of the technical golden closed loop, each with a
/// deterministic self test and live measurements from the acting tenant.
async fn golden_loop(
    state: &AppState,
    ctx: &ReqCtx,
    tampered_probe_detected: bool,
    checks_passed: usize,
    checks_total: usize,
) -> ApiResult<Vec<Value>> {
    let tenant = ctx.tenant_id();

    let mut tx = begin_tenant(state.pool(), tenant).await?;

    let drafts: (i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint,
                count(*) FILTER (WHERE CASE
                    WHEN jsonb_typeof(citations) = 'array' THEN jsonb_array_length(citations) = 0
                    ELSE true END)::bigint
           FROM quality_events
          WHERE tenant_id = $1 AND origin = 'AI_DRAFTED'",
    )
    .bind(tenant)
    .fetch_one(&mut *tx)
    .await?;

    let keys: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint,
                count(*) FILTER (WHERE response_status IS NULL)::bigint,
                count(*) FILTER (WHERE length(fingerprint) <> 64)::bigint
           FROM idempotency_keys
          WHERE tenant_id = $1",
    )
    .bind(tenant)
    .fetch_one(&mut *tx)
    .await?;

    let agent_g3_rejections: i64 = sqlx::query_scalar(
        "SELECT count(*)::bigint FROM audit_records
          WHERE tenant_id = $1 AND action = 'SECURITY_AGENT_G3_REJECTED'",
    )
    .bind(tenant)
    .fetch_one(&mut *tx)
    .await?;

    let signatures: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT count(*)::bigint,
                count(*) FILTER (WHERE s.signer_kind <> 'HUMAN')::bigint,
                count(*) FILTER (WHERE s.record_digest = '')::bigint,
                count(*) FILTER (WHERE a.id IS NULL)::bigint
           FROM signatures s
           LEFT JOIN audit_records a
             ON a.id = s.audit_record_id AND a.tenant_id = s.tenant_id
          WHERE s.tenant_id = $1",
    )
    .bind(tenant)
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;

    let citation_ok = citation_self_test(tenant);
    let step_a = golden_step(
        "A",
        "引用拒收 citation rejection",
        "an agent draft without citations, with an unresolvable citation and with a non-applicable \
version is refused; only a resolvable applicable citation is accepted",
        citation_ok,
        json!({
            "ai_drafted_events": drafts.0,
            "uncited_ai_drafts": drafts.1,
        }),
        citation_ok && drafts.1 == 0,
    );

    let idempotency_ok = idempotency_self_test();
    let step_b = golden_step(
        "B",
        "幂等 idempotency",
        "the same method, path and body produce the same fingerprint; a different body or path \
produces a different one",
        idempotency_ok,
        json!({
            "idempotency_keys": keys.0,
            "unsettled_keys": keys.1,
            "malformed_fingerprints": keys.2,
        }),
        idempotency_ok && keys.1 == 0 && keys.2 == 0,
    );

    let g3_ok = g3_self_test(tenant);
    let step_c = golden_step(
        "C",
        "G3拒绝 G3 refusal",
        "an agent signing is refused and security audited, a G2 human signing is refused, a G3 \
human signing is permitted",
        g3_ok,
        json!({ "agent_g3_rejections": agent_g3_rejections }),
        g3_ok,
    );

    let signature_ok = signature_self_test()?;
    let step_d = golden_step(
        "D",
        "人签事务 human signature transaction",
        "a signature is human only and binds the digest of the record version it signs",
        signature_ok,
        json!({
            "signatures": signatures.0,
            "non_human_signatures": signatures.1,
            "unbound_signatures": signatures.2,
            "orphan_signatures": signatures.3,
        }),
        signature_ok && signatures.1 == 0 && signatures.2 == 0 && signatures.3 == 0,
    );

    let step_e = golden_step(
        "E",
        "篡改检出 tamper detection",
        "an intact probe chain verifies and a tampered probe chain is detected at the edited \
record",
        tampered_probe_detected,
        json!({ "tampered_probe_detected": tampered_probe_detected }),
        tampered_probe_detected,
    );

    let step_f = golden_step(
        "F",
        "自动测试报告 automated test report",
        "this report states its own evidence and its limitations",
        true,
        json!({
            "checks_passed": checks_passed as i64,
            "checks_total": checks_total as i64,
        }),
        checks_passed == checks_total,
    );

    Ok(vec![step_a, step_b, step_c, step_d, step_e, step_f])
}
