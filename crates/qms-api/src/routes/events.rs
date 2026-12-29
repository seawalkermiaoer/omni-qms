//! Quality events: deterministic creation from source evidence, G1 agent
//! drafts, revisions, transitions, and the G3 human-only electronic signature.

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::Response;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};
use sqlx::Row;
use uuid::Uuid;

use crate::auth::verify_actor_password;
use crate::db::{append_audit, begin_tenant, cloudevent, insert_outbox, AuditParams, Tx};
use crate::error::{ApiError, ApiResult};
use crate::routes::{
    blocker_json, business_code, denial_error, dry_run, field, json_response, opt_str, parse_body,
    parse_citations, parse_uuid, req_str, security_audit, AuthorizeExt, LimitQuery, ReqCtx,
};
use crate::state::AppState;
use qms_kernel::ai_evidence::{validate_ai_generation, AiGeneration};
use qms_kernel::canonical::{digest_value, sm3_hex};
use qms_kernel::capa::CapaState;
use qms_kernel::citation::{
    validate_citations, CitationIndex, RefType, ResolvableRef, CITATION_NOT_PROOF_NOTE,
};
use qms_kernel::closure::{
    assess_closure, CapaSummary, ClosureAssessment, ClosureBlocker, ClosureInput,
    ContainmentSummary, EvidenceFreshness, InspectionStatus, TestRequirement,
};
use qms_kernel::containment::ContainmentState;
use qms_kernel::fsm::{check_transition, EventState, FsmError, TransitionContext};
use qms_kernel::gate::Action;
use qms_kernel::qualification;
use qms_kernel::rules;
use qms_kernel::signature::{Signature, SigningMeaning};
use qms_kernel::traits::validate_trait_payload;

/// Evidence older than one year is treated as stale for closure purposes.
const MAX_EVIDENCE_AGE_SECONDS: i64 = 365 * 24 * 60 * 60;

// ------------------------------------------------------------------- loading

async fn load_event(
    tx: &mut Tx,
    tenant_id: Uuid,
    event_id: Uuid,
) -> ApiResult<sqlx::postgres::PgRow> {
    sqlx::query("SELECT * FROM quality_events WHERE tenant_id = $1 AND id = $2")
        .bind(tenant_id)
        .bind(event_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "QUALITY_EVENT_NOT_FOUND",
                "the quality event does not exist",
            )
        })
}

/// The person a qualification finding is about may never resolve it themselves.
fn assert_not_self_resolution(row: &sqlx::postgres::PgRow, actor_id: Uuid) -> ApiResult<()> {
    let rule_id: Option<String> = row.get("rule_id");
    let subject_actor_id: Option<Uuid> = row.get("subject_actor_id");

    if qualification::is_blocking_rule(rule_id.as_deref().unwrap_or_default())
        && !qualification::may_resolve(subject_actor_id, actor_id)
    {
        return Err(ApiError::forbidden(
            "QUALIFICATION_SELF_RESOLUTION_FORBIDDEN",
            "the person a qualification finding is about may never resolve it themselves",
        ));
    }
    Ok(())
}

/// Resolves the person a qualification finding is about.
///
/// The source record names the person through `subject_ref`, which is matched
/// against a tenant actor by id or email. A reference that names nobody stays an
/// alarm and blocks nobody: the platform never guesses who a finding is about.
async fn resolve_subject(
    tx: &mut Tx,
    tenant_id: Uuid,
    payload: &Value,
) -> ApiResult<(Option<String>, Option<Uuid>)> {
    let Some(raw) = payload
        .get("subject_ref")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    else {
        return Ok((None, None));
    };

    let actor_id = match Uuid::parse_str(raw) {
        Ok(id) => sqlx::query("SELECT id FROM actors WHERE tenant_id = $1 AND id = $2")
            .bind(tenant_id)
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .map(|row| row.get::<Uuid, _>("id")),
        Err(_) => {
            sqlx::query("SELECT id FROM actors WHERE tenant_id = $1 AND lower(email) = lower($2)")
                .bind(tenant_id)
                .bind(raw)
                .fetch_optional(&mut **tx)
                .await?
                .map(|row| row.get::<Uuid, _>("id"))
        }
    };

    Ok((Some(raw.to_string()), actor_id))
}

/// One linked source record version, used for tests, evidence and snapshots.
#[derive(Clone, Debug)]
struct LinkedEvidence {
    record_id: Uuid,
    version_id: Uuid,
    version: i32,
    occurred_at: DateTime<Utc>,
    ingested_at: DateTime<Utc>,
    payload: Value,
    payload_hash: String,
}

