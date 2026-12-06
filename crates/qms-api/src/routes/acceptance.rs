//! Final plan section 9: the five real-data acceptance gates.
//!
//! Every gate round records version, environment, sample, expected and actual
//! result, defects and the responsible owner. The verdict is always recomputed
//! from the stored record, so a failure can never be silently marked green; a
//! gate that failed once may only close in a strictly later round; a high-risk
//! gap may never be waived; the go-live sign-off needs all seven approvals that
//! technical evidence can never substitute; and production release stays
//! refused until all five gates are closed.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::postgres::PgRow;
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    dry_run, json_response, opt_i64, parse_body, req_i64, req_list, req_str, AuthorizeExt, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::acceptance::{
    claim_improvement, evaluate_gate, waive_defect, BaselineMetric, Defect, DefectSeverity,
    Evidence, GateBlocker, GateId, GateRecord, GateVerdict, SignOffItem, WaiverError,
};
use qms_kernel::gate::Action;

const GATE_OBJECT: &str = "ACCEPTANCE_GATE";
const ROUND_OBJECT: &str = "ACCEPTANCE_ROUND";
const DEFECT_OBJECT: &str = "ACCEPTANCE_DEFECT";
const SIGNOFF_OBJECT: &str = "ACCEPTANCE_SIGNOFF";
const BASELINE_OBJECT: &str = "ACCEPTANCE_BASELINE";

