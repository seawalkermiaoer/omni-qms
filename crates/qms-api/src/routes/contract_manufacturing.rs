//! Final plan section 7.8: contract manufacturing duties of both parties.
//!
//! The two parties stay separate authorities: each is bound to its own actor,
//! confirms in its own role and keeps its own retained copy. A contract or
//! related change creates one report obligation per party, addressed to that
//! party's own county regulator and due ten working days after the change. A
//! contract clause is recorded so it can be traced but it can never move the
//! statutory recall responsibility, and the label duty of order 113 can never
//! be deferred to the food label order 100.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, NaiveDate, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    dry_run, json_response, opt_str, parse_body, parse_uuid, req_datetime, req_str, req_uuid,
    AuthorizeExt, LimitQuery, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::contract_manufacturing::{
    both_parties_confirmed, label_duty_basis, recall_party, report_status, working_day_deadline,
    PartyRole, ReportObligation,
};
use qms_kernel::gate::Action;

const WORKING_DAYS: i64 = 10;

const EVIDENCE_KINDS: [&str; 8] = [
    "PARTY_QUALIFICATION",
    "QUALITY_AGREEMENT",
    "CONTRACT_REPORT",
    "LABEL_REVIEW_VERSION",
    "PRINCIPAL_SUPERVISION",
    "CONTRACTOR_PRODUCTION_INSPECTION",
    "CONTRACTOR_OUTGOING_INSPECTION",
    "RETENTION_SAMPLE",
];

fn parse_party_role(raw: &str) -> ApiResult<PartyRole> {
    PartyRole::parse(raw.trim()).ok_or_else(|| {
        ApiError::validation("`party_role` must be PRINCIPAL or CONTRACTOR".to_string())
    })
}

fn agreement_json(row: &sqlx::postgres::PgRow) -> Value {
    let claim = row.get::<Option<String>, _>("contractual_recall_party");
    let claim_role = claim.as_deref().and_then(PartyRole::parse);
    json!({
        "id": row.get::<Uuid, _>("id"),
        "tenant_id": row.get::<Uuid, _>("tenant_id"),
        "agreement_ref": row.get::<String, _>("agreement_ref"),
        "product_ref": row.get::<Option<String>, _>("product_ref"),
        "quality_agreement_ref": row.get::<String, _>("quality_agreement_ref"),
        "contracted_at": row.get::<DateTime<Utc>, _>("contracted_at"),
        "contractual_recall_party": claim,
        // Final plan section 7.8: a contract can never transfer the statutory
        // recall responsibility, so this is always the principal party.
        "recall_responsible_party": recall_party(claim_role).as_str(),
        "contractual_recall_claim_honoured": false,
        "status": row.get::<String, _>("status"),
        "created_by_actor_id": row.get::<Uuid, _>("created_by_actor_id"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
    })
}

fn binding_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "party_role": row.get::<String, _>("party_role"),
        "party_ref": row.get::<String, _>("party_ref"),
        "actor_id": row.get::<Uuid, _>("actor_id"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
    })
}

fn confirmation_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "party_role": row.get::<String, _>("party_role"),
        "actor_id": row.get::<Uuid, _>("actor_id"),
        "retained_copy_ref": row.get::<String, _>("retained_copy_ref"),
        "confirmed_at": row.get::<DateTime<Utc>, _>("confirmed_at"),
    })
}

fn evidence_json(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "party_role": row.get::<String, _>("party_role"),
        "evidence_kind": row.get::<String, _>("evidence_kind"),
        "ref_id": row.get::<String, _>("ref_id"),
        "version": row.get::<String, _>("version"),
        "duty_basis": row.get::<Option<String>, _>("duty_basis"),
        "recorded_by_actor_id": row.get::<Uuid, _>("recorded_by_actor_id"),
        "created_at": row.get::<DateTime<Utc>, _>("created_at"),
    })
}

