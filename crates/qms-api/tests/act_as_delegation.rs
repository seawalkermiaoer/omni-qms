//! Real PostgreSQL tests: Act-As delegation.
//!
//! Final plan section 4, permission contract: the contract must fix HUMAN /
//! AGENT / SYSTEM identities, NHI agent identity, Act-As delegation, tenant and
//! site scope and the G0-G3 gates. A delegation is a server-side grant from a
//! human principal to an NHI agent. It may extend bounded G2 record writing
//! and may never unlock G3 signing, protective actions or source-system facts.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};
use uuid::Uuid;

const DELEGATION_HEADER: &str = "X-Act-As-Delegation";

fn draft_body() -> Value {
    json!({
        "title": "Synthetic temperature excursion draft",
        "description": "Agent drafted event for human review",
        "severity": "MAJOR",
        "site_id": "SITE-A",
        "trait_ref": "food.temperature_excursion",
        "trait_payload": {
            "product_ref": "PROD-001",
            "lot_ref": "LOT-2026-0001",
            "measured_value": 92,
            "limit_min": 80,
            "limit_max": 90,
            "unit": "celsius",
            "duration_seconds": 180,
            "instrument_ref": "TEMP-01"
        },
        "citations": [{
            "ref_type": "CONTROLLED_DOCUMENT",
            "ref_id": DOC_EFFECTIVE_ID.to_string(),
            "version": "1.0",
            "quote": "clause 4.2 cold chain limit"
        }],
        "source_refs": [],
        "ai_generation": {
            "model": "qms-drafter-2026-11",
            "prompt_version": "draft-v3",
            "input": "冷链温度曲线 2026-11-01 至 2026-11-03",
            "rag_slices": [{
                "source": "controlled_document:dddd0000-0000-0000-0000-000000000001@1.0",
                "text": "clause 4.2 cold chain limit"
            }]
        },
        "dry_run": false
    })
}