fn parse_gate(raw: &str) -> ApiResult<GateId> {
    GateId::parse(raw.trim()).ok_or_else(|| {
        ApiError::unprocessable(
            "ACCEPTANCE_GATE_UNKNOWN",
            format!(
                "`{raw}` is not one of the five acceptance gates: {}",
                GateId::all()
                    .iter()
                    .map(|gate| gate.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        )
    })
}

fn blocker_json(blocker: &GateBlocker) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("code".to_string(), json!(blocker.code()));
    match blocker {
        GateBlocker::VersionMissing
        | GateBlocker::EnvironmentMissing
        | GateBlocker::SampleMissing
        | GateBlocker::OwnerMissing
        | GateBlocker::NoEvidence => {}
        GateBlocker::ExpectedMissing { item }
        | GateBlocker::ActualMissing { item }
        | GateBlocker::DifferenceUnexplained { item } => {
            map.insert("item".to_string(), json!(item));
        }
        GateBlocker::DefectOpen { id } | GateBlocker::HighRiskDefectOpen { id } => {
            map.insert("defect_ref".to_string(), json!(id));
        }
        GateBlocker::SignOffMissing { item } => {
            map.insert("item".to_string(), json!(item.as_str()));
        }
        GateBlocker::ReVerificationRequired { failed_round } => {
            map.insert("failed_round".to_string(), json!(failed_round));
        }
    }
    Value::Object(map)
}

fn verdict_json(verdict: &GateVerdict) -> Value {
    json!({
        "gate": verdict.gate.as_str(),
        "gate_number": verdict.gate.number(),
        "round": verdict.round,
        "passed": verdict.passed,
        "blockers": verdict.blockers.iter().map(blocker_json).collect::<Vec<_>>(),
    })
}

fn evidence_from_value(value: Value) -> ApiResult<Vec<Evidence>> {
    serde_json::from_value(value).map_err(|error| {
        ApiError::internal(format!(
            "stored acceptance evidence is not readable: {error}"
        ))
    })
}

struct RoundRow {
    id: Uuid,
    gate: String,
    round_no: i64,
    version_text: String,
    environment: String,
    sample_ref: String,
    owner_name: String,
    evidence: Value,
    passed: bool,
    verdict: Value,
    recorded_by_actor_id: Uuid,
    created_at: DateTime<Utc>,
}

fn round_from_row(row: &PgRow) -> RoundRow {
    RoundRow {
        id: row.get("id"),
        gate: row.get("gate"),
        round_no: row.get("round_no"),
        version_text: row.get("version_text"),
        environment: row.get("environment"),
        sample_ref: row.get("sample_ref"),
        owner_name: row.get("owner_name"),
        evidence: row.get("evidence"),
        passed: row.get("passed"),
        verdict: row.get("verdict"),
        recorded_by_actor_id: row.get("recorded_by_actor_id"),
        created_at: row.get("created_at"),
    }
}

fn round_json(round: &RoundRow) -> Value {
    json!({
        "id": round.id,
        "gate": round.gate,
        "gate_number": GateId::parse(&round.gate).map(GateId::number),
        "round": round.round_no,
        "version": round.version_text,
        "environment": round.environment,
        "sample": round.sample_ref,
        "owner": round.owner_name,
        "evidence": round.evidence,
        "passed": round.passed,
        "blockers": round.verdict["blockers"].clone(),
        "recorded_by_actor_id": round.recorded_by_actor_id,
        "created_at": round.created_at,
    })
}

struct DefectRow {
    id: Uuid,
    gate: String,
    defect_ref: String,
    severity: String,
    description: String,
    owner_name: String,
    resolved_at: Option<DateTime<Utc>>,
    resolved_by_actor_id: Option<Uuid>,
    waived_at: Option<DateTime<Utc>>,
    waiver_reason: Option<String>,
    waiver_approver: Option<String>,
    created_at: DateTime<Utc>,
}

fn defect_from_row(row: &PgRow) -> DefectRow {
    DefectRow {
        id: row.get("id"),
        gate: row.get("gate"),
        defect_ref: row.get("defect_ref"),
        severity: row.get("severity"),
        description: row.get("description"),
        owner_name: row.get("owner_name"),
        resolved_at: row.get("resolved_at"),
        resolved_by_actor_id: row.get("resolved_by_actor_id"),
        waived_at: row.get("waived_at"),
        waiver_reason: row.get("waiver_reason"),
        waiver_approver: row.get("waiver_approver"),
        created_at: row.get("created_at"),
    }
}

fn defect_json(defect: &DefectRow) -> Value {
    json!({
        "id": defect.id,
        "gate": defect.gate,
        "defect_ref": defect.defect_ref,
        "severity": defect.severity,
        "description": defect.description,
        "owner": defect.owner_name,
        "resolved": defect.resolved_at.is_some(),
        "resolved_at": defect.resolved_at,
        "resolved_by_actor_id": defect.resolved_by_actor_id,
        "waived": defect.waived_at.is_some(),
        "waived_at": defect.waived_at,
        "waiver_reason": defect.waiver_reason,
        "waiver_approver": defect.waiver_approver,
        "created_at": defect.created_at,
    })
}

fn kernel_defect(defect: &DefectRow) -> ApiResult<Defect> {
    let severity = DefectSeverity::parse(&defect.severity).ok_or_else(|| {
        ApiError::internal(format!(
            "stored acceptance defect severity `{}` is not readable",
            defect.severity
        ))
    })?;
    Ok(Defect {
        id: defect.defect_ref.clone(),
        severity,
        description: defect.description.clone(),
        owner: defect.owner_name.clone(),
        resolved: defect.resolved_at.is_some(),
        waived: defect.waived_at.is_some(),
    })
}

async fn load_defects(tx: &mut Tx, tenant_id: Uuid, gate: GateId) -> ApiResult<Vec<DefectRow>> {
    let rows = sqlx::query(
        "SELECT * FROM acceptance_defects
          WHERE tenant_id = $1 AND gate = $2
          ORDER BY defect_ref ASC",
    )
    .bind(tenant_id)
    .bind(gate.as_str())
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(defect_from_row).collect())
}

async fn load_defect(
    tx: &mut Tx,
    tenant_id: Uuid,
    gate: GateId,
    defect_ref: &str,
) -> ApiResult<Option<DefectRow>> {
    let row = sqlx::query(
        "SELECT * FROM acceptance_defects
          WHERE tenant_id = $1 AND gate = $2 AND defect_ref = $3",
    )
    .bind(tenant_id)
    .bind(gate.as_str())
    .bind(defect_ref)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.as_ref().map(defect_from_row))
}

async fn load_sign_offs(tx: &mut Tx, tenant_id: Uuid, gate: GateId) -> ApiResult<Vec<SignOffItem>> {
    let rows = sqlx::query(
        "SELECT item FROM acceptance_sign_offs
          WHERE tenant_id = $1 AND gate = $2
          ORDER BY item ASC",
    )
    .bind(tenant_id)
    .bind(gate.as_str())
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows
        .iter()
        .filter_map(|row| SignOffItem::parse(row.get::<String, _>("item").as_str()))
        .collect())
}