fn obligation_json(row: &sqlx::postgres::PgRow, now: DateTime<Utc>) -> Value {
    let party_role = row.get::<String, _>("party_role");
    let obligation = ReportObligation {
        party_role: PartyRole::parse(&party_role).unwrap_or(PartyRole::Principal),
        regulator_ref: row.get("regulator_ref"),
        change_at: row.get("change_at"),
        due_at: row.get("due_at"),
        reported_at: row.get("reported_at"),
        report_ref: row.get("report_ref"),
    };
    json!({
        "id": row.get::<Uuid, _>("id"),
        "agreement_id": row.get::<Uuid, _>("agreement_id"),
        "party_role": party_role,
        "regulator_ref": obligation.regulator_ref,
        "change_kind": row.get::<String, _>("change_kind"),
        "change_at": obligation.change_at,
        "due_at": obligation.due_at,
        "working_days": row.get::<i32, _>("working_days"),
        "holidays": row.get::<Value, _>("holidays"),
        "reported_at": obligation.reported_at,
        "report_ref": obligation.report_ref,
        "reported_by_actor_id": row.get::<Option<Uuid>, _>("reported_by_actor_id"),
        "status": report_status(&obligation, now).as_str(),
    })
}

async fn load_agreement(
    tx: &mut Tx,
    tenant_id: Uuid,
    agreement_id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    sqlx::query("SELECT * FROM contract_agreements WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(agreement_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "CONTRACT_AGREEMENT_NOT_FOUND",
                "the agreement does not exist in this tenant",
            )
        })
}

/// The party role this actor is bound to on this agreement, if any.
async fn bound_role(
    tx: &mut Tx,
    tenant_id: Uuid,
    agreement_id: Uuid,
    actor_id: Uuid,
) -> ApiResult<Option<PartyRole>> {
    let raw: Option<String> = sqlx::query_scalar(
        "SELECT party_role FROM contract_party_bindings
          WHERE tenant_id = $1 AND agreement_id = $2 AND actor_id = $3",
    )
    .bind(tenant_id)
    .bind(agreement_id)
    .bind(actor_id)
    .fetch_optional(&mut **tx)
    .await?;
    Ok(raw.as_deref().and_then(PartyRole::parse))
}

async fn require_bound_role(
    tx: &mut Tx,
    tenant_id: Uuid,
    agreement_id: Uuid,
    actor_id: Uuid,
    expected: Option<PartyRole>,
) -> ApiResult<PartyRole> {
    match bound_role(tx, tenant_id, agreement_id, actor_id).await? {
        None => Err(ApiError::forbidden(
            "PARTY_NOT_BOUND",
            "this actor is not bound to either party of the agreement",
        )),
        Some(role) => match expected {
            Some(wanted) if wanted != role => Err(ApiError::forbidden(
                "PARTY_ROLE_NOT_BOUND",
                format!(
                    "this actor is bound as {} and may not act as {}",
                    role.as_str(),
                    wanted.as_str()
                ),
            )),
            _ => Ok(role),
        },
    }
}

/// A party must be a real, active human or source-system actor of this tenant;
/// an agent may never stand for a party.
async fn validate_party_actor(
    tx: &mut Tx,
    tenant_id: Uuid,
    actor_id: Uuid,
    party_role: PartyRole,
) -> ApiResult<()> {
    let row = sqlx::query("SELECT kind, active FROM actors WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(actor_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ApiError::unprocessable(
                "PARTY_ACTOR_NOT_FOUND",
                format!(
                    "the {} party actor does not exist in this tenant",
                    party_role.as_str()
                ),
            )
        })?;

    let kind: String = row.get("kind");
    let active: bool = row.get("active");
    if kind == "AGENT" || !active {
        return Err(ApiError::unprocessable(
            "PARTY_ACTOR_NOT_PERMITTED",
            "a party may only be represented by an active human or source-system actor",
        ));
    }
    Ok(())
}

