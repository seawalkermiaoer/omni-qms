//! Final plan section 3 item 12: the delivery package.
//!
//! The six artifacts an FDE has to hand over — the source mapping, the test
//! evidence, the reconciliation report, the operating SOP, the owners an alert
//! has to reach and the way data leaves the platform — are assembled here from
//! what the tenant actually holds, and the kernel decides whether each of them
//! may be handed over at all. A package that omitted an unexplained difference
//! or an unnamed owner would let a customer believe the connection was proven.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::db::{append_audit, begin_tenant, AuditParams, Tx};
use crate::error::ApiResult;
use crate::routes::{json_response, AuthorizeExt, ReqCtx};
use crate::state::AppState;
use qms_kernel::delivery::{
    assess, AlertOwnerEntry, DeliveryBlocker, DeliveryFacts, ExplanationEntry, OpenDefect,
    ReconciliationEntry, RunSop, SourceMappingEntry, TestEvidenceEntry,
};
use qms_kernel::gate::Action;
use qms_kernel::responsibility::escalation_for;

const PACKAGE_OBJECT: &str = "DELIVERY_PACKAGE";

/// Every source system the tenant holds data or declarations for.
///
/// A source that delivers data without ever being mapped is exactly the gap
/// this package has to show, so the sources are read from the data itself and
/// not from the mapping table.
async fn known_sources(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<Vec<String>> {
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT source_system FROM source_records WHERE tenant_id = $1
         UNION
         SELECT DISTINCT source_system FROM source_sync_runs WHERE tenant_id = $1
         ORDER BY source_system ASC",
    )
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?)
}

/// The mapping of every source system somebody is named for.
async fn mappings(
    tx: &mut Tx,
    tenant_id: Uuid,
    sources: &[String],
) -> ApiResult<Vec<SourceMappingEntry>> {
    let mut entries = Vec::new();
    for source_system in sources {
        let Some(responsibility) =
            crate::routes::responsibility::load_responsibility(tx, tenant_id, source_system)
                .await?
        else {
            continue;
        };
        let contract = crate::routes::contract::load_contract(tx, tenant_id, source_system).await?;
        entries.push(SourceMappingEntry {
            source_system: responsibility.source_system,
            dataset: responsibility.dataset,
            master_system: responsibility.master_system,
            business_owner: responsibility.business_owner,
            interface_owner: responsibility.interface_owner,
            access_scope: responsibility.access_scope,
            quality_purpose: responsibility.quality_purpose,
            retention_requirement: responsibility.retention_requirement,
            risk_level: responsibility.risk_level.as_str().to_string(),
            mapped_fields: contract
                .as_ref()
                .map(|contract| contract.mapped_fields.clone())
                .unwrap_or_default(),
            required_fields: contract
                .as_ref()
                .map(|contract| {
                    contract
                        .required_fields
                        .iter()
                        .map(|field| field.path.clone())
                        .collect()
                })
                .unwrap_or_default(),
            denominator: contract
                .as_ref()
                .map(|contract| contract.denominator.as_str().to_string()),
            minimum_completeness_bps: contract
                .as_ref()
                .map(|contract| contract.minimum_completeness_bps),
            max_age_seconds: contract
                .as_ref()
                .and_then(|contract| contract.max_age_seconds),
            history_from: contract.as_ref().and_then(|contract| contract.history_from),
            history_to: contract.as_ref().and_then(|contract| contract.history_to),
        });
    }
    Ok(entries)
}