fn source_ref_ids(source_refs: &Value) -> Vec<Uuid> {
    source_refs
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|item| {
                    item.get("ref_type").and_then(Value::as_str) == Some("SOURCE_RECORD_VERSION")
                })
                .filter_map(|item| item.get("ref_id").and_then(Value::as_str))
                .filter_map(|raw| Uuid::parse_str(raw).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// Every source record linked to the event, with its latest version.
async fn linked_evidence(
    tx: &mut Tx,
    tenant_id: Uuid,
    event_id: Uuid,
    source_refs: &Value,
) -> ApiResult<Vec<LinkedEvidence>> {
    let ids = source_ref_ids(source_refs);

    let records = sqlx::query(
        "SELECT sr.id
           FROM source_records sr
          WHERE sr.tenant_id = $1
            AND ( sr.object_id = $2
               OR EXISTS (SELECT 1 FROM quality_event_source_links l
                           WHERE l.tenant_id = $1
                             AND l.event_id = $2
                             AND l.source_record_id = sr.id)
               OR sr.id = ANY($3::uuid[]) )
          ORDER BY sr.created_at ASC, sr.id ASC",
    )
    .bind(tenant_id)
    .bind(event_id)
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;

    let mut out = Vec::with_capacity(records.len());
    for record in &records {
        let record_id: Uuid = record.get("id");
        let version = sqlx::query(
            "SELECT id, version, occurred_at, ingested_at, payload, payload_hash
               FROM source_record_versions
              WHERE tenant_id = $1 AND source_record_id = $2
              ORDER BY version DESC LIMIT 1",
        )
        .bind(tenant_id)
        .bind(record_id)
        .fetch_optional(&mut **tx)
        .await?;

        if let Some(version) = version {
            out.push(LinkedEvidence {
                record_id,
                version_id: version.get("id"),
                version: version.get("version"),
                occurred_at: version.get("occurred_at"),
                ingested_at: version.get("ingested_at"),
                payload: version.get("payload"),
                payload_hash: version.get("payload_hash"),
            });
        }
    }

    Ok(out)
}

/// A supplier certificate of analysis is not an enterprise test.
fn is_supplier_coa(payload: &Value) -> bool {
    payload.get("evidence_kind").and_then(Value::as_str) == Some("SUPPLIER_COA")
}

fn non_empty_text(payload: &Value, key: &str) -> bool {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

fn observation_status(payload: &Value) -> InspectionStatus {
    payload
        .get("status")
        .and_then(Value::as_str)
        .and_then(InspectionStatus::parse)
        .unwrap_or(InspectionStatus::Unreviewed)
}

/// A retest may only resolve an earlier blocking observation when it names that
/// observation and carries both a reason and an approval. Otherwise the earlier
/// failure still stands: a passing retest never covers an initial failure.
fn resolves_earlier_failure(latest: &LinkedEvidence, blocking: &LinkedEvidence) -> bool {
    let names_the_failure = latest
        .payload
        .get("retest_of")
        .and_then(Value::as_str)
        .and_then(|raw| Uuid::parse_str(raw).ok())
        == Some(blocking.record_id);
    names_the_failure
        && non_empty_text(&latest.payload, "retest_reason")
        && non_empty_text(&latest.payload, "approved_by")
}

/// The required tests implied by the linked source evidence.
///
/// The initial test, the retest, the retest reason, the approval and the
/// original file are kept as separate records; a supplier COA never replaces an
/// enterprise test, and a passing retest never covers an initial failure.
fn required_tests(evidence: &[LinkedEvidence]) -> Vec<TestRequirement> {
    let mut by_code: Vec<(String, Vec<LinkedEvidence>)> = Vec::new();

    for item in evidence {
        let Some(test_code) = item.payload.get("test_code").and_then(Value::as_str) else {
            continue;
        };
        let test_code = test_code.to_string();
        match by_code.iter_mut().find(|(code, _)| *code == test_code) {
            Some((_, observations)) => observations.push(item.clone()),
            None => by_code.push((test_code, vec![item.clone()])),
        }
    }

    by_code
        .into_iter()
        .map(|(test_code, observations)| {
            let mut enterprise: Vec<&LinkedEvidence> = observations
                .iter()
                .filter(|item| !is_supplier_coa(&item.payload))
                .collect();
            enterprise.sort_by_key(|item| (item.occurred_at, item.ingested_at, item.version));

            let status = match enterprise.split_last() {
                // A supplier COA never satisfies a required test.
                None => InspectionStatus::Missing,
                Some((latest, earlier)) => {
                    let latest_status = observation_status(&latest.payload);
                    let blocking = earlier
                        .iter()
                        .rev()
                        .find(|item| observation_status(&item.payload) != InspectionStatus::Normal);
                    match blocking {
                        Some(blocking)
                            if latest_status == InspectionStatus::Normal
                                && !resolves_earlier_failure(latest, blocking) =>
                        {
                            observation_status(&blocking.payload)
                        }
                        _ => latest_status,
                    }
                }
            };

            let sample = observations.last().expect("at least one observation");
            TestRequirement {
                test_code,
                status,
                spec_version: sample
                    .payload
                    .get("spec_version")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                sample_ref: sample
                    .payload
                    .get("sample_ref")
                    .and_then(Value::as_str)
                    .map(|value| value.to_string()),
                reviewed_by: None,
            }
        })
        .collect()
}

async fn containment_summaries(
    tx: &mut Tx,
    tenant_id: Uuid,
    event_id: Uuid,
) -> ApiResult<Vec<ContainmentSummary>> {
    let rows = sqlx::query(
        "SELECT id, status, hold_reason FROM containment_actions
          WHERE tenant_id = $1 AND event_id = $2 ORDER BY requested_at ASC",
    )
    .bind(tenant_id)
    .bind(event_id)
    .fetch_all(&mut **tx)
    .await?;

    Ok(rows
        .iter()
        .map(|row| ContainmentSummary {
            action_id: row.get("id"),
            state: ContainmentState::parse(row.get::<String, _>("status").as_str())
                .unwrap_or(ContainmentState::Pending),
            hold_reason: row.get("hold_reason"),
        })
        .collect())
}

async fn capa_summary(
    tx: &mut Tx,
    tenant_id: Uuid,
    event_id: Uuid,
) -> ApiResult<Option<(CapaSummary, bool)>> {
    let row = sqlx::query(
        "SELECT id, status, effectiveness_reviewed_at FROM capas
          WHERE tenant_id = $1 AND event_id = $2 ORDER BY created_at DESC LIMIT 1",
    )
    .bind(tenant_id)
    .bind(event_id)
    .fetch_optional(&mut **tx)
    .await?;

    Ok(row.map(|row| {
        let status = row.get::<String, _>("status");
        (
            CapaSummary {
                capa_id: row.get("id"),
                status: CapaState::parse(&status).unwrap_or(CapaState::InProgress),
            },
            row.get::<Option<DateTime<Utc>>, _>("effectiveness_reviewed_at")
                .is_some(),
        )
    }))
}

/// The source systems this event depends on.
async fn linked_source_systems(
    tx: &mut Tx,
    tenant_id: Uuid,
    event_id: Uuid,
    source_refs: &Value,
) -> ApiResult<Vec<String>> {
    let ids = source_ref_ids(source_refs);
    let rows = sqlx::query(
        "SELECT DISTINCT sr.source_system
           FROM source_records sr
          WHERE sr.tenant_id = $1
            AND ( sr.object_id = $2
               OR EXISTS (SELECT 1 FROM quality_event_source_links l
                           WHERE l.tenant_id = $1
                             AND l.event_id = $2
                             AND l.source_record_id = sr.id)
               OR sr.id = ANY($3::uuid[]) )
          ORDER BY sr.source_system ASC",
    )
    .bind(tenant_id)
    .bind(event_id)
    .bind(&ids)
    .fetch_all(&mut **tx)
    .await?;

    Ok(rows
        .iter()
        .map(|row| row.get::<String, _>("source_system"))
        .collect())
}

/// Runs the kernel closure assessment for one event.
pub async fn closure_assessment(
    tx: &mut Tx,
    tenant_id: Uuid,
    event_id: Uuid,
    source_refs: &Value,
) -> ApiResult<ClosureAssessment> {
    let evidence = linked_evidence(tx, tenant_id, event_id, source_refs).await?;
    let containment = containment_summaries(tx, tenant_id, event_id).await?;
    let capa = capa_summary(tx, tenant_id, event_id).await?;
    let systems = linked_source_systems(tx, tenant_id, event_id, source_refs).await?;
    let as_of = Utc::now();
    let source_sync =
        crate::routes::sync::source_sync_health(tx, tenant_id, &systems, as_of).await?;

    let input = ClosureInput {
        tests: required_tests(&evidence),
        evidence: evidence
            .iter()
            .map(|item| EvidenceFreshness {
                evidence_id: item.version_id,
                captured_at: item.occurred_at,
                max_age_seconds: MAX_EVIDENCE_AGE_SECONDS,
                required: true,
            })
            .collect(),
        containment,
        capa: capa.as_ref().map(|(summary, _)| summary.clone()),
        effectiveness_reviewed: capa
            .as_ref()
            .map(|(_, reviewed)| *reviewed)
            .unwrap_or(false),
        source_sync,
        as_of,
    };

    Ok(assess_closure(&input))
}

async fn transition_context(
    tx: &mut Tx,
    tenant_id: Uuid,
    event_id: Uuid,
    closure_blockers: Vec<ClosureBlocker>,
    signature_present: bool,
) -> ApiResult<TransitionContext> {
    let containment = containment_summaries(tx, tenant_id, event_id).await?;
    let capa = capa_summary(tx, tenant_id, event_id).await?;

    let count = |state: ContainmentState| {
        containment
            .iter()
            .filter(|item| item.state == state)
            .count() as i64
    };

    let capa_effective = capa.as_ref().map(|(summary, _)| match summary.status {
        CapaState::Effective => Some(true),
        CapaState::Ineffective | CapaState::Reopened => Some(false),
        _ => None,
    });

    Ok(TransitionContext {
        pending_containment: count(ContainmentState::Pending),
        acknowledged_containment: count(ContainmentState::Acknowledged),
        verified_containment: count(ContainmentState::Verified),
        failed_containment: count(ContainmentState::Failed),
        has_capa: capa.is_some(),
        capa_effective: capa_effective.flatten(),
        effectiveness_reviewed: capa
            .as_ref()
            .map(|(_, reviewed)| *reviewed)
            .unwrap_or(false),
        closure_blockers,
        signature_present,
    })
}

// ------------------------------------------------------------------ rendering

/// The single wire shape used by both `GET /events/{id}` and `GET /events`.
pub fn event_json(row: &sqlx::postgres::PgRow, closure: &ClosureAssessment) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "biz_code": row.get::<String, _>("event_no"),
        "title": row.get::<String, _>("title"),
        "description": row.get::<String, _>("description"),
        "severity": row.get::<String, _>("severity"),
        "status": row.get::<String, _>("status"),
        "version": row.get::<i32, _>("version"),
        "origin": row.get::<String, _>("origin"),
        "created_by_kind": row.get::<String, _>("created_by_kind"),
        "trait_ref": row.get::<Option<String>, _>("trait_ref"),
        "trait_payload": row.get::<Option<Value>, _>("trait_payload"),
        "citations": row.get::<Value, _>("citations"),
        "source_refs": row.get::<Value, _>("source_refs"),
        "subject_ref": row.get::<Option<String>, _>("subject_ref"),
        "subject_actor_id": row.get::<Option<Uuid>, _>("subject_actor_id"),
        "closure_assessment": {
            "is_clear": closure.is_clear(),
            "blockers": closure
                .blockers
                .iter()
                .map(blocker_json)
                .collect::<Vec<_>>(),
        },
        "closed_at": row.get::<Option<DateTime<Utc>>, _>("closed_at"),
    })
}