fn parse_holidays(body: &Value) -> ApiResult<Vec<NaiveDate>> {
    let Some(raw) = body.get("holidays") else {
        return Ok(vec![]);
    };
    if raw.is_null() {
        return Ok(vec![]);
    }
    let list = raw
        .as_array()
        .ok_or_else(|| ApiError::validation("`holidays` must be a list of YYYY-MM-DD dates"))?;
    list.iter()
        .map(|value| {
            let text = value
                .as_str()
                .ok_or_else(|| ApiError::validation("`holidays` must be a list of date strings"))?;
            NaiveDate::parse_from_str(text.trim(), "%Y-%m-%d").map_err(|_| {
                ApiError::validation(format!("`{text}` is not a YYYY-MM-DD holiday date"))
            })
        })
        .collect()
}

fn party_body(body: &Value, key: &str) -> ApiResult<(String, Uuid)> {
    let party = body
        .get(key)
        .filter(|value| value.is_object())
        .ok_or_else(|| ApiError::validation(format!("`{key}` must be an object")))?;
    let party_ref = req_str(party, "party_ref")?;
    let actor_id = req_uuid(party, "actor_id")?;
    Ok((party_ref, actor_id))
}

/// `POST /api/v1/contract-manufacturing/agreements`
pub async fn create_agreement(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(
        &state,
        Action::ManagePartyBinding,
        Some("CONTRACT_AGREEMENT"),
        None,
    )
    .await?;

    let agreement_ref = req_str(&payload, "agreement_ref")?;
    let quality_agreement_ref = req_str(&payload, "quality_agreement_ref")?;
    let contracted_at = req_datetime(&payload, "contracted_at")?;
    let product_ref = opt_str(&payload, "product_ref");
    let (principal_ref, principal_actor) = party_body(&payload, "principal")?;
    let (contractor_ref, contractor_actor) = party_body(&payload, "contractor")?;
    let contractual_recall_party = opt_str(&payload, "contractual_recall_party");
    if let Some(claim) = contractual_recall_party.as_deref() {
        parse_party_role(claim)?;
    }
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    validate_party_actor(
        &mut tx,
        ctx.tenant_id(),
        principal_actor,
        PartyRole::Principal,
    )
    .await?;
    validate_party_actor(
        &mut tx,
        ctx.tenant_id(),
        contractor_actor,
        PartyRole::Contractor,
    )
    .await?;
    if principal_actor == contractor_actor {
        tx.rollback().await.ok();
        return Err(ApiError::unprocessable(
            "PARTY_ACTOR_CONFLICT",
            "one actor may never represent both parties of the same agreement",
        ));
    }

    let agreement_id = Uuid::new_v4();
    let inserted = sqlx::query(
        "INSERT INTO contract_agreements
            (id, tenant_id, agreement_ref, product_ref, quality_agreement_ref, contracted_at,
             contractual_recall_party, created_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         RETURNING *",
    )
    .bind(agreement_id)
    .bind(ctx.tenant_id())
    .bind(&agreement_ref)
    .bind(&product_ref)
    .bind(&quality_agreement_ref)
    .bind(contracted_at)
    .bind(&contractual_recall_party)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await;

    let row = match inserted {
        Ok(row) => row,
        Err(sqlx::Error::Database(error)) if error.code().as_deref() == Some("23505") => {
            tx.rollback().await.ok();
            return Err(ApiError::conflict(
                "CONTRACT_AGREEMENT_REF_EXISTS",
                "this agreement reference is already registered in this tenant",
            ));
        }
        Err(error) => return Err(error.into()),
    };

    for (role, party_ref, actor_id) in [
        (PartyRole::Principal, principal_ref, principal_actor),
        (PartyRole::Contractor, contractor_ref, contractor_actor),
    ] {
        sqlx::query(
            "INSERT INTO contract_party_bindings
                (id, tenant_id, agreement_id, party_role, party_ref, actor_id)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(Uuid::new_v4())
        .bind(ctx.tenant_id())
        .bind(agreement_id)
        .bind(role.as_str())
        .bind(&party_ref)
        .bind(actor_id)
        .execute(&mut *tx)
        .await?;
    }

    let rendered = agreement_json(&row);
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
            "CONTRACT_AGREEMENT_REGISTERED",
            "CONTRACT",
            json!({
                "contract_agreement_id": agreement_id,
                "agreement_ref": agreement_ref,
                "quality_agreement_ref": quality_agreement_ref,
                "contractual_recall_party": contractual_recall_party,
                // The claim is recorded for traceability and never honoured.
                "statutory_recall_party": recall_party(None).as_str(),
            }),
        )
        .object("CONTRACT_AGREEMENT", agreement_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `GET /api/v1/contract-manufacturing/agreements?limit=N`
pub async fn list_agreements(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some("CONTRACT_AGREEMENT"), None)
        .await?;
    let limit = query.resolved(100, 500);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM contract_agreements WHERE tenant_id = $1 ORDER BY created_at DESC LIMIT $2",
    )
    .bind(ctx.tenant_id())
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    let items = rows.iter().map(agreement_json).collect::<Vec<_>>();
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, json!({ "items": items })))
}