/// An agent draft that a human has already accepted, so the record is a normal
/// OPEN event that a delegated agent may revise.
async fn open_event(app: &TestApp, human: &str) -> (String, i64) {
    let (status, draft) = send(
        app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{draft}");
    let event_id = draft["id"].as_str().expect("event id").to_string();

    let (status, accepted) = send(
        app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(human)
            .idem(&idem_key())
            .body(json!({"to_state": "OPEN", "reason": "reviewed by QA", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{accepted}");
    let version = accepted["version"].as_i64().expect("version");
    (event_id, version)
}

fn grant_body(actions: Value, object_types: Value) -> Value {
    json!({
        "delegate_actor_id": AGENT_ACTOR_ID.to_string(),
        "actions": actions,
        "object_types": object_types,
        "expires_at": "2099-01-01T00:00:00Z",
        "reason": "QA delegates bounded record writing to the drafting agent",
        "dry_run": false
    })
}

async fn grant(app: &TestApp, token: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/delegations")
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn agent_revise(
    app: &TestApp,
    event_id: &str,
    version: i64,
    delegation: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Req::patch(&format!("/api/v1/events/{event_id}"))
        .token(AGENT_TOKEN)
        .idem(&idem_key())
        .if_match(version)
        .body(json!({
            "changes": {"severity": "CRITICAL"},
            "reason_for_change": "Escalated under an Act-As delegation",
            "dry_run": false
        }));
    if let Some(delegation) = delegation {
        request = request.header(DELEGATION_HEADER, delegation);
    }
    send(app, request).await
}

fn audit_items(body: &Value) -> Vec<Value> {
    body["items"].as_array().expect("audit items").clone()
}

#[tokio::test]
async fn a_delegation_extends_an_agent_to_bounded_record_writing_and_is_audited() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let (event_id, version) = open_event(&app, &qa).await;

    // Without a delegation the agent is refused.
    let (status, body) = agent_revise(&app, &event_id, version, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_NOT_PERMITTED");

    // A human grants a bounded delegation.
    let (status, delegation) = grant(
        &app,
        &qa,
        grant_body(json!(["WRITE_RECORD"]), json!(["QUALITY_EVENT"])),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{delegation}");
    let delegation_id = delegation["id"]
        .as_str()
        .expect("delegation id")
        .to_string();
    assert_eq!(
        delegation["delegator_actor_id"],
        json!(QA_ACTOR_ID.to_string())
    );
    assert_eq!(
        delegation["delegate_actor_id"],
        json!(AGENT_ACTOR_ID.to_string())
    );
    assert_eq!(delegation["actions"], json!(["WRITE_RECORD"]));
    assert_eq!(delegation["object_types"], json!(["QUALITY_EVENT"]));
    assert_eq!(delegation["revoked_at"], Value::Null);

    // The agent may now revise the record it was delegated.
    let (status, revised) = agent_revise(&app, &event_id, version, Some(&delegation_id)).await;
    assert_eq!(status, StatusCode::OK, "{revised}");
    assert_eq!(revised["version"], json!(version + 1));
    assert_eq!(revised["diff"]["severity"]["to"], "CRITICAL");

    // Both the grant and the delegated use are audited.
    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&qa)).await;
    assert_eq!(status, StatusCode::OK);
    let items = audit_items(&audit);

    let created = items
        .iter()
        .find(|row| row["action"] == "DELEGATION_CREATED")
        .expect("delegation grant must be audited");
    assert_eq!(created["category"], "SECURITY");
    assert_eq!(created["actor_kind"], "HUMAN");
    assert_eq!(
        created["payload"]["delegate_actor_id"],
        json!(AGENT_ACTOR_ID.to_string())
    );

    let used = items
        .iter()
        .find(|row| row["action"] == "ACT_AS_DELEGATION_USED")
        .expect("delegated use must be audited");
    assert_eq!(used["actor_kind"], "AGENT");
    assert_eq!(used["object_id"], json!(event_id));
    assert_eq!(used["payload"]["delegation_id"], json!(delegation_id));
    assert_eq!(
        used["payload"]["delegator_actor_id"],
        json!(QA_ACTOR_ID.to_string())
    );
    assert_eq!(used["payload"]["action"], "WRITE_RECORD");
    assert_eq!(used["payload"]["object_type"], "QUALITY_EVENT");

    app.cleanup().await;
}

#[tokio::test]
async fn a_delegation_never_unlocks_g3_signing_or_containment() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let (event_id, version) = open_event(&app, &qa).await;

    let (status, delegation) = grant(
        &app,
        &qa,
        grant_body(json!(["WRITE_RECORD"]), json!(["QUALITY_EVENT"])),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{delegation}");
    let delegation_id = delegation["id"]
        .as_str()
        .expect("delegation id")
        .to_string();

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .header(DELEGATION_HEADER, &delegation_id)
            .body(json!({"password": "irrelevant", "signing_meaning": "CLOSE", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_G3_REJECTED");

    let (status, body) = send(
        &app,
        Req::post("/api/v1/containment-actions")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .header(DELEGATION_HEADER, &delegation_id)
            .body(json!({
                "event_id": event_id,
                "action_type": "LOT_HOLD",
                "hold_reason": "MICROBIOLOGICAL",
                "target_source_system": "WMS",
                "target_ref": "LOT-2026-0001",
                "target_version": "1",
                "authorization_basis": {"kind": "HUMAN_DECISION", "reference": "QA-DECISION-0001"},
                "quantity": 100,
                "unit": "kg",
                "deadline_at": "2026-12-06T00:00:00Z",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_NOT_PERMITTED");

    // The record itself is untouched by the refused G3 attempt.
    let (status, event) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(event["version"], json!(version));

    app.cleanup().await;
}

#[tokio::test]
async fn a_delegation_is_limited_to_its_object_types() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let (event_id, version) = open_event(&app, &qa).await;

    let (status, delegation) = grant(
        &app,
        &qa,
        grant_body(json!(["WRITE_RECORD"]), json!(["CAPA"])),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{delegation}");
    let delegation_id = delegation["id"]
        .as_str()
        .expect("delegation id")
        .to_string();

    let (status, body) = agent_revise(&app, &event_id, version, Some(&delegation_id)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "DELEGATION_OBJECT_OUT_OF_SCOPE");

    // The refusal is security audited.
    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&qa)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(audit_items(&audit)
        .iter()
        .any(|row| row["action"] == "SECURITY_DELEGATION_REJECTED"));

    app.cleanup().await;
}

#[tokio::test]
async fn a_revoked_delegation_is_refused_and_audited() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let (event_id, version) = open_event(&app, &qa).await;

    let (status, delegation) = grant(
        &app,
        &qa,
        grant_body(json!(["WRITE_RECORD"]), json!(["QUALITY_EVENT"])),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{delegation}");
    let delegation_id = delegation["id"]
        .as_str()
        .expect("delegation id")
        .to_string();

    let (status, revoked) = send(
        &app,
        Req::post(&format!("/api/v1/delegations/{delegation_id}/revoke"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({"reason": "the delegation is no longer needed", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{revoked}");
    assert!(revoked["revoked_at"].is_string());

    let (status, body) = agent_revise(&app, &event_id, version, Some(&delegation_id)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "DELEGATION_REVOKED");

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&qa)).await;
    assert_eq!(status, StatusCode::OK);
    let items = audit_items(&audit);
    assert!(items
        .iter()
        .any(|row| row["action"] == "DELEGATION_REVOKED"));
    assert!(items
        .iter()
        .any(|row| row["action"] == "SECURITY_DELEGATION_REJECTED"));

    app.cleanup().await;
}

#[tokio::test]
async fn an_expired_delegation_is_refused() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let (event_id, version) = open_event(&app, &qa).await;

    let (status, delegation) = grant(
        &app,
        &qa,
        grant_body(json!(["WRITE_RECORD"]), json!(["QUALITY_EVENT"])),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{delegation}");
    let delegation_id: Uuid = delegation["id"]
        .as_str()
        .expect("id")
        .parse()
        .expect("uuid");

    // A grant may not expire before it was issued, so the lapsed grant is
    // inserted with both timestamps in the past.
    sqlx::query(
        "UPDATE act_as_delegations
            SET created_at = now() - interval '2 hours',
                expires_at = now() - interval '1 hour'
          WHERE id = $1",
    )
    .bind(delegation_id)
    .execute(&app.admin_pool)
    .await
    .expect("lapse delegation");

    let (status, body) =
        agent_revise(&app, &event_id, version, Some(&delegation_id.to_string())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "DELEGATION_EXPIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_delegation_may_only_be_granted_by_a_human_to_an_agent() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let body = grant_body(json!(["WRITE_RECORD"]), json!(["QUALITY_EVENT"]));

    // An agent may not delegate.
    let (status, error) = grant(&app, AGENT_TOKEN, body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
    assert_eq!(error_code(&error), "AGENT_NOT_PERMITTED");

    // A source system may not delegate.
    let (status, error) = grant(&app, SOURCE_TOKEN, body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{error}");
    assert_eq!(error_code(&error), "SYSTEM_NOT_PERMITTED");

    // The delegate must be an agent.
    let mut to_human = body.clone();
    to_human["delegate_actor_id"] = json!(QA_ACTOR_ID.to_string());
    let (status, error) = grant(&app, &qa, to_human).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error_code(&error), "DELEGATION_DELEGATE_NOT_AGENT");

    // Only delegable actions may be granted.
    let (status, error) = grant(
        &app,
        &qa,
        grant_body(json!(["SIGN"]), json!(["QUALITY_EVENT"])),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error_code(&error), "DELEGATION_ACTION_NOT_DELEGABLE");

    // The scope may not be empty.
    let (status, error) = grant(&app, &qa, grant_body(json!([]), json!(["QUALITY_EVENT"]))).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error_code(&error), "DELEGATION_SCOPE_REQUIRED");

    // The grant must not already be expired.
    let mut past = body;
    past["expires_at"] = json!("2000-01-01T00:00:00Z");
    let (status, error) = grant(&app, &qa, past).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
    assert_eq!(error_code(&error), "DELEGATION_EXPIRY_IN_PAST");

    app.cleanup().await;
}

#[tokio::test]
async fn an_unknown_or_foreign_delegation_reference_is_refused() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let (event_id, version) = open_event(&app, &qa).await;

    let (status, body) = agent_revise(&app, &event_id, version, Some("not-a-uuid")).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(error_code(&body), "INVALID_DELEGATION_REFERENCE");

    let (status, body) =
        agent_revise(&app, &event_id, version, Some(&Uuid::new_v4().to_string())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "DELEGATION_NOT_FOUND");

    // A delegation that belongs to another tenant is invisible here.
    let foreign_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO act_as_delegations
            (id, tenant_id, delegator_actor_id, delegate_actor_id, actions, object_types, reason, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now() + interval '1 hour')",
    )
    .bind(foreign_id)
    .bind(TENANT_B)
    .bind(TENANT_B_ACTOR_ID)
    .bind(AGENT_ACTOR_ID)
    .bind(vec!["WRITE_RECORD".to_string()])
    .bind(vec!["QUALITY_EVENT".to_string()])
    .bind("foreign grant")
    .execute(&app.admin_pool)
    .await
    .expect("insert foreign delegation");

    let (status, body) =
        agent_revise(&app, &event_id, version, Some(&foreign_id.to_string())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "DELEGATION_NOT_FOUND");

    // And another tenant may neither see nor revoke it.
    let tenant_b = tenant_b_token(&app).await;
    let (status, listed) = send(&app, Req::get("/api/v1/delegations").token(&tenant_b)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(listed["items"].as_array().expect("items").len(), 1);

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/delegations/{foreign_id}/revoke"))
            .token(&qa)
            .idem(&idem_key())
            .body(json!({"reason": "not mine", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    app.cleanup().await;
}