fn event_snapshot(row: &sqlx::postgres::PgRow) -> Value {
    json!({
        "id": row.get::<Uuid, _>("id"),
        "biz_code": row.get::<String, _>("event_no"),
        "title": row.get::<String, _>("title"),
        "description": row.get::<String, _>("description"),
        "severity": row.get::<String, _>("severity"),
        "status": row.get::<String, _>("status"),
        "version": row.get::<i32, _>("version"),
        "origin": row.get::<String, _>("origin"),
        "created_by_kind": row.get::<String, _>("created_by_kind"),
        "trait_ref": row.get::<Option<String>, _>("trait_ref"),
        "trait_payload": row.get::<Option<Value>, _>("trait_payload"),
        "citations": row.get::<Value, _>("citations"),
        "source_refs": row.get::<Value, _>("source_refs"),
    })
}

fn record_digest(snapshot: &Value) -> String {
    digest_value(snapshot).unwrap_or_else(|_| {
        let rendered = serde_json::to_string(snapshot).unwrap_or_default();
        sm3_hex(rendered.as_bytes())
    })
}

fn fsm_error(error: &FsmError) -> ApiError {
    match error {
        FsmError::Gate(denial) => denial_error(denial),
        FsmError::GuardFailed { .. } => {
            ApiError::conflict("TRANSITION_GUARD_FAILED", error.message())
        }
        FsmError::IllegalTransition { .. } => {
            ApiError::conflict("ILLEGAL_TRANSITION", error.message())
        }
    }
}

// ------------------------------------------------------------------- G1 draft

/// An agent draft is only accepted together with the evidence of the
/// generation behind it: model version, prompt version, input and the slices
/// it was given.
fn parse_ai_generation(payload: &Value) -> ApiResult<AiGeneration> {
    let raw = field(payload, "ai_generation").ok_or_else(|| {
        ApiError::unprocessable(
            "AI_GENERATION_EVIDENCE_REQUIRED",
            "an agent draft must record the model version, prompt version, input and retrieved slices of its generation",
        )
    })?;
    let generation: AiGeneration = serde_json::from_value(raw.clone()).map_err(|error| {
        ApiError::validation(format!(
            "`ai_generation` is not a generation record: {error}"
        ))
    })?;
    validate_ai_generation(&generation)
        .map_err(|error| ApiError::unprocessable(error.as_str(), error.message()))?;
    Ok(generation)
}