/// Every recorded acceptance round: version, environment, sample and verdict.
async fn test_evidence(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<Vec<TestEvidenceEntry>> {
    let rows = sqlx::query(
        "SELECT gate, round_no, version_text, environment, sample_ref, owner_name, passed,
                CASE WHEN jsonb_typeof(evidence) = 'array'
                     THEN jsonb_array_length(evidence)::bigint ELSE 0::bigint END AS evidence_count
           FROM acceptance_rounds
          WHERE tenant_id = $1
          ORDER BY gate ASC, round_no ASC",
    )
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(rows
        .iter()
        .map(|row| TestEvidenceEntry {
            gate: row.get("gate"),
            round_no: row.get("round_no"),
            version_text: row.get("version_text"),
            environment: row.get("environment"),
            sample_ref: row.get("sample_ref"),
            owner_name: row.get("owner_name"),
            passed: row.get("passed"),
            evidence_count: row.get("evidence_count"),
        })
        .collect())
}

/// The acceptance defects that are still open, waived or not.
async fn open_defects(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<Vec<OpenDefect>> {
    let rows = sqlx::query(
        "SELECT gate, defect_ref, severity, owner_name, (waived_at IS NOT NULL) AS waived
           FROM acceptance_defects
          WHERE tenant_id = $1 AND resolved_at IS NULL
          ORDER BY gate ASC, defect_ref ASC",
    )
    .bind(tenant_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(rows
        .iter()
        .map(|row| OpenDefect {
            gate: row.get("gate"),
            defect_ref: row.get("defect_ref"),
            severity: row.get("severity"),
            owner_name: row.get("owner_name"),
            waived: row.get("waived"),
        })
        .collect())
}

/// The reconciliation report: every declared run, both dimensions, and the
/// named explanation behind every difference.
async fn reconciliation(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<Vec<ReconciliationEntry>> {
    let rows = crate::routes::sync::reconciliation_report(tx, tenant_id).await?;

    Ok(rows
        .iter()
        .map(|row| ReconciliationEntry {
            id: row.run.id.to_string(),
            source_system: row.run.declaration.source_system.clone(),
            sync_run_id: row.run.declaration.sync_run_id.clone(),
            run_kind: row.run.declaration.run_kind.as_str().to_string(),
            declared_record_count: row.reconciliation.declared_record_count,
            ingested_record_count: row.reconciliation.ingested_record_count,
            difference: row.reconciliation.difference,
            declared_quantity: row.reconciliation.declared_quantity,
            ingested_quantity: row.reconciliation.ingested_quantity,
            quantity_difference: row.reconciliation.quantity_difference,
            status: row.reconciliation.status.as_str().to_string(),
            reconciled: row.reconciliation.is_reconciled(),
            explanations: row
                .explanations
                .iter()
                .map(|explanation| ExplanationEntry {
                    dimension: explanation.dimension.as_str().to_string(),
                    difference: explanation.difference,
                    reason: explanation.reason.clone(),
                    named_owner: explanation.named_owner.clone(),
                })
                .collect(),
        })
        .collect())
}

/// The owners an alert has to reach, and the sources whose feed is broken
/// without anybody being named for them.
async fn alert_owners(
    tx: &mut Tx,
    tenant_id: Uuid,
    sources: &[String],
    as_of: DateTime<Utc>,
) -> ApiResult<(Vec<String>, Vec<AlertOwnerEntry>)> {
    let health = crate::routes::sync::source_sync_health(tx, tenant_id, sources, as_of).await?;

    let mut unhealthy = Vec::new();
    let mut owners = Vec::new();
    for entry in &health {
        let responsibility =
            crate::routes::responsibility::load_responsibility(tx, tenant_id, &entry.source_system)
                .await?;
        match escalation_for(entry, responsibility.as_ref()) {
            Some(escalation) => {
                unhealthy.push(entry.source_system.clone());
                owners.push(AlertOwnerEntry {
                    source_system: escalation.source_system,
                    risk_level: escalation.risk_level.as_str().to_string(),
                    business_owner: escalation.business_owner,
                    interface_owner: escalation.interface_owner,
                    reasons: escalation
                        .reasons
                        .iter()
                        .map(|reason| reason.as_str().to_string())
                        .collect(),
                });
            }
            None => {
                let broken = !entry.unreconciled_runs.is_empty()
                    || entry.freshness.as_str() != "FRESH"
                    || !entry.contract_gaps.is_empty();
                if broken {
                    unhealthy.push(entry.source_system.clone());
                }
            }
        }
    }
    Ok((unhealthy, owners))
}

/// The operating SOP the go-live sign-off approved.
async fn run_sop(tx: &mut Tx, tenant_id: Uuid) -> ApiResult<RunSop> {
    let row = sqlx::query(
        "SELECT statement, approved_at FROM acceptance_sign_offs
          WHERE tenant_id = $1 AND gate = 'GO_LIVE_SIGNOFF' AND item = 'OPERATING_SOP'",
    )
    .bind(tenant_id)
    .fetch_optional(&mut **tx)
    .await?;

    Ok(match row {
        Some(row) => RunSop {
            approved: true,
            statement: Some(row.get("statement")),
            approved_at: Some(row.get("approved_at")),
        },
        None => RunSop {
            approved: false,
            statement: None,
            approved_at: None,
        },
    })
}

fn blocker_json(blocker: &DeliveryBlocker) -> Value {
    let mut rendered = serde_json::to_value(blocker).unwrap_or(Value::Null);
    if let Some(object) = rendered.as_object_mut() {
        object.insert("code".to_string(), json!(blocker.code()));
        object.insert("message".to_string(), json!(blocker.message()));
        object.insert(
            "deliverable".to_string(),
            json!(blocker.deliverable().as_str()),
        );
    }
    rendered
}

/// `GET /api/v1/delivery/package`
pub async fn delivery_package(State(state): State<AppState>, ctx: ReqCtx) -> ApiResult<Response> {
    ctx.authorize(&state, Action::Read, Some(PACKAGE_OBJECT), None)
        .await?;

    let as_of = Utc::now();
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let sources = known_sources(&mut tx, ctx.tenant_id()).await?;
    let mappings = mappings(&mut tx, ctx.tenant_id(), &sources).await?;
    let evidence = test_evidence(&mut tx, ctx.tenant_id()).await?;
    let defects = open_defects(&mut tx, ctx.tenant_id()).await?;
    let reconciliation = reconciliation(&mut tx, ctx.tenant_id()).await?;
    let (unhealthy_sources, alert_owners) =
        alert_owners(&mut tx, ctx.tenant_id(), &sources, as_of).await?;
    let run_sop = run_sop(&mut tx, ctx.tenant_id()).await?;
    let data_exit = crate::routes::exports::data_exit();

    let facts = DeliveryFacts {
        known_sources: sources,
        mappings,
        evidence,
        open_defects: defects,
        reconciliation,
        unhealthy_sources,
        alert_owners,
        run_sop,
        data_exit,
    };
    let assessment = assess(&facts);

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "DELIVERY_PACKAGE_ISSUED",
            "DELIVERY",
            json!({
                "complete": assessment.complete,
                "blockers": assessment
                    .blockers
                    .iter()
                    .map(|blocker| blocker.code())
                    .collect::<Vec<_>>(),
            }),
        )
        .request(ctx.request_id),
    )
    .await?;
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "issued_at": as_of,
            "complete": assessment.complete,
            "deliverables": assessment.deliverables,
            "blockers": assessment
                .blockers
                .iter()
                .map(blocker_json)
                .collect::<Vec<_>>(),
            "source_mapping": facts.mappings,
            "test_evidence": facts.evidence,
            "open_defects": facts.open_defects,
            "reconciliation_report": facts.reconciliation,
            "run_sop": facts.run_sop,
            "alert_owners": facts.alert_owners,
            "data_exit": facts.data_exit,
        }),
    ))
}