async fn latest_round(tx: &mut Tx, tenant_id: Uuid, gate: GateId) -> ApiResult<Option<RoundRow>> {
    let row = sqlx::query(
        "SELECT * FROM acceptance_rounds
          WHERE tenant_id = $1 AND gate = $2
          ORDER BY round_no DESC LIMIT 1",
    )
    .bind(tenant_id)
    .bind(gate.as_str())
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.as_ref().map(round_from_row))
}

async fn list_rounds(tx: &mut Tx, tenant_id: Uuid, gate: GateId) -> ApiResult<Vec<RoundRow>> {
    let rows = sqlx::query(
        "SELECT * FROM acceptance_rounds
          WHERE tenant_id = $1 AND gate = $2
          ORDER BY round_no ASC",
    )
    .bind(tenant_id)
    .bind(gate.as_str())
    .fetch_all(&mut **tx)
    .await?;
    Ok(rows.iter().map(round_from_row).collect())
}

async fn last_failed_round(tx: &mut Tx, tenant_id: Uuid, gate: GateId) -> ApiResult<Option<i64>> {
    let row = sqlx::query(
        "SELECT max(round_no) AS failed_round FROM acceptance_rounds
          WHERE tenant_id = $1 AND gate = $2 AND passed = false",
    )
    .bind(tenant_id)
    .bind(gate.as_str())
    .fetch_one(&mut **tx)
    .await?;
    Ok(row.get::<Option<i64>, _>("failed_round"))
}

async fn load_closure(
    tx: &mut Tx,
    tenant_id: Uuid,
    gate: GateId,
) -> ApiResult<Option<(i64, Uuid, DateTime<Utc>)>> {
    let row = sqlx::query(
        "SELECT round_no, closed_by_actor_id, closed_at FROM acceptance_gate_closures
          WHERE tenant_id = $1 AND gate = $2",
    )
    .bind(tenant_id)
    .bind(gate.as_str())
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.map(|row| {
        (
            row.get::<i64, _>("round_no"),
            row.get::<Uuid, _>("closed_by_actor_id"),
            row.get::<DateTime<Utc>, _>("closed_at"),
        )
    }))
}

/// The live state of one gate: the latest round, the defects as they stand now,
/// the recorded approvals and the verdict recomputed from all of it.
struct GateState {
    latest: Option<RoundRow>,
    defects: Vec<DefectRow>,
    sign_off: Vec<SignOffItem>,
    last_failed_round: Option<i64>,
    verdict: GateVerdict,
}

async fn gate_state(tx: &mut Tx, tenant_id: Uuid, gate: GateId) -> ApiResult<GateState> {
    let latest = latest_round(tx, tenant_id, gate).await?;
    let defects = load_defects(tx, tenant_id, gate).await?;
    let sign_off = load_sign_offs(tx, tenant_id, gate).await?;
    let last_failed_round = last_failed_round(tx, tenant_id, gate).await?;
    let kernel_defects = defects
        .iter()
        .map(kernel_defect)
        .collect::<ApiResult<Vec<_>>>()?;

    let record = match &latest {
        Some(round) => GateRecord {
            gate,
            version: round.version_text.clone(),
            environment: round.environment.clone(),
            sample: round.sample_ref.clone(),
            owner: round.owner_name.clone(),
            round: round.round_no,
            evidence: evidence_from_value(round.evidence.clone())?,
            defects: kernel_defects,
            sign_off: sign_off.clone(),
        },
        None => GateRecord {
            gate,
            version: String::new(),
            environment: String::new(),
            sample: String::new(),
            owner: String::new(),
            round: 0,
            evidence: Vec::new(),
            defects: kernel_defects,
            sign_off: sign_off.clone(),
        },
    };
    let verdict = evaluate_gate(&record, last_failed_round);

    Ok(GateState {
        latest,
        defects,
        sign_off,
        last_failed_round,
        verdict,
    })
}

fn required_sign_off_json(gate: GateId) -> Vec<&'static str> {
    gate.required_sign_off()
        .iter()
        .map(|item| item.as_str())
        .collect()
}

fn sign_off_json(items: &[SignOffItem]) -> Vec<&'static str> {
    items.iter().map(|item| item.as_str()).collect()
}

fn closure_json(closure: Option<(i64, Uuid, DateTime<Utc>)>) -> (Value, Value, Value, Value) {
    match closure {
        Some((round_no, actor_id, at)) => {
            (json!(true), json!(round_no), json!(actor_id), json!(at))
        }
        None => (json!(false), Value::Null, Value::Null, Value::Null),
    }
}