/// `POST /api/v1/events/drafts`
pub async fn create_draft(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(&state, Action::CreateAiDraft, Some("QUALITY_EVENT"), None)
        .await?;

    let title = req_str(&payload, "title")?;
    let description = opt_str(&payload, "description").unwrap_or_default();
    let severity = req_str(&payload, "severity")?;
    let site_id = req_str(&payload, "site_id")?;
    let trait_ref = opt_str(&payload, "trait_ref");
    let trait_payload = field(&payload, "trait_payload").cloned();
    let citations = parse_citations(&payload, "citations")?;
    let source_refs = field(&payload, "source_refs")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let is_dry_run = dry_run(&payload);

    match (trait_ref.as_deref(), trait_payload.as_ref()) {
        (Some(name), Some(value)) => {
            validate_trait_payload(name, value)
                .map_err(|error| ApiError::unprocessable(error.code(), error.message()))?;
        }
        (Some(_), None) => {
            return Err(ApiError::validation(
                "`trait_payload` is required when `trait_ref` is supplied",
            ))
        }
        (None, Some(_)) => {
            return Err(ApiError::validation(
                "`trait_ref` is required when `trait_payload` is supplied",
            ))
        }
        (None, None) => {}
    }

    let event_id = Uuid::new_v4();
    let event_no = business_code("QE");
    let citations_json = serde_json::to_value(&citations)
        .map_err(|error| ApiError::internal(format!("citations are not serialisable: {error}")))?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;

    // Citations must resolve to an existing, applicable version of this tenant.
    let documents = sqlx::query(
        "SELECT id, version, applicable, applicable_from, applicable_until
           FROM controlled_documents WHERE tenant_id = $1",
    )
    .bind(ctx.tenant_id())
    .fetch_all(&mut *tx)
    .await?;

    let index = CitationIndex::new(
        documents
            .iter()
            .map(|row| ResolvableRef {
                ref_type: RefType::ControlledDocument,
                ref_id: row.get("id"),
                version: row.get("version"),
                applicable: row.get("applicable"),
                applicable_from: row.get("applicable_from"),
                applicable_until: row.get("applicable_until"),
                tenant_id: ctx.tenant_id(),
            })
            .collect(),
    );

    let check = validate_citations(ctx.tenant_id(), &citations, &index, Utc::now())
        .map_err(|error| ApiError::unprocessable(error.code(), error.message()))?;

    let generation = parse_ai_generation(&payload)?;

    let closure = closure_assessment(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;

    if is_dry_run {
        let preview = json!({
            "id": event_id,
            "biz_code": event_no,
            "title": title,
            "description": description,
            "severity": severity,
            "status": EventState::AiDrafted.as_str(),
            "version": 1,
            "origin": "AI_DRAFTED",
            "created_by_kind": ctx.actor_kind(),
            "trait_ref": trait_ref,
            "trait_payload": trait_payload,
            "citations": citations_json,
            "source_refs": source_refs,
            "closure_assessment": {
                "is_clear": closure.is_clear(),
                "blockers": closure.blockers.iter().map(blocker_json).collect::<Vec<_>>(),
            },
            "closed_at": Value::Null,
            "dry_run": true,
            "citation_check": {
                "count": check.count,
                "resolved": check.resolved,
                "note": check.note,
            },
        });
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, preview));
    }

    sqlx::query(
        "INSERT INTO quality_events
            (id, tenant_id, event_no, title, description, severity, status, origin, site_id,
             trait_ref, trait_payload, citations, source_refs,
             created_by_actor_id, created_by_kind, version)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,1)",
    )
    .bind(event_id)
    .bind(ctx.tenant_id())
    .bind(&event_no)
    .bind(&title)
    .bind(&description)
    .bind(&severity)
    .bind(EventState::AiDrafted.as_str())
    .bind("AI_DRAFTED")
    .bind(&site_id)
    .bind(&trait_ref)
    .bind(&trait_payload)
    .bind(&citations_json)
    .bind(&source_refs)
    .bind(ctx.actor_id())
    .bind(ctx.actor_kind())
    .execute(&mut *tx)
    .await?;

    let generation_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO ai_generations
            (id, tenant_id, event_id, actor_id, actor_kind, model, prompt_version, input, rag_slices)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(generation_id)
    .bind(ctx.tenant_id())
    .bind(event_id)
    .bind(ctx.actor_id())
    .bind(ctx.actor_kind())
    .bind(&generation.model)
    .bind(&generation.prompt_version)
    .bind(&generation.input)
    .bind(
        serde_json::to_value(&generation.rag_slices)
            .map_err(|error| ApiError::internal(format!("rag slices are not serialisable: {error}")))?,
    )
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "QUALITY_EVENT_AI_DRAFTED",
            "QUALITY",
            json!({
                "event_no": event_no,
                "title": title,
                "severity": severity,
                "site_id": site_id,
                "trait_ref": trait_ref,
                "citation_count": check.count,
                "citation_resolved": check.resolved,
                "citation_note": CITATION_NOT_PROOF_NOTE,
                "ai_generation_id": generation_id,
                "model": generation.model,
                "prompt_version": generation.prompt_version,
                "rag_slice_count": generation.rag_slices.len(),
            }),
        )
        .object("QUALITY_EVENT", event_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.quality_event.ai_drafted",
            ctx.tenant_id(),
            &event_id.to_string(),
            json!({"event_id": event_id, "event_no": event_no, "status": "AI_DRAFTED"}),
        ),
    )
    .await?;

    let row = load_event(&mut tx, ctx.tenant_id(), event_id).await?;
    let rendered = event_json(&row, &closure);
    tx.commit().await?;

    Ok(json_response(StatusCode::CREATED, rendered))
}

// ------------------------------------------------------- deterministic event