/// `GET /api/v1/contract-manufacturing/agreements/{id}`
pub async fn agreement_detail(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let agreement_id = parse_uuid(&id, "id")?;
    ctx.authorize(
        &state,
        Action::Read,
        Some("CONTRACT_AGREEMENT"),
        Some(agreement_id),
    )
    .await?;

    let now = Utc::now();
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_agreement(&mut tx, ctx.tenant_id(), agreement_id).await?;
    let mut rendered = agreement_json(&row);

    let bindings = sqlx::query(
        "SELECT * FROM contract_party_bindings
          WHERE tenant_id = $1 AND agreement_id = $2 ORDER BY party_role",
    )
    .bind(ctx.tenant_id())
    .bind(agreement_id)
    .fetch_all(&mut *tx)
    .await?;
    let confirmations = sqlx::query(
        "SELECT * FROM contract_confirmations
          WHERE tenant_id = $1 AND agreement_id = $2 ORDER BY confirmed_at",
    )
    .bind(ctx.tenant_id())
    .bind(agreement_id)
    .fetch_all(&mut *tx)
    .await?;
    let evidence = sqlx::query(
        "SELECT * FROM contract_evidence
          WHERE tenant_id = $1 AND agreement_id = $2 ORDER BY created_at",
    )
    .bind(ctx.tenant_id())
    .bind(agreement_id)
    .fetch_all(&mut *tx)
    .await?;
    let obligations = sqlx::query(
        "SELECT * FROM regulatory_report_obligations
          WHERE tenant_id = $1 AND agreement_id = $2 ORDER BY created_at",
    )
    .bind(ctx.tenant_id())
    .bind(agreement_id)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;

    let confirmation_pairs = confirmations
        .iter()
        .map(|item| {
            let role = item.get::<String, _>("party_role");
            (
                PartyRole::parse(&role).unwrap_or(PartyRole::Principal),
                true,
            )
        })
        .collect::<Vec<_>>();
    let covered = obligations
        .iter()
        .map(|item| item.get::<String, _>("party_role"))
        .collect::<Vec<_>>();
    let missing = [PartyRole::Principal, PartyRole::Contractor]
        .iter()
        .filter(|role| !covered.iter().any(|item| item == role.as_str()))
        .map(|role| role.as_str())
        .collect::<Vec<_>>();

    rendered["bindings"] = json!(bindings.iter().map(binding_json).collect::<Vec<_>>());
    rendered["confirmations"] = json!(confirmations
        .iter()
        .map(confirmation_json)
        .collect::<Vec<_>>());
    rendered["evidence"] = json!(evidence.iter().map(evidence_json).collect::<Vec<_>>());
    rendered["report_obligations"] = json!(obligations
        .iter()
        .map(|item| obligation_json(item, now))
        .collect::<Vec<_>>());
    rendered["both_parties_confirmed"] = json!(both_parties_confirmed(&confirmation_pairs));
    rendered["parties_without_report_obligation"] = json!(missing);
    rendered["label_duty_basis"] = json!(label_duty_basis(now));

    Ok(json_response(StatusCode::OK, rendered))
}