/// `POST /api/v1/acceptance/rounds`
pub async fn record_round(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(&state, Action::WriteRecord, Some(GATE_OBJECT), None)
        .await?;

    let gate = parse_gate(&req_str(&payload, "gate")?)?;
    let round_no = req_i64(&payload, "round")?;
    if round_no < 1 {
        return Err(ApiError::unprocessable(
            "ACCEPTANCE_ROUND_INVALID",
            "`round` must be at least 1",
        ));
    }
    let version = req_str(&payload, "version")?;
    let environment = req_str(&payload, "environment")?;
    let sample = req_str(&payload, "sample")?;
    let owner = req_str(&payload, "owner")?;
    let evidence = req_list::<Evidence>(&payload, "evidence")?;
    // A reported gap is always open and never waived, whatever the caller sent.
    let reported = req_list::<Defect>(&payload, "defects")?
        .into_iter()
        .map(|defect| Defect {
            resolved: false,
            waived: false,
            ..defect
        })
        .collect::<Vec<_>>();

    let mut seen = std::collections::BTreeSet::new();
    for defect in &reported {
        if defect.id.trim().is_empty() {
            return Err(ApiError::unprocessable(
                "ACCEPTANCE_DEFECT_REF_INVALID",
                "a defect reference must not be empty",
            ));
        }
        if !seen.insert(defect.id.clone()) {
            return Err(ApiError::unprocessable(
                "ACCEPTANCE_DEFECT_DUPLICATE",
                format!("defect `{}` is reported twice in one round", defect.id),
            ));
        }
    }
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let existing = sqlx::query(
        "SELECT 1 FROM acceptance_rounds
          WHERE tenant_id = $1 AND gate = $2 AND round_no = $3",
    )
    .bind(ctx.tenant_id())
    .bind(gate.as_str())
    .bind(round_no)
    .fetch_optional(&mut *tx)
    .await?;
    if existing.is_some() {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "ACCEPTANCE_ROUND_EXISTS",
            "this round is already recorded for this gate",
        ));
    }

    // A gap that a later round reports again is reopened, together with any
    // waiver it carried: a re-verification that still finds it has not fixed it.
    for defect in &reported {
        sqlx::query(
            "INSERT INTO acceptance_defects
                (id, tenant_id, gate, defect_ref, severity, description, owner_name,
                 created_by_actor_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (tenant_id, gate, defect_ref) DO UPDATE
                SET severity = EXCLUDED.severity,
                    description = EXCLUDED.description,
                    owner_name = EXCLUDED.owner_name,
                    resolved_at = NULL,
                    resolved_by_actor_id = NULL,
                    waived_at = NULL,
                    waiver_reason = NULL,
                    waiver_approver = NULL",
        )
        .bind(Uuid::new_v4())
        .bind(ctx.tenant_id())
        .bind(gate.as_str())
        .bind(&defect.id)
        .bind(defect.severity.as_str())
        .bind(&defect.description)
        .bind(&defect.owner)
        .bind(ctx.actor_id())
        .execute(&mut *tx)
        .await?;
    }

    let defects = load_defects(&mut tx, ctx.tenant_id(), gate).await?;
    let sign_off = load_sign_offs(&mut tx, ctx.tenant_id(), gate).await?;
    let failed_round = last_failed_round(&mut tx, ctx.tenant_id(), gate).await?;
    let kernel_defects = defects
        .iter()
        .map(kernel_defect)
        .collect::<ApiResult<Vec<_>>>()?;

    let record = GateRecord {
        gate,
        version: version.clone(),
        environment: environment.clone(),
        sample: sample.clone(),
        owner: owner.clone(),
        round: round_no,
        evidence: evidence.clone(),
        defects: kernel_defects,
        sign_off,
    };
    let verdict = evaluate_gate(&record, failed_round);

    let round_id = Uuid::new_v4();
    let inserted = sqlx::query(
        "INSERT INTO acceptance_rounds
            (id, tenant_id, gate, round_no, version_text, environment, sample_ref, owner_name,
             evidence, passed, verdict, recorded_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         RETURNING *",
    )
    .bind(round_id)
    .bind(ctx.tenant_id())
    .bind(gate.as_str())
    .bind(round_no)
    .bind(&version)
    .bind(&environment)
    .bind(&sample)
    .bind(&owner)
    .bind(serde_json::to_value(&evidence).map_err(|error| {
        ApiError::internal(format!("acceptance evidence is not serialisable: {error}"))
    })?)
    .bind(verdict.passed)
    .bind(verdict_json(&verdict))
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;
    let round = round_from_row(&inserted);

    if is_dry_run {
        tx.rollback().await.ok();
        let mut preview = round_json(&round);
        preview["dry_run"] = json!(true);
        return Ok(json_response(StatusCode::OK, preview));
    }

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ACCEPTANCE_ROUND_RECORDED",
            "ACCEPTANCE",
            json!({
                "gate": gate.as_str(),
                "round": round_no,
                "version": version,
                "environment": environment,
                "sample": sample,
                "owner": owner,
                "passed": verdict.passed,
                "blockers": verdict.blockers.iter().map(GateBlocker::code).collect::<Vec<_>>(),
                "defects": reported.iter().map(|defect| defect.id.clone()).collect::<Vec<_>>(),
                "evidence_items": evidence.len(),
            }),
        )
        .object(ROUND_OBJECT, round_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, round_json(&round)))
}