/// `POST /api/v1/events/from-source`
pub async fn create_from_source(
    State(state): State<AppState>,
    ctx: ReqCtx,
    body: Bytes,
) -> ApiResult<Response> {
    let payload = parse_body(&body)?;
    ctx.authorize(
        &state,
        Action::RecordSourceFact,
        Some("QUALITY_EVENT"),
        None,
    )
    .await?;

    let source_record_id = crate::routes::req_uuid(&payload, "source_record_id")?;
    let rule_id = req_str(&payload, "rule_id")?;
    let severity = req_str(&payload, "severity")?;
    let title = req_str(&payload, "title")?;
    let description = opt_str(&payload, "description").unwrap_or_default();
    let is_dry_run = dry_run(&payload);

    let rule = rules::rule(&rule_id).ok_or_else(|| {
        ApiError::unprocessable(
            "RULE_NOT_FOUND",
            format!("rule {rule_id} is not a registered deterministic rule"),
        )
    })?;

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;

    let record = sqlx::query("SELECT * FROM source_records WHERE tenant_id = $1 AND id = $2")
        .bind(ctx.tenant_id())
        .bind(source_record_id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| {
            ApiError::not_found(
                "SOURCE_RECORD_NOT_FOUND",
                "the source record does not exist",
            )
        })?;

    let source_system: String = record.get("source_system");
    let site_id: String = record.get("site_id");
    let current_version: i32 = record.get("current_version");

    if !rule
        .source_systems
        .iter()
        .any(|system| *system == source_system)
    {
        tx.rollback().await.ok();
        return Err(ApiError::unprocessable(
            "RULE_SOURCE_SYSTEM_MISMATCH",
            format!("rule {rule_id} does not apply to source system {source_system}"),
        ));
    }

    let latest = sqlx::query(
        "SELECT payload FROM source_record_versions
          WHERE tenant_id = $1 AND source_record_id = $2
          ORDER BY version DESC LIMIT 1",
    )
    .bind(ctx.tenant_id())
    .bind(source_record_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        ApiError::not_found(
            "SOURCE_RECORD_VERSION_NOT_FOUND",
            "the source record has no version",
        )
    })?;
    let latest_payload: Value = latest.get("payload");

    let matched = (rule.evaluate)(&latest_payload);

    if !matched && !is_dry_run {
        tx.rollback().await.ok();
        return Err(ApiError::unprocessable(
            "RULE_NOT_MATCHED",
            format!("rule {rule_id} does not match the latest version of this source record"),
        ));
    }

    // The source record may name the person the fact is about; the event records
    // it as given. Only the kernel decides whether a finding blocks approvals.
    let (subject_ref, subject_actor_id) =
        resolve_subject(&mut tx, ctx.tenant_id(), &latest_payload).await?;

    let event_id = Uuid::new_v4();
    let event_no = business_code("QE");
    let source_refs = json!([{
        "ref_type": "SOURCE_RECORD_VERSION",
        "ref_id": source_record_id,
        "version": current_version.to_string(),
    }]);

    let closure = closure_assessment(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;

    if is_dry_run {
        let preview = json!({
            "id": event_id,
            "biz_code": event_no,
            "title": title,
            "description": description,
            "severity": severity,
            "status": EventState::Open.as_str(),
            "version": 1,
            "origin": "DETERMINISTIC_RULE",
            "created_by_kind": ctx.actor_kind(),
            "trait_ref": Value::Null,
            "trait_payload": Value::Null,
            "citations": json!([]),
            "source_refs": source_refs,
            "subject_ref": subject_ref,
            "subject_actor_id": subject_actor_id,
            "closure_assessment": {
                "is_clear": closure.is_clear(),
                "blockers": closure.blockers.iter().map(blocker_json).collect::<Vec<_>>(),
            },
            "closed_at": Value::Null,
            "rule_id": rule_id,
            "rule_matched": matched,
            "dry_run": true,
        });
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, preview));
    }

    sqlx::query(
        "INSERT INTO quality_events
            (id, tenant_id, event_no, title, description, severity, status, origin, site_id,
             rule_id, citations, source_refs, created_by_actor_id, created_by_kind, version,
             subject_ref, subject_actor_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,1,$15,$16)",
    )
    .bind(event_id)
    .bind(ctx.tenant_id())
    .bind(&event_no)
    .bind(&title)
    .bind(&description)
    .bind(&severity)
    .bind(EventState::Open.as_str())
    .bind("DETERMINISTIC_RULE")
    .bind(&site_id)
    .bind(rule.id)
    .bind(json!([]))
    .bind(&source_refs)
    .bind(ctx.actor_id())
    .bind(ctx.actor_kind())
    .bind(&subject_ref)
    .bind(subject_actor_id)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO quality_event_source_links
            (tenant_id, event_id, source_record_id, link_reason)
         VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
    )
    .bind(ctx.tenant_id())
    .bind(event_id)
    .bind(source_record_id)
    .bind("DETERMINISTIC_RULE")
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "QUALITY_EVENT_CREATED",
            "QUALITY",
            json!({
                "event_no": event_no,
                "rule_id": rule.id,
                "rule_matched": matched,
                "source_record_id": source_record_id,
                "source_version": current_version,
                "severity": severity,
                "title": title,
                "subject_ref": subject_ref,
                "subject_actor_id": subject_actor_id,
            }),
        )
        .object("QUALITY_EVENT", event_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.quality_event.created",
            ctx.tenant_id(),
            &event_id.to_string(),
            json!({
                "event_id": event_id,
                "event_no": event_no,
                "rule_id": rule.id,
                "rule_matched": matched,
                "status": "OPEN",
            }),
        ),
    )
    .await?;

    let row = load_event(&mut tx, ctx.tenant_id(), event_id).await?;
    let mut rendered = event_json(&row, &closure);
    rendered["rule_id"] = json!(rule.id);
    rendered["rule_matched"] = json!(matched);
    tx.commit().await?;

    Ok(json_response(StatusCode::CREATED, rendered))
}

// ---------------------------------------------------------------------- reads

/// `GET /api/v1/events/{id}`
pub async fn event_detail(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let event_id = parse_uuid(&id, "id")?;
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_event(&mut tx, ctx.tenant_id(), event_id).await?;
    let source_refs: Value = row.get("source_refs");
    let closure = closure_assessment(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;
    let rendered = event_json(&row, &closure);
    tx.commit().await?;
    Ok(json_response(StatusCode::OK, rendered))
}

/// `GET /api/v1/events/{id}/ai-generation`
///
/// The evidence an agent generation left behind, read back exactly as stored
/// so an audit can replay what was actually used. Nothing here runs a model
/// again.
pub async fn event_ai_generation(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    let event_id = parse_uuid(&id, "id")?;
    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = sqlx::query(
        "SELECT id, event_id, actor_id, actor_kind, model, prompt_version, input, rag_slices,
                created_at
           FROM ai_generations
          WHERE tenant_id = $1 AND event_id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(event_id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(|| {
        ApiError::not_found(
            "AI_GENERATION_NOT_FOUND",
            "this quality event has no recorded agent generation",
        )
    })?;
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "id": row.get::<Uuid, _>("id"),
            "event_id": row.get::<Uuid, _>("event_id"),
            "actor_id": row.get::<Uuid, _>("actor_id"),
            "actor_kind": row.get::<String, _>("actor_kind"),
            "model": row.get::<String, _>("model"),
            "prompt_version": row.get::<String, _>("prompt_version"),
            "input": row.get::<String, _>("input"),
            "rag_slices": row.get::<Value, _>("rag_slices"),
            "created_at": row.get::<DateTime<Utc>, _>("created_at"),
        }),
    ))
}

#[derive(Debug, serde::Deserialize, Default)]
pub struct EventsListQuery {
    pub limit: Option<i64>,
    pub site_id: Option<String>,
}

/// `GET /api/v1/events?limit=N&site_id=CODE`
///
/// Tenant and site scoped through row level security and ordered newest first.
/// Every item has exactly the same shape as `GET /api/v1/events/{id}`.
pub async fn list_events(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Query(query): Query<EventsListQuery>,
) -> ApiResult<Response> {
    let limit = LimitQuery { limit: query.limit }.resolved(50, 500);
    let site_filter = query
        .site_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let rows = if let Some(ref site_code) = site_filter {
        sqlx::query(
            "SELECT * FROM quality_events
              WHERE tenant_id = $1 AND site_id = $2
              ORDER BY created_at DESC, id DESC
              LIMIT $3",
        )
        .bind(ctx.tenant_id())
        .bind(site_code)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await?
    } else {
        sqlx::query(
            "SELECT * FROM quality_events
              WHERE tenant_id = $1
              ORDER BY created_at DESC, id DESC
              LIMIT $2",
        )
        .bind(ctx.tenant_id())
        .bind(limit)
        .fetch_all(&mut *tx)
        .await?
    };

    let mut items = Vec::with_capacity(rows.len());
    for row in &rows {
        let event_id: Uuid = row.get("id");
        let source_refs: Value = row.get("source_refs");
        let closure = closure_assessment(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;
        items.push(event_json(row, &closure));
    }
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({ "items": items, "total": items.len() }),
    ))
}