/// `POST /api/v1/contract-manufacturing/agreements/{id}/confirmations`
pub async fn confirm_agreement(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let agreement_id = parse_uuid(&id, "id")?;
    let requested = parse_party_role(&req_str(&payload, "party_role")?)?;
    ctx.authorize(
        &state,
        Action::ManagePartyBinding,
        Some("CONTRACT_AGREEMENT"),
        Some(agreement_id),
    )
    .await?;

    let retained_copy_ref = req_str(&payload, "retained_copy_ref")?;
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    load_agreement(&mut tx, ctx.tenant_id(), agreement_id).await?;
    // A party may only confirm in the role it is bound to.
    require_bound_role(
        &mut tx,
        ctx.tenant_id(),
        agreement_id,
        ctx.actor_id(),
        Some(requested),
    )
    .await?;

    let existing: Option<Uuid> = sqlx::query_scalar(
        "SELECT id FROM contract_confirmations
          WHERE tenant_id = $1 AND agreement_id = $2 AND party_role = $3",
    )
    .bind(ctx.tenant_id())
    .bind(agreement_id)
    .bind(requested.as_str())
    .fetch_optional(&mut *tx)
    .await?;
    if existing.is_some() {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "PARTY_ALREADY_CONFIRMED",
            "this party has already confirmed and its confirmation can never be rewritten",
        ));
    }

    let confirmation_id = Uuid::new_v4();
    let row = sqlx::query(
        "INSERT INTO contract_confirmations
            (id, tenant_id, agreement_id, party_role, actor_id, retained_copy_ref)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING *",
    )
    .bind(confirmation_id)
    .bind(ctx.tenant_id())
    .bind(agreement_id)
    .bind(requested.as_str())
    .bind(ctx.actor_id())
    .bind(&retained_copy_ref)
    .fetch_one(&mut *tx)
    .await?;

    let rendered = confirmation_json(&row);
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
            "CONTRACT_PARTY_CONFIRMED",
            "CONTRACT",
            json!({
                "contract_confirmation_id": confirmation_id,
                "party_role": requested.as_str(),
                "retained_copy_ref": retained_copy_ref,
            }),
        )
        .object("CONTRACT_AGREEMENT", agreement_id)
        .request(ctx.request_id),
    )
    .await?;

    // The agreement only counts as confirmed once both parties confirmed.
    let roles: Vec<String> = sqlx::query_scalar(
        "SELECT party_role FROM contract_confirmations WHERE tenant_id = $1 AND agreement_id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(agreement_id)
    .fetch_all(&mut *tx)
    .await?;
    let pairs = roles
        .iter()
        .map(|role| (PartyRole::parse(role).unwrap_or(PartyRole::Principal), true))
        .collect::<Vec<_>>();
    if both_parties_confirmed(&pairs) {
        sqlx::query(
            "UPDATE contract_agreements SET status = 'CONFIRMED'
              WHERE tenant_id = $1 AND id = $2 AND status = 'DRAFT'",
        )
        .bind(ctx.tenant_id())
        .bind(agreement_id)
        .execute(&mut *tx)
        .await?;
    }

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `POST /api/v1/contract-manufacturing/agreements/{id}/evidence`
pub async fn record_evidence(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let agreement_id = parse_uuid(&id, "id")?;
    ctx.authorize(
        &state,
        Action::WriteRecord,
        Some("CONTRACT_AGREEMENT"),
        Some(agreement_id),
    )
    .await?;

    let evidence_kind = req_str(&payload, "evidence_kind")?;
    if !EVIDENCE_KINDS.contains(&evidence_kind.as_str()) {
        return Err(ApiError::validation(format!(
            "`evidence_kind` must be one of {}",
            EVIDENCE_KINDS.join(", ")
        )));
    }
    let ref_id = req_str(&payload, "ref_id")?;
    let version = opt_str(&payload, "version").unwrap_or_else(|| "1".to_string());
    let duty_basis = opt_str(&payload, "duty_basis");
    let is_dry_run = dry_run(&payload);

    if evidence_kind == "LABEL_REVIEW_VERSION" {
        let basis = duty_basis.clone().ok_or_else(|| {
            ApiError::validation("a label review version must state its `duty_basis`")
        })?;
        // Final plan section 7.8: the label duty in force today can never be
        // deferred to an order that only applies later.
        if let Some(required) = label_duty_basis(Utc::now()) {
            let missing = required
                .split('+')
                .filter(|order| !basis.contains(order))
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                return Err(ApiError::unprocessable(
                    "LABEL_DUTY_CANNOT_BE_DEFERRED",
                    "the label duty in force cannot be deferred to a later order",
                )
                .with_details(json!({
                    "required_basis": required,
                    "submitted_basis": basis,
                    "missing_orders": missing,
                })));
            }
        }
    }

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    load_agreement(&mut tx, ctx.tenant_id(), agreement_id).await?;
    // The party role always comes from the binding, never from the request.
    let role =
        require_bound_role(&mut tx, ctx.tenant_id(), agreement_id, ctx.actor_id(), None).await?;

    let evidence_id = Uuid::new_v4();
    let row = sqlx::query(
        "INSERT INTO contract_evidence
            (id, tenant_id, agreement_id, party_role, evidence_kind, ref_id, version, duty_basis,
             recorded_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         RETURNING *",
    )
    .bind(evidence_id)
    .bind(ctx.tenant_id())
    .bind(agreement_id)
    .bind(role.as_str())
    .bind(&evidence_kind)
    .bind(&ref_id)
    .bind(&version)
    .bind(&duty_basis)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;

    let rendered = evidence_json(&row);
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
            "CONTRACT_EVIDENCE_RECORDED",
            "CONTRACT",
            json!({
                "contract_evidence_id": evidence_id,
                "party_role": role.as_str(),
                "evidence_kind": evidence_kind,
                "ref_id": ref_id,
                "version": version,
                "duty_basis": duty_basis,
            }),
        )
        .object("CONTRACT_AGREEMENT", agreement_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `POST /api/v1/contract-manufacturing/agreements/{id}/report-obligations`
pub async fn create_report_obligation(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let agreement_id = parse_uuid(&id, "id")?;
    let party_role = parse_party_role(&req_str(&payload, "party_role")?)?;
    ctx.authorize(
        &state,
        Action::ManagePartyBinding,
        Some("CONTRACT_AGREEMENT"),
        Some(agreement_id),
    )
    .await?;

    let regulator_ref = req_str(&payload, "regulator_ref")?;
    let change_kind = req_str(&payload, "change_kind")?;
    let change_at = req_datetime(&payload, "change_at")?;
    let holidays = parse_holidays(&payload)?;
    let is_dry_run = dry_run(&payload);
    let due_at = working_day_deadline(change_at, WORKING_DAYS, &holidays);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    load_agreement(&mut tx, ctx.tenant_id(), agreement_id).await?;

    let obligation_id = Uuid::new_v4();
    let row = sqlx::query(
        "INSERT INTO regulatory_report_obligations
            (id, tenant_id, agreement_id, party_role, regulator_ref, change_kind, change_at,
             due_at, working_days, holidays, created_by_actor_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         RETURNING *",
    )
    .bind(obligation_id)
    .bind(ctx.tenant_id())
    .bind(agreement_id)
    .bind(party_role.as_str())
    .bind(&regulator_ref)
    .bind(&change_kind)
    .bind(change_at)
    .bind(due_at)
    .bind(WORKING_DAYS as i32)
    .bind(json!(holidays
        .iter()
        .map(|date| date.format("%Y-%m-%d").to_string())
        .collect::<Vec<_>>()))
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;

    let rendered = obligation_json(&row, Utc::now());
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
            "REGULATORY_REPORT_OBLIGATION_CREATED",
            "CONTRACT",
            json!({
                "regulatory_report_obligation_id": obligation_id,
                "party_role": party_role.as_str(),
                "regulator_ref": regulator_ref,
                "change_kind": change_kind,
                "change_at": change_at,
                "due_at": due_at,
                "working_days": WORKING_DAYS,
            }),
        )
        .object("CONTRACT_AGREEMENT", agreement_id)
        .request(ctx.request_id),
    )
    .await?;

    tx.commit().await?;
    Ok(json_response(StatusCode::CREATED, rendered))
}

/// `GET /api/v1/contract-manufacturing/report-obligations?limit=N`
pub async fn list_report_obligations(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<LimitQuery>,
) -> ApiResult<Response> {
    ctx.authorize(
        &state,
        Action::Read,
        Some("REGULATORY_REPORT_OBLIGATION"),
        None,
    )
    .await?;
    let limit = query.resolved(100, 500);

    let now = Utc::now();
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = sqlx::query(
        "SELECT * FROM regulatory_report_obligations
          WHERE tenant_id = $1 ORDER BY due_at ASC LIMIT $2",
    )
    .bind(ctx.tenant_id())
    .bind(limit)
    .fetch_all(&mut *tx)
    .await?;
    let items = rows
        .iter()
        .map(|row| obligation_json(row, now))
        .collect::<Vec<_>>();
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, json!({ "items": items })))
}