/// `GET /api/v1/acceptance/gates`
pub async fn list_gates(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some(GATE_OBJECT), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let mut items = Vec::new();
    let mut all_closed = true;
    for gate in GateId::all() {
        let gate_state = gate_state(&mut tx, ctx.tenant_id(), gate).await?;
        let closure = load_closure(&mut tx, ctx.tenant_id(), gate).await?;
        let is_closed = closure.is_some();
        let (closed, closed_round, _, _) = closure_json(closure);
        if !is_closed {
            all_closed = false;
        }
        items.push(json!({
            "gate": gate.as_str(),
            "gate_number": gate.number(),
            "closed": closed,
            "closed_round": closed_round,
            "latest_round": gate_state.latest.as_ref().map(round_json),
            "passed": gate_state.verdict.passed,
            "blockers": gate_state.verdict.blockers.iter().map(blocker_json).collect::<Vec<_>>(),
            "open_defects": gate_state.defects.iter().filter(|defect| defect.resolved_at.is_none()).count(),
            "sign_off": sign_off_json(&gate_state.sign_off),
            "required_sign_off": required_sign_off_json(gate),
        }));
    }
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "items": items,
            "production_release_permitted": all_closed,
        }),
    ))
}

/// `GET /api/v1/acceptance/gates/{gate}`
pub async fn gate_detail(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(gate_raw): Path<String>,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some(GATE_OBJECT), None)
        .await?;
    let gate = parse_gate(&gate_raw)?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let gate_state = gate_state(&mut tx, ctx.tenant_id(), gate).await?;
    let rounds = list_rounds(&mut tx, ctx.tenant_id(), gate).await?;
    let closure = load_closure(&mut tx, ctx.tenant_id(), gate).await?;
    let (closed, closed_round, closed_by, closed_at) = closure_json(closure);
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "gate": gate.as_str(),
            "gate_number": gate.number(),
            "closed": closed,
            "closed_round": closed_round,
            "closed_by_actor_id": closed_by,
            "closed_at": closed_at,
            "latest_round": gate_state.latest.as_ref().map(round_json),
            "verdict": verdict_json(&gate_state.verdict),
            "rounds": rounds.iter().map(round_json).collect::<Vec<_>>(),
            "defects": gate_state.defects.iter().map(defect_json).collect::<Vec<_>>(),
            "sign_off": sign_off_json(&gate_state.sign_off),
            "required_sign_off": required_sign_off_json(gate),
            "last_failed_round": gate_state.last_failed_round,
        }),
    ))
}