// ------------------------------------------------------------------ revisions

const PATCHABLE: [&str; 9] = [
    "title",
    "description",
    "severity",
    "site_id",
    "trait_ref",
    "trait_payload",
    "citations",
    "source_refs",
    "rule_id",
];

/// `PATCH /api/v1/events/{id}`
pub async fn revise_event(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Response> {
    let event_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    let raw_if_match = headers
        .get(header::IF_MATCH)
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty());
    let Some(raw_if_match) = raw_if_match else {
        return Err(ApiError::precondition_required(
            "PRECONDITION_REQUIRED",
            "a revision must carry an If-Match header with the quoted current version",
        ));
    };
    let expected_version: i64 = raw_if_match
        .trim()
        .trim_matches('"')
        .trim()
        .parse()
        .map_err(|_| {
            ApiError::validation("If-Match must be a quoted integer version, for example \"1\"")
        })?;

    ctx.authorize(
        &state,
        Action::WriteRecord,
        Some("QUALITY_EVENT"),
        Some(event_id),
    )
    .await?;

    let changes = field(&payload, "changes")
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| ApiError::validation("`changes` is required and must be an object"))?;

    for key in changes.keys() {
        if !PATCHABLE.contains(&key.as_str()) {
            return Err(ApiError::validation(format!(
                "`{key}` is not a revisable field"
            )));
        }
    }

    let reason = req_str(&payload, "reason_for_change")?;
    if reason.trim().is_empty() {
        return Err(ApiError::unprocessable(
            "REASON_FOR_CHANGE_REQUIRED",
            "a revision must state a reason for change",
        ));
    }
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_event(&mut tx, ctx.tenant_id(), event_id).await?;

    let current_rule: Option<String> = row.get("rule_id");
    if changes.contains_key("rule_id")
        && qualification::is_blocking_rule(current_rule.as_deref().unwrap_or_default())
    {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "QUALIFICATION_RULE_IMMUTABLE",
            "the rule of a qualification finding may never be rewritten; the block would silently disappear",
        ));
    }

    let current_version = row.get::<i32, _>("version") as i64;
    if current_version != expected_version {
        tx.rollback().await.ok();
        return Err(ApiError::conflict(
            "VERSION_CONFLICT",
            format!(
                "the event is at version {current_version} but If-Match declared {expected_version}"
            ),
        )
        .with_details(json!({
            "current_version": current_version,
            "expected_version": expected_version,
        })));
    }

    let mut title: String = row.get("title");
    let mut description: String = row.get("description");
    let mut severity: String = row.get("severity");
    let mut site_id: String = row.get("site_id");
    let mut trait_ref: Option<String> = row.get("trait_ref");
    let mut trait_payload: Option<Value> = row.get("trait_payload");
    let mut citations: Value = row.get("citations");
    let mut source_refs: Value = row.get("source_refs");
    let mut rule_id: Option<String> = row.get("rule_id");

    let mut diff = serde_json::Map::new();
    for (key, value) in &changes {
        match key.as_str() {
            "title" => {
                let next = value
                    .as_str()
                    .ok_or_else(|| ApiError::validation("`title` must be a string"))?
                    .to_string();
                diff.insert(key.clone(), json!({"from": title, "to": next}));
                title = next;
            }
            "description" => {
                let next = value
                    .as_str()
                    .ok_or_else(|| ApiError::validation("`description` must be a string"))?
                    .to_string();
                diff.insert(key.clone(), json!({"from": description, "to": next}));
                description = next;
            }
            "severity" => {
                let next = value
                    .as_str()
                    .ok_or_else(|| ApiError::validation("`severity` must be a string"))?
                    .to_string();
                diff.insert(key.clone(), json!({"from": severity, "to": next}));
                severity = next;
            }
            "site_id" => {
                let next = value
                    .as_str()
                    .ok_or_else(|| ApiError::validation("`site_id` must be a string"))?
                    .to_string();
                diff.insert(key.clone(), json!({"from": site_id, "to": next}));
                site_id = next;
            }
            "rule_id" => {
                let next = value.as_str().map(|raw| raw.to_string());
                diff.insert(key.clone(), json!({"from": rule_id, "to": next}));
                rule_id = next;
            }
            "trait_ref" => {
                let next = value.as_str().map(|raw| raw.to_string());
                diff.insert(key.clone(), json!({"from": trait_ref, "to": next}));
                trait_ref = next;
            }
            "trait_payload" => {
                let next = value.clone();
                diff.insert(key.clone(), json!({"from": trait_payload, "to": next}));
                trait_payload = Some(next);
            }
            "citations" => {
                let next = value.clone();
                diff.insert(key.clone(), json!({"from": citations, "to": next}));
                citations = next;
            }
            "source_refs" => {
                let next = value.clone();
                diff.insert(key.clone(), json!({"from": source_refs, "to": next}));
                source_refs = next;
            }
            _ => unreachable!("validated against PATCHABLE"),
        }
    }

    if let (Some(name), Some(value)) = (trait_ref.as_deref(), trait_payload.as_ref()) {
        validate_trait_payload(name, value)
            .map_err(|error| ApiError::unprocessable(error.code(), error.message()))?;
    }

    let new_version = current_version + 1;
    let diff_value = Value::Object(diff);

    if is_dry_run {
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "id": event_id,
                "version": new_version,
                "diff": diff_value,
                "reason_for_change": reason,
                "dry_run": true,
            }),
        ));
    }

    sqlx::query(
        "UPDATE quality_events
            SET title = $3, description = $4, severity = $5, site_id = $6,
                trait_ref = $7, trait_payload = $8, citations = $9, source_refs = $10,
                rule_id = $11, version = $12, updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(event_id)
    .bind(&title)
    .bind(&description)
    .bind(&severity)
    .bind(&site_id)
    .bind(&trait_ref)
    .bind(&trait_payload)
    .bind(&citations)
    .bind(&source_refs)
    .bind(&rule_id)
    .bind(new_version as i32)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO event_revisions
            (id, tenant_id, event_id, version_from, version_to, reason_for_change, diff, actor_id)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.tenant_id())
    .bind(event_id)
    .bind(current_version as i32)
    .bind(new_version as i32)
    .bind(&reason)
    .bind(&diff_value)
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "QUALITY_EVENT_REVISED",
            "QUALITY",
            json!({
                "diff": diff_value,
                "reason_for_change": reason,
                "version_from": current_version,
                "version_to": new_version,
            }),
        )
        .object("QUALITY_EVENT", event_id)
        .request(ctx.request_id),
    )
    .await?;

    let row = load_event(&mut tx, ctx.tenant_id(), event_id).await?;
    let closure = closure_assessment(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;
    let mut rendered = event_json(&row, &closure);
    rendered["diff"] = diff_value;
    rendered["reason_for_change"] = json!(reason);
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, rendered))
}