/// `POST /api/v1/contract-manufacturing/report-obligations/{id}/submit`
pub async fn submit_report(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    let obligation_id = parse_uuid(&id, "id")?;
    ctx.authorize(
        &state,
        Action::SubmitRegulatoryReport,
        Some("REGULATORY_REPORT_OBLIGATION"),
        Some(obligation_id),
    )
    .await?;

    let report_ref = req_str(&payload, "report_ref")?;
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let existing = sqlx::query(
        "SELECT * FROM regulatory_report_obligations
          WHERE tenant_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(ctx.tenant_id())
    .bind(obligation_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        ApiError::not_found(
            "REGULATORY_REPORT_OBLIGATION_NOT_FOUND",
            "the report obligation does not exist in this tenant",
        )
    })?;

    let agreement_id = existing.get::<Uuid, _>("agreement_id");
    let party_role = existing.get::<String, _>("party_role");
    // Only the party that owes the report may file it.
    require_bound_role(
        &mut tx,
        ctx.tenant_id(),
        agreement_id,
        ctx.actor_id(),
        PartyRole::parse(&party_role),
    )
    .await?;

    if existing
        .get::<Option<DateTime<Utc>>, _>("reported_at")
        .is_some()
    {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "REGULATORY_REPORT_ALREADY_SUBMITTED",
            "a filed regulatory report can never be filed again",
        ));
    }

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "id": obligation_id,
                "report_ref": report_ref,
                "party_role": party_role,
                "dry_run": true,
            }),
        ));
    }

    let row = sqlx::query(
        "UPDATE regulatory_report_obligations
            SET reported_at = now(), report_ref = $3, reported_by_actor_id = $4
          WHERE tenant_id = $1 AND id = $2
          RETURNING *",
    )
    .bind(ctx.tenant_id())
    .bind(obligation_id)
    .bind(&report_ref)
    .bind(ctx.actor_id())
    .fetch_one(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "REGULATORY_REPORT_SUBMITTED",
            "CONTRACT",
            json!({
                "regulatory_report_obligation_id": obligation_id,
                "party_role": party_role,
                "regulator_ref": existing.get::<String, _>("regulator_ref"),
                "report_ref": report_ref,
            }),
        )
        .object("REGULATORY_REPORT_OBLIGATION", obligation_id)
        .request(ctx.request_id),
    )
    .await?;

    let rendered = obligation_json(&row, Utc::now());
    tx.commit().await?;
    Ok(json_response(StatusCode::OK, rendered))
}