/// `POST /api/v1/acceptance/gates/{gate}/defects/{defect_ref}/resolve`
pub async fn resolve_defect(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path((gate_raw, defect_ref)): Path<(String, String)>,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::WriteRecord, Some(DEFECT_OBJECT), None)
        .await?;
    let gate = parse_gate(&gate_raw)?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let defect = load_defect(&mut tx, ctx.tenant_id(), gate, &defect_ref)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "ACCEPTANCE_DEFECT_NOT_FOUND",
                "this defect is not recorded for this gate in this tenant",
            )
        })?;
    if defect.resolved_at.is_some() {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "ACCEPTANCE_DEFECT_ALREADY_RESOLVED",
            "this defect is already resolved",
        ));
    }

    let row = sqlx::query(
        "UPDATE acceptance_defects
            SET resolved_at = now(), resolved_by_actor_id = $4
          WHERE tenant_id = $1 AND gate = $2 AND defect_ref = $3
          RETURNING *",
    )
    .bind(ctx.tenant_id())
    .bind(gate.as_str())
    .bind(&defect_ref)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;
    let resolved = defect_from_row(&row);

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ACCEPTANCE_DEFECT_RESOLVED",
            "ACCEPTANCE",
            json!({
                "gate": gate.as_str(),
                "defect_ref": defect_ref,
                "severity": resolved.severity,
            }),
        )
        .object(DEFECT_OBJECT, resolved.id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::OK, defect_json(&resolved)))
}

/// `POST /api/v1/acceptance/gates/{gate}/defects/{defect_ref}/waive`
pub async fn waive_defect_endpoint(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path((gate_raw, defect_ref)): Path<(String, String)>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(&state, Action::Sign, Some(DEFECT_OBJECT), None)
        .await?;
    let gate = parse_gate(&gate_raw)?;
    let reason = req_str(&payload, "reason")?;
    let approver = req_str(&payload, "approver")?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let defect = load_defect(&mut tx, ctx.tenant_id(), gate, &defect_ref)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "ACCEPTANCE_DEFECT_NOT_FOUND",
                "this defect is not recorded for this gate in this tenant",
            )
        })?;
    if defect.resolved_at.is_some() {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "ACCEPTANCE_DEFECT_ALREADY_RESOLVED",
            "a resolved defect is not waived",
        ));
    }

    let waived =
        waive_defect(&kernel_defect(&defect)?, &reason, &approver).map_err(
            |error| match error {
                WaiverError::HighRiskNotWaivable => ApiError::unprocessable(
                    "ACCEPTANCE_HIGH_RISK_NOT_WAIVABLE",
                    "a high-risk gap may never disappear through a commercial waiver",
                ),
                WaiverError::ReasonRequired => ApiError::unprocessable(
                    "ACCEPTANCE_WAIVER_REASON_REQUIRED",
                    "a waiver must state why the gap is accepted",
                ),
                WaiverError::ApproverRequired => ApiError::unprocessable(
                    "ACCEPTANCE_WAIVER_APPROVER_REQUIRED",
                    "a waiver must name the person who approved it",
                ),
            },
        )?;
    if !waived.waived {
        return Err(ApiError::internal("the waiver rule did not apply"));
    }

    let row = sqlx::query(
        "UPDATE acceptance_defects
            SET waived_at = now(), waiver_reason = $4, waiver_approver = $5
          WHERE tenant_id = $1 AND gate = $2 AND defect_ref = $3
          RETURNING *",
    )
    .bind(ctx.tenant_id())
    .bind(gate.as_str())
    .bind(&defect_ref)
    .bind(reason.trim())
    .bind(approver.trim())
    .fetch_one(&mut *tx)
    .await?;
    let updated = defect_from_row(&row);

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ACCEPTANCE_DEFECT_WAIVED",
            "ACCEPTANCE",
            json!({
                "gate": gate.as_str(),
                "defect_ref": defect_ref,
                "severity": updated.severity,
                "reason": reason.trim(),
                "approver": approver.trim(),
            }),
        )
        .object(DEFECT_OBJECT, updated.id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::OK, defect_json(&updated)))
}