// ---------------------------------------------------------------- transitions

/// `POST /api/v1/events/{id}/transition`
pub async fn transition_event(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let event_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    let to_raw = req_str(&payload, "to_state")?;
    let to_state = EventState::parse(&to_raw).ok_or_else(|| {
        ApiError::validation(format!("`{to_raw}` is not a known quality event state"))
    })?;
    let reason = req_str(&payload, "reason")?;
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_event(&mut tx, ctx.tenant_id(), event_id).await?;
    let status: String = row.get("status");
    let from = EventState::parse(&status).ok_or_else(|| {
        ApiError::internal(format!("the stored event state {status} is not known"))
    })?;
    let source_refs: Value = row.get("source_refs");

    if matches!(to_state, EventState::Closed | EventState::Cancelled) {
        if let Err(error) = assert_not_self_resolution(&row, ctx.actor_id()) {
            tx.rollback().await.ok();
            security_audit(
                &state,
                &ctx,
                "SECURITY_QUALIFICATION_SELF_RESOLUTION",
                Some("QUALITY_EVENT"),
                Some(event_id),
                json!({"to_state": to_state.as_str()}),
            )
            .await;
            return Err(error);
        }
    }

    let closure = closure_assessment(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;
    let context = transition_context(
        &mut tx,
        ctx.tenant_id(),
        event_id,
        closure.blockers.clone(),
        false,
    )
    .await?;

    if let Err(error) = check_transition(ctx.actor(), from, to_state, &context) {
        tx.rollback().await.ok();
        if let FsmError::Gate(denial) = &error {
            if denial.requires_security_audit() {
                security_audit(
                    &state,
                    &ctx,
                    "SECURITY_AGENT_G3_REJECTED",
                    Some("QUALITY_EVENT"),
                    Some(event_id),
                    json!({
                        "action": "TRANSITION",
                        "from": from.as_str(),
                        "to": to_state.as_str(),
                        "reason": denial.message(),
                    }),
                )
                .await;
            }
        }
        return Err(fsm_error(&error));
    }

    if is_dry_run {
        let mut rendered = event_json(&row, &closure);
        rendered["dry_run"] = json!(true);
        rendered["planned_state"] = json!(to_state.as_str());
        tx.rollback().await.ok();
        return Ok(json_response(StatusCode::OK, rendered));
    }

    sqlx::query(
        "UPDATE quality_events
            SET status = $3,
                closed_at = CASE WHEN $3 = 'CLOSED' THEN now() ELSE closed_at END,
                updated_at = now()
          WHERE tenant_id = $1 AND id = $2",
    )
    .bind(ctx.tenant_id())
    .bind(event_id)
    .bind(to_state.as_str())
    .execute(&mut *tx)
    .await?;

    append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "QUALITY_EVENT_TRANSITIONED",
            "QUALITY",
            json!({
                "from": from.as_str(),
                "to": to_state.as_str(),
                "reason": reason,
            }),
        )
        .object("QUALITY_EVENT", event_id)
        .request(ctx.request_id),
    )
    .await?;

    insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.quality_event.transitioned",
            ctx.tenant_id(),
            &event_id.to_string(),
            json!({
                "event_id": event_id,
                "from": from.as_str(),
                "to": to_state.as_str(),
            }),
        ),
    )
    .await?;

    let row = load_event(&mut tx, ctx.tenant_id(), event_id).await?;
    let closure = closure_assessment(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;
    let rendered = event_json(&row, &closure);
    tx.commit().await?;

    Ok(json_response(StatusCode::OK, rendered))
}

// --------------------------------------------------------- electronic signature