/// `POST /api/v1/acceptance/gates/{gate}/sign-off`
pub async fn sign_off(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(gate_raw): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(&state, Action::Sign, Some(SIGNOFF_OBJECT), None)
        .await?;
    let gate = parse_gate(&gate_raw)?;
    if gate != GateId::GoLiveSignOff {
        return Err(ApiError::unprocessable(
            "ACCEPTANCE_SIGNOFF_NOT_APPLICABLE",
            "only the go-live gate carries sign-off items",
        ));
    }
    let item_raw = req_str(&payload, "item")?;
    let item = SignOffItem::parse(item_raw.trim()).ok_or_else(|| {
        ApiError::unprocessable(
            "ACCEPTANCE_SIGNOFF_ITEM_UNKNOWN",
            format!("`{item_raw}` is not a go-live sign-off item"),
        )
    })?;
    let statement = req_str(&payload, "statement")?;
    if statement.trim().is_empty() {
        return Err(ApiError::unprocessable(
            "ACCEPTANCE_SIGNOFF_STATEMENT_REQUIRED",
            "a sign-off must state what was approved",
        ));
    }

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let sign_off_id = Uuid::new_v4();
    let inserted = sqlx::query(
        "INSERT INTO acceptance_sign_offs
            (id, tenant_id, gate, item, statement, approved_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING *",
    )
    .bind(sign_off_id)
    .bind(ctx.tenant_id())
    .bind(gate.as_str())
    .bind(item.as_str())
    .bind(statement.trim())
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await;

    let row = match inserted {
        Ok(row) => row,
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("23505") => {
            tx.rollback().await.ok();
            return Err(ApiError::conflict(
                "ACCEPTANCE_SIGNOFF_EXISTS",
                "this sign-off item is already approved for this gate",
            ));
        }
        Err(error) => return Err(error.into()),
    };

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ACCEPTANCE_SIGNOFF_RECORDED",
            "ACCEPTANCE",
            json!({
                "gate": gate.as_str(),
                "item": item.as_str(),
                "statement": statement.trim(),
            }),
        )
        .object(SIGNOFF_OBJECT, sign_off_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(
        StatusCode::CREATED,
        json!({
            "id": row.get::<Uuid, _>("id"),
            "gate": row.get::<String, _>("gate"),
            "item": row.get::<String, _>("item"),
            "statement": row.get::<String, _>("statement"),
            "approved_by_actor_id": row.get::<Uuid, _>("approved_by_actor_id"),
            "approved_at": row.get::<DateTime<Utc>, _>("approved_at"),
        }),
    ))
}

/// `POST /api/v1/acceptance/gates/{gate}/close`
pub async fn close_gate(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(gate_raw): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(&state, Action::CloseRecord, Some(GATE_OBJECT), None)
        .await?;
    let gate = parse_gate(&gate_raw)?;
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let gate_state = gate_state(&mut tx, ctx.tenant_id(), gate).await?;
    let blockers = gate_state
        .verdict
        .blockers
        .iter()
        .map(blocker_json)
        .collect::<Vec<_>>();

    if !gate_state.verdict.passed {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "ACCEPTANCE_GATE_NOT_PASSED",
            "this gate may not be closed while its verdict still has blockers",
        )
        .with_details(json!({ "blockers": blockers })));
    }

    let closed_round = gate_state
        .latest
        .as_ref()
        .map(|round| round.round_no)
        .unwrap_or_default();

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "gate": gate.as_str(),
                "gate_number": gate.number(),
                "closed": false,
                "closed_round": closed_round,
                "blockers": blockers,
                "dry_run": true,
            }),
        ));
    }

    let closure_id = Uuid::new_v4();
    let inserted = sqlx::query(
        "INSERT INTO acceptance_gate_closures
            (id, tenant_id, gate, round_no, closed_by_actor_id)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING *",
    )
    .bind(closure_id)
    .bind(ctx.tenant_id())
    .bind(gate.as_str())
    .bind(closed_round)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await;

    let row = match inserted {
        Ok(row) => row,
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("23505") => {
            tx.rollback().await.ok();
            return Err(ApiError::conflict(
                "ACCEPTANCE_GATE_ALREADY_CLOSED",
                "this gate is already closed",
            ));
        }
        Err(error) => return Err(error.into()),
    };

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ACCEPTANCE_GATE_CLOSED",
            "ACCEPTANCE",
            json!({
                "gate": gate.as_str(),
                "round": closed_round,
            }),
        )
        .object(GATE_OBJECT, closure_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(
        StatusCode::OK,
        json!({
            "gate": gate.as_str(),
            "gate_number": gate.number(),
            "closed": true,
            "closed_round": row.get::<i64, _>("round_no"),
            "closed_by_actor_id": row.get::<Uuid, _>("closed_by_actor_id"),
            "closed_at": row.get::<DateTime<Utc>, _>("closed_at"),
        }),
    ))
}

fn claim_json(metric: &BaselineMetric) -> (Value, Value, Value) {
    match claim_improvement(metric) {
        Ok(claim) => (
            json!(true),
            Value::Null,
            json!({
                "current_rate": claim.current_rate,
                "baseline_rate": claim.baseline_rate,
                "delta": claim.delta,
            }),
        ),
        Err(blocker) => (
            json!(false),
            json!(serde_json::to_value(blocker).unwrap_or(Value::Null)),
            Value::Null,
        ),
    }
}

fn baseline_json(row: &PgRow) -> Value {
    let metric = BaselineMetric {
        name: row.get("metric_name"),
        numerator: row.get("numerator"),
        denominator: row.get("denominator"),
        observation_days: row.get("observation_days"),
        baseline_rate: row.get("baseline_rate"),
    };
    let (permitted, blocker, claim) = claim_json(&metric);
    json!({
        "id": row.get::<Uuid, _>("id"),
        "metric_name": metric.name,
        "numerator": metric.numerator,
        "denominator": metric.denominator,
        "observation_days": metric.observation_days,
        "baseline_rate": metric.baseline_rate,
        "measured_at": row.get::<DateTime<Utc>, _>("measured_at"),
        "recorded_by_actor_id": row.get::<Uuid, _>("recorded_by_actor_id"),
        "improvement_claim_permitted": permitted,
        "claim_blocker": blocker,
        "claim": claim,
    })
}

fn opt_f64(body: &Value, key: &str) -> Option<f64> {
    crate::routes::field(body, key).and_then(Value::as_f64)
}

/// `POST /api/v1/acceptance/baselines`
pub async fn record_baseline(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(&state, Action::WriteRecord, Some(BASELINE_OBJECT), None)
        .await?;

    let metric = BaselineMetric {
        name: req_str(&payload, "metric_name")?,
        numerator: opt_f64(&payload, "numerator"),
        denominator: opt_f64(&payload, "denominator"),
        observation_days: opt_i64(&payload, "observation_days"),
        baseline_rate: opt_f64(&payload, "baseline_rate"),
    };
    if metric.name.trim().is_empty() {
        return Err(ApiError::unprocessable(
            "ACCEPTANCE_METRIC_NAME_REQUIRED",
            "a baseline metric must be named",
        ));
    }
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = sqlx::query(
        "INSERT INTO acceptance_baselines
            (id, tenant_id, metric_name, numerator, denominator, observation_days,
             baseline_rate, recorded_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (tenant_id, metric_name) DO UPDATE
            SET numerator = EXCLUDED.numerator,
                denominator = EXCLUDED.denominator,
                observation_days = EXCLUDED.observation_days,
                baseline_rate = EXCLUDED.baseline_rate,
                measured_at = now(),
                recorded_by_actor_id = EXCLUDED.recorded_by_actor_id
         RETURNING *, (xmax = 0) AS created",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.tenant_id())
    .bind(metric.name.trim())
    .bind(metric.numerator)
    .bind(metric.denominator)
    .bind(metric.observation_days)
    .bind(metric.baseline_rate)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;

    let created = row.get::<bool, _>("created");
    let rendered = baseline_json(&row);

    if is_dry_run {
        tx.rollback().await.ok();
        let mut preview = rendered;
        preview["dry_run"] = json!(true);
        return Ok(json_response(StatusCode::OK, preview));
    }

    let (_, blocker, _) = claim_json(&metric);
    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "ACCEPTANCE_BASELINE_RECORDED",
            "ACCEPTANCE",
            json!({
                "metric_name": metric.name.trim(),
                // The canonical form rejects floats, so the measured numbers are
                // recorded as text together with the claim rule that applied.
                "numerator": metric.numerator.map(|value| value.to_string()),
                "denominator": metric.denominator.map(|value| value.to_string()),
                "observation_days": metric.observation_days,
                "baseline_rate": metric.baseline_rate.map(|value| value.to_string()),
                "claim_blocker": blocker,
            }),
        )
        .object(BASELINE_OBJECT, row.get::<Uuid, _>("id"))
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(
        if created {
            StatusCode::CREATED
        } else {
            StatusCode::OK
        },
        rendered,
    ))
}

/// `GET /api/v1/acceptance/baselines`
pub async fn list_baselines(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some(BASELINE_OBJECT), None)
        .await?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM acceptance_baselines
          WHERE tenant_id = $1 ORDER BY metric_name ASC",
    )
    .bind(ctx.tenant_id())
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({ "items": rows.iter().map(baseline_json).collect::<Vec<_>>() }),
    ))
}