/// `POST /api/v1/events/{id}/esign`
///
/// Human only. The signature, its audit record, the evidence snapshots, the
/// optional state change and the Outbox message commit in one transaction.
pub async fn esign_event(
    State(state): State<AppState>,
    ctx: ReqCtx,
    Path(id): Path<String>,
    body: Bytes,
) -> ApiResult<Response> {
    let event_id = parse_uuid(&id, "id")?;
    let payload = parse_body(&body)?;

    // G3 first: an agent is rejected and security audited before anything else.
    ctx.authorize(&state, Action::Sign, Some("QUALITY_EVENT"), Some(event_id))
        .await?;

    let password = req_str(&payload, "password")?;
    verify_actor_password(&state, ctx.tenant_id(), ctx.actor_id(), &password).await?;

    let meaning_raw = req_str(&payload, "signing_meaning")?;
    let meaning = SigningMeaning::parse(&meaning_raw).ok_or_else(|| {
        ApiError::validation(format!("`{meaning_raw}` is not a known signing meaning"))
    })?;

    let to_state = match opt_str(&payload, "to_state") {
        Some(raw) => Some(EventState::parse(&raw).ok_or_else(|| {
            ApiError::validation(format!("`{raw}` is not a known quality event state"))
        })?),
        None => None,
    };
    let is_dry_run = dry_run(&payload);

    let mut tx = begin_tenant(state.pool(), ctx.tenant_id()).await?;
    let row = load_event(&mut tx, ctx.tenant_id(), event_id).await?;
    let status: String = row.get("status");
    let from = EventState::parse(&status).ok_or_else(|| {
        ApiError::internal(format!("the stored event state {status} is not known"))
    })?;
    let version = row.get::<i32, _>("version") as i64;
    let source_refs: Value = row.get("source_refs");

    let closure = closure_assessment(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;
    let evidence = linked_evidence(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;

    if let Some(target) = to_state {
        if matches!(target, EventState::Closed | EventState::Cancelled) {
            if let Err(error) = assert_not_self_resolution(&row, ctx.actor_id()) {
                tx.rollback().await.ok();
                security_audit(
                    &state,
                    &ctx,
                    "SECURITY_QUALIFICATION_SELF_RESOLUTION",
                    Some("QUALITY_EVENT"),
                    Some(event_id),
                    json!({"to_state": target.as_str()}),
                )
                .await;
                return Err(error);
            }
        }

        if target == EventState::Closed && !closure.is_clear() {
            tx.rollback().await.ok();
            return Err(ApiError::conflict(
                "CLOSURE_BLOCKED",
                "closure is blocked; every blocker must be cleared first",
            )
            .with_details(json!({
                "blockers": closure.blockers.iter().map(blocker_json).collect::<Vec<_>>(),
            })));
        }

        let context = transition_context(
            &mut tx,
            ctx.tenant_id(),
            event_id,
            closure.blockers.clone(),
            true,
        )
        .await?;

        if let Err(error) = check_transition(ctx.actor(), from, target, &context) {
            tx.rollback().await.ok();
            if let FsmError::Gate(denial) = &error {
                if denial.requires_security_audit() {
                    security_audit(
                        &state,
                        &ctx,
                        "SECURITY_AGENT_G3_REJECTED",
                        Some("QUALITY_EVENT"),
                        Some(event_id),
                        json!({
                            "action": "SIGN",
                            "reason": denial.message(),
                        }),
                    )
                    .await;
                }
            }
            return Err(fsm_error(&error));
        }
    }

    let snapshot = event_snapshot(&row);
    let digest = record_digest(&snapshot);
    let signature = Signature::human(ctx.actor_id(), meaning, version, digest.clone());
    let signature_id = Uuid::new_v4();
    let signed_at = Utc::now();
    let planned_outbox = Uuid::new_v4();

    if is_dry_run {
        let mut rendered = event_json(&row, &closure);
        rendered["dry_run"] = json!(true);
        tx.rollback().await.ok();
        return Ok(json_response(
            StatusCode::OK,
            json!({
                "event": rendered,
                "signature": {
                    "id": signature_id,
                    "object_type": "QUALITY_EVENT",
                    "object_id": event_id,
                    "object_version": signature.object_version,
                    "signer_actor_id": signature.signer_actor_id,
                    "signer_kind": signature.signer_kind,
                    "signing_meaning": signature.signing_meaning.as_str(),
                    "record_digest": signature.record_digest,
                    "signed_at": signed_at,
                },
                "outbox_message_id": planned_outbox,
                "dry_run": true,
            }),
        ));
    }

    let audit_record_id = append_audit(
        &mut tx,
        AuditParams::new(
            ctx.tenant_id(),
            ctx.actor_kind(),
            ctx.actor_id(),
            "SIGNATURE_RECORDED",
            "SIGNATURE",
            json!({
                "signing_meaning": signature.signing_meaning.as_str(),
                "object_type": "QUALITY_EVENT",
                "object_version": signature.object_version,
                "record_digest": signature.record_digest,
                "signer_actor_id": signature.signer_actor_id,
                "signer_kind": signature.signer_kind,
            }),
        )
        .object("QUALITY_EVENT", event_id)
        .request(ctx.request_id),
    )
    .await?;

    sqlx::query(
        "INSERT INTO signatures
            (id, tenant_id, object_type, object_id, object_version, signer_actor_id,
             signer_kind, signing_meaning, record_digest, audit_record_id, request_id, signed_at)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)",
    )
    .bind(signature_id)
    .bind(ctx.tenant_id())
    .bind("QUALITY_EVENT")
    .bind(event_id)
    .bind(signature.object_version as i32)
    .bind(signature.signer_actor_id)
    .bind(signature.signer_kind)
    .bind(signature.signing_meaning.as_str())
    .bind(&signature.record_digest)
    .bind(audit_record_id)
    .bind(ctx.request_id)
    .bind(signed_at)
    .execute(&mut *tx)
    .await?;

    // Immutable evidence snapshots taken at signing time.
    sqlx::query(
        "INSERT INTO evidence_snapshots
            (id, tenant_id, object_type, object_id, source_record_id, source_record_version,
             payload_hash, payload, signature_id, captured_by_actor_id)
         VALUES ($1,$2,$3,$4,NULL,NULL,$5,$6,$7,$8)",
    )
    .bind(Uuid::new_v4())
    .bind(ctx.tenant_id())
    .bind("QUALITY_EVENT")
    .bind(event_id)
    .bind(&digest)
    .bind(&snapshot)
    .bind(signature_id)
    .bind(ctx.actor_id())
    .execute(&mut *tx)
    .await?;

    for item in &evidence {
        sqlx::query(
            "INSERT INTO evidence_snapshots
                (id, tenant_id, object_type, object_id, source_record_id, source_record_version,
                 payload_hash, payload, signature_id, captured_by_actor_id)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)",
        )
        .bind(Uuid::new_v4())
        .bind(ctx.tenant_id())
        .bind("SOURCE_RECORD_VERSION")
        .bind(item.record_id)
        .bind(item.record_id)
        .bind(item.version)
        .bind(&item.payload_hash)
        .bind(&item.payload)
        .bind(signature_id)
        .bind(ctx.actor_id())
        .execute(&mut *tx)
        .await?;
    }

    if let Some(target) = to_state {
        sqlx::query(
            "UPDATE quality_events
                SET status = $3,
                    closed_at = CASE WHEN $3 = 'CLOSED' THEN now() ELSE closed_at END,
                    updated_at = now()
              WHERE tenant_id = $1 AND id = $2",
        )
        .bind(ctx.tenant_id())
        .bind(event_id)
        .bind(target.as_str())
        .execute(&mut *tx)
        .await?;

        append_audit(
            &mut tx,
            AuditParams::new(
                ctx.tenant_id(),
                ctx.actor_kind(),
                ctx.actor_id(),
                "QUALITY_EVENT_TRANSITIONED",
                "QUALITY",
                json!({
                    "from": from.as_str(),
                    "to": target.as_str(),
                    "reason": "electronic signature",
                    "signature_id": signature_id,
                }),
            )
            .object("QUALITY_EVENT", event_id)
            .request(ctx.request_id),
        )
        .await?;
    }

    let outbox_message_id = insert_outbox(
        &mut tx,
        ctx.tenant_id(),
        cloudevent(
            "qms.quality_event.signed",
            ctx.tenant_id(),
            &event_id.to_string(),
            json!({
                "event_id": event_id,
                "signature_id": signature_id,
                "signing_meaning": signature.signing_meaning.as_str(),
                "object_version": signature.object_version,
                "record_digest": signature.record_digest,
            }),
        ),
    )
    .await?;

    let row = load_event(&mut tx, ctx.tenant_id(), event_id).await?;
    let closure = closure_assessment(&mut tx, ctx.tenant_id(), event_id, &source_refs).await?;
    let rendered_event = event_json(&row, &closure);
    tx.commit().await?;

    Ok(json_response(
        StatusCode::OK,
        json!({
            "event": rendered_event,
            "signature": {
                "id": signature_id,
                "object_type": "QUALITY_EVENT",
                "object_id": event_id,
                "object_version": signature.object_version,
                "signer_actor_id": signature.signer_actor_id,
                "signer_kind": signature.signer_kind,
                "signing_meaning": signature.signing_meaning.as_str(),
                "record_digest": signature.record_digest,
                "audit_record_id": audit_record_id,
                "signed_at": signed_at,
            },
            "outbox_message_id": outbox_message_id,
            "dry_run": false,
        }),
    ))
}
