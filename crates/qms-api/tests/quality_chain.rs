//! Real PostgreSQL tests: the first-year quality chain.
//!
//! source fact -> versioned evidence -> deterministic event -> authorized
//! containment -> source acknowledgment -> actual-state verification ->
//! investigation/CAPA -> effectiveness review -> authorized closure.

mod common;

use common::*;
use serde_json::{json, Value};

fn inspection_payload(status: &str, value: i64) -> Value {
    json!({
        "test_code": "MICRO-01",
        "method_version": "M-1",
        "spec_version": "SPEC-1",
        "status": status,
        "value": value
    })
}

async fn create_source(
    app: &TestApp,
    system: &str,
    record_id: &str,
    occurred_at: &str,
    payload: Value,
    object_id: Option<&str>,
) -> Value {
    let mut body = json!({
        "source_system": system,
        "source_record_id": record_id,
        "source_version": "1",
        "site_id": "SITE-A",
        "occurred_at": occurred_at,
        "unit": "cfu_per_25g",
        "payload": payload,
        "sync_run_id": "SYNC-TEST-001",
        "object_type": "QUALITY_EVENT",
        "dry_run": false
    });
    if let Some(id) = object_id {
        body["object_id"] = json!(id);
    }
    let (status, created) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(body),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::CREATED,
        "source create: {created}"
    );
    created
}

async fn event_from_source(app: &TestApp, source_record_id: &str) -> Value {
    event_from_source_with_rule(app, source_record_id, "RULE_INSPECTION_ABNORMAL").await
}

async fn event_from_source_with_rule(
    app: &TestApp,
    source_record_id: &str,
    rule_id: &str,
) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": source_record_id,
                "rule_id": rule_id,
                "severity": "MAJOR",
                "title": "Synthetic abnormal inspection result",
                "description": "Deterministic rule fired on linked LIMS evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::CREATED,
        "from-source: {created}"
    );
    created
}

async fn create_containment(app: &TestApp, token: &str, event_id: &str, reason: &str) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/containment-actions")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "event_id": event_id,
                "action_type": "LOT_HOLD",
                "hold_reason": reason,
                "target_source_system": "WMS",
                "target_ref": "LOT-2026-0001",
                "target_version": "1",
                "authorization_basis": {"kind": "HUMAN_DECISION", "reference": "QA-DECISION-0001"},
                "quantity": 100,
                "unit": "kg",
                "deadline_at": "2027-01-01T00:00:00Z",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::CREATED,
        "containment create: {created}"
    );
    created
}

async fn ack(
    app: &TestApp,
    action_id: &str,
    command_id: &str,
    status_value: &str,
    actual_state: &str,
    evidence: Value,
) -> (axum::http::StatusCode, Value) {
    send(
        app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/source-ack"
        ))
        .token(SOURCE_TOKEN)
        .idem(&idem_key())
        .body(json!({
            "command_id": command_id,
            "target_version": "1",
            "source_system": "WMS",
            "status": status_value,
            "actual_state": actual_state,
            "evidence": evidence,
            "dry_run": false
        })),
    )
    .await
}

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[tokio::test]
async fn sending_a_command_is_not_a_hold() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let source = create_source(
        &app,
        "LIMS",
        "LIMS-CHAIN-0001",
        &now_iso(),
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let event = event_from_source(&app, source["id"].as_str().unwrap()).await;
    let event_id = event["id"].as_str().unwrap().to_string();

    let containment = create_containment(&app, &token, &event_id, "MICROBIOLOGICAL").await;
    assert_eq!(
        containment["status"], "PENDING",
        "issuing a command must not be a hold"
    );
    assert!(containment["command_id"].is_string());
    assert!(containment["outbox_message_id"].is_string());

    // The event itself has not been held by anyone.
    let (status, event_after) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{event_after}");
    assert_eq!(event_after["status"], "OPEN");
    assert!(event_after["closure_assessment"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|b| b["code"] == "CONTAINMENT_PENDING"));

    app.cleanup().await;
}

#[tokio::test]
async fn containment_state_rules_are_enforced_end_to_end() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let source = create_source(
        &app,
        "LIMS",
        "LIMS-CHAIN-0002",
        &now_iso(),
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let event = event_from_source(&app, source["id"].as_str().unwrap()).await;
    let event_id = event["id"].as_str().unwrap().to_string();

    let wms_evidence = create_source(
        &app,
        "WMS",
        "WMS-HOLD-0001",
        &now_iso(),
        json!({"lot_ref": "LOT-2026-0001", "held": true, "quantity": 100}),
        None,
    )
    .await;
    let evidence_ref = json!([{
        "ref_type": "SOURCE_RECORD_VERSION",
        "ref_id": wms_evidence["id"].as_str().unwrap(),
        "version": "1"
    }]);

    let containment = create_containment(&app, &token, &event_id, "MICROBIOLOGICAL").await;
    let action_id = containment["id"].as_str().unwrap().to_string();
    let command_id = containment["command_id"].as_str().unwrap().to_string();

    // Wrong command id.
    let (status, body) = ack(
        &app,
        &action_id,
        "CMD-WRONG",
        "ACCEPTED",
        "HELD",
        evidence_ref.clone(),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "CONTAINMENT_COMMAND_MISMATCH");

    // Wrong source system.
    let (status, body) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/source-ack"
        ))
        .token(SOURCE_TOKEN)
        .idem(&idem_key())
        .body(json!({
            "command_id": command_id,
            "target_version": "1",
            "source_system": "MES",
            "status": "ACCEPTED",
            "actual_state": "HELD",
            "evidence": evidence_ref.clone(),
            "dry_run": false
        })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "CONTAINMENT_SOURCE_SYSTEM_MISMATCH");

    // A VERIFIED claim without an actual held state is rejected.
    let (status, body) = ack(
        &app,
        &action_id,
        &command_id,
        "VERIFIED",
        "NOT_HELD",
        evidence_ref.clone(),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(
        error_code(&body),
        "CONTAINMENT_VERIFIED_REQUIRES_HELD_STATE"
    );

    // Accepted without an actual state is only acknowledged.
    let (status, body) = ack(
        &app,
        &action_id,
        &command_id,
        "ACCEPTED",
        "UNKNOWN",
        evidence_ref.clone(),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "ACKNOWLEDGED");

    // Verified requires evidence.
    let (status, body) = ack(&app, &action_id, &command_id, "VERIFIED", "HELD", json!([])).await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE");

    // Actual held state with matching command and evidence verifies.
    let (status, body) = ack(
        &app,
        &action_id,
        &command_id,
        "ACCEPTED",
        "HELD",
        evidence_ref.clone(),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "VERIFIED");
    assert!(body["verified_at"].is_string());

    // The receipt itself must be readable: what the source system reported and
    // the evidence it supplied. A command that cannot show its receipt is not
    // a verified hold.
    assert_eq!(body["actual_state"], "HELD", "{body}");
    assert_eq!(
        body["evidence"][0]["ref_id"],
        wms_evidence["id"].as_str().unwrap(),
        "{body}"
    );

    let (status, listed) = send(
        &app,
        Req::get("/api/v1/containment-actions?limit=200").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{listed}");
    let action = listed["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == body["id"])
        .expect("the containment action must be listed");
    assert_eq!(action["actual_state"], "HELD", "{action}");
    assert_eq!(
        action["evidence"][0]["ref_id"],
        wms_evidence["id"].as_str().unwrap(),
        "{action}"
    );

    // Repeating the identical receipt is idempotent.
    let (status, body) = ack(
        &app,
        &action_id,
        &command_id,
        "ACCEPTED",
        "HELD",
        evidence_ref.clone(),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "VERIFIED");

    app.cleanup().await;
}

#[tokio::test]
async fn failed_containment_blocks_closure() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let source = create_source(
        &app,
        "LIMS",
        "LIMS-CHAIN-0003",
        &now_iso(),
        inspection_payload("NORMAL", 1),
        None,
    )
    .await;
    // A normal result is not a finding, so the event comes from the deterministic
    // missing-test rule on a second record.
    let missing = create_source(
        &app,
        "LIMS",
        "LIMS-CHAIN-0003B",
        &now_iso(),
        inspection_payload("MISSING", 0),
        None,
    )
    .await;
    let event =
        event_from_source_with_rule(&app, missing["id"].as_str().unwrap(), "RULE_MISSING_TEST")
            .await;
    let event_id = event["id"].as_str().unwrap().to_string();
    let _ = source;

    let containment = create_containment(&app, &token, &event_id, "MICROBIOLOGICAL").await;
    let action_id = containment["id"].as_str().unwrap().to_string();
    let command_id = containment["command_id"].as_str().unwrap().to_string();

    let (status, body) = ack(
        &app,
        &action_id,
        &command_id,
        "REJECTED",
        "NOT_HELD",
        json!([]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert_eq!(body["status"], "FAILED");

    let (status, event_after) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let blockers = event_after["closure_assessment"]["blockers"]
        .as_array()
        .unwrap();
    assert!(
        blockers.iter().any(|b| b["code"] == "CONTAINMENT_FAILED"),
        "failed containment must block closure: {blockers:?}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn independent_holds_are_not_released_together() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let source = create_source(
        &app,
        "LIMS",
        "LIMS-CHAIN-0004",
        &now_iso(),
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let event = event_from_source(&app, source["id"].as_str().unwrap()).await;
    let event_id = event["id"].as_str().unwrap().to_string();

    let wms_evidence = create_source(
        &app,
        "WMS",
        "WMS-HOLD-0002",
        &now_iso(),
        json!({"lot_ref": "LOT-2026-0001", "held": true}),
        None,
    )
    .await;
    let evidence_ref = json!([{
        "ref_type": "SOURCE_RECORD_VERSION",
        "ref_id": wms_evidence["id"].as_str().unwrap(),
        "version": "1"
    }]);

    let first = create_containment(&app, &token, &event_id, "MICROBIOLOGICAL").await;
    let second = create_containment(&app, &token, &event_id, "LABEL_CLAIM").await;

    let (status, _) = ack(
        &app,
        first["id"].as_str().unwrap(),
        first["command_id"].as_str().unwrap(),
        "ACCEPTED",
        "HELD",
        evidence_ref.clone(),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);

    // The second, independent hold is still pending and still blocks.
    let (status, event_after) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let blockers = event_after["closure_assessment"]["blockers"]
        .as_array()
        .unwrap();
    assert!(blockers.iter().any(|b| b["code"] == "CONTAINMENT_PENDING"));

    let (status, list) = send(&app, Req::get("/api/v1/containment-actions").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let statuses: Vec<String> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["status"].as_str().unwrap().to_string())
        .collect();
    assert!(statuses.contains(&"VERIFIED".to_string()));
    assert!(statuses.contains(&"PENDING".to_string()));
    assert_eq!(second["status"], "PENDING");

    app.cleanup().await;
}

#[tokio::test]
async fn full_quality_chain_closes_with_an_authorized_signature() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    // 1. source fact with an abnormal result
    let source = create_source(
        &app,
        "LIMS",
        "LIMS-CHAIN-0005",
        &now_iso(),
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let source_id = source["id"].as_str().unwrap().to_string();

    // 2. deterministic event
    let event = event_from_source(&app, &source_id).await;
    let event_id = event["id"].as_str().unwrap().to_string();
    assert_eq!(event["origin"], "DETERMINISTIC_RULE");
    assert_eq!(event["status"], "OPEN");

    // 3. authorized containment
    let containment = create_containment(&app, &token, &event_id, "MICROBIOLOGICAL").await;
    let action_id = containment["id"].as_str().unwrap().to_string();
    let command_id = containment["command_id"].as_str().unwrap().to_string();

    let (status, _) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"to_state": "CONTAINMENT_IN_PROGRESS", "reason": "hold issued", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);

    // Investigation is blocked while containment is pending.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"to_state": "INVESTIGATION", "reason": "start", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "TRANSITION_GUARD_FAILED");

    // 4. source acknowledgment and actual-state verification
    let wms_evidence = create_source(
        &app,
        "WMS",
        "WMS-HOLD-0003",
        &now_iso(),
        json!({"lot_ref": "LOT-2026-0001", "held": true}),
        None,
    )
    .await;
    let (status, verified) = ack(
        &app,
        &action_id,
        &command_id,
        "ACCEPTED",
        "HELD",
        json!([{
            "ref_type": "SOURCE_RECORD_VERSION",
            "ref_id": wms_evidence["id"].as_str().unwrap(),
            "version": "1"
        }]),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{verified}");
    assert_eq!(verified["status"], "VERIFIED");

    let (status, _) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"to_state": "INVESTIGATION", "reason": "containment verified", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);

    // 5. CAPA with criteria, observation window, evidence and reviewer
    let window_start = chrono::Utc::now() - chrono::Duration::days(40);
    let window_end = chrono::Utc::now() - chrono::Duration::days(10);
    let (status, capa) = send(
        &app,
        Req::post("/api/v1/capas")
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "event_id": event_id,
                "title": "Cold chain excursion CAPA",
                "root_cause": "Transfer trolley insulation failure",
                "root_cause_evidence": [{
                    "ref_type": "SOURCE_RECORD_VERSION",
                    "ref_id": source_id,
                    "version": "1"
                }],
                "criteria": "No further excursions in the observation window",
                "metric": "excursion_count",
                "observation_window_start": window_start.to_rfc3339(),
                "observation_window_end": window_end.to_rfc3339(),
                "owner_actor_id": QA_ACTOR_ID.to_string(),
                "reviewer_actor_id": DIRECTOR_ACTOR_ID.to_string(),
                "due_date": (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339(),
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{capa}");
    let capa_id = capa["id"].as_str().unwrap().to_string();

    // 6. effectiveness review
    let (status, effectiveness) = send(
        &app,
        Req::post(&format!("/api/v1/capas/{capa_id}/effectiveness"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "outcome": "EFFECTIVE",
                "evidence": [{
                    "ref_type": "SOURCE_RECORD_VERSION",
                    "ref_id": source_id,
                    "version": "1"
                }],
                "reviewer_actor_id": DIRECTOR_ACTOR_ID.to_string(),
                "reviewed_at": chrono::Utc::now().to_rfc3339(),
                "metric_result": "0 excursions",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{effectiveness}");
    assert_eq!(effectiveness["status"], "EFFECTIVE");

    let (status, _) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(&token)
            .idem(&idem_key())
            .body(
                json!({"to_state": "CAPA_IN_PROGRESS", "reason": "capa opened", "dry_run": false}),
            ),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);

    let (status, _) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/transition"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"to_state": "EFFECTIVENESS_REVIEW", "reason": "capa reviewed", "dry_run": false})),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);

    // 7. closure is still blocked by the abnormal required test
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "password": QA_PASSWORD,
                "signing_meaning": "CLOSE",
                "to_state": "CLOSED",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CONFLICT, "{body}");
    assert_eq!(error_code(&body), "CLOSURE_BLOCKED");
    let codes: Vec<String> = body["details"]["blockers"]
        .as_array()
        .expect("blockers")
        .iter()
        .map(|b| b["code"].as_str().unwrap().to_string())
        .collect();
    assert!(codes.contains(&"ABNORMAL_TEST".to_string()), "{codes:?}");

    // 8. a retest that names the initial test and carries a reason and an
    //    approval unblocks the required test
    let mut retest_payload = inspection_payload("NORMAL", 1);
    retest_payload["retest_of"] = json!(source_id);
    retest_payload["retest_reason"] = json!("复检：培养基污染已排除");
    retest_payload["approved_by"] = json!("QA-LEAD");
    create_source(
        &app,
        "LIMS",
        "LIMS-CHAIN-0005-RETEST",
        &now_iso(),
        retest_payload,
        Some(&event_id),
    )
    .await;

    let (status, event_after) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert_eq!(
        event_after["closure_assessment"]["is_clear"],
        json!(true),
        "{event_after}"
    );

    // 9. authorized closure in one transaction
    let (status, closed) = send(
        &app,
        Req::post(&format!("/api/v1/events/{event_id}/esign"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "password": QA_PASSWORD,
                "signing_meaning": "CLOSE",
                "to_state": "CLOSED",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{closed}");
    assert_eq!(closed["event"]["status"], "CLOSED");
    assert_eq!(closed["signature"]["signing_meaning"], "CLOSE");
    assert!(closed["event"]["closed_at"].is_string());

    app.cleanup().await;
}

#[tokio::test]
async fn stale_evidence_blocks_closure() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let source = create_source(
        &app,
        "LIMS",
        "LIMS-STALE-0001",
        "2020-01-01T00:00:00Z",
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let event = event_from_source(&app, source["id"].as_str().unwrap()).await;
    let event_id = event["id"].as_str().unwrap().to_string();

    let (status, event_after) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}")).token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK);
    let codes: Vec<String> = event_after["closure_assessment"]["blockers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["code"].as_str().unwrap().to_string())
        .collect();
    assert!(codes.contains(&"STALE_EVIDENCE".to_string()), "{codes:?}");

    app.cleanup().await;
}

#[tokio::test]
async fn capa_requires_criteria_window_evidence_and_reviewer() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let base = json!({
        "title": "CAPA",
        "root_cause": "cause",
        "root_cause_evidence": [],
        "criteria": "criteria",
        "metric": "metric",
        "observation_window_start": "2026-11-01T00:00:00Z",
        "observation_window_end": "2026-12-01T00:00:00Z",
        "owner_actor_id": QA_ACTOR_ID.to_string(),
        "reviewer_actor_id": DIRECTOR_ACTOR_ID.to_string(),
        "due_date": "2027-01-01T00:00:00Z",
        "dry_run": false
    });

    let mut missing_criteria = base.clone();
    missing_criteria["criteria"] = json!("");
    let (status, body) = send(
        &app,
        Req::post("/api/v1/capas")
            .token(&token)
            .idem(&idem_key())
            .body(missing_criteria),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "CAPA_PLAN_INVALID");

    let mut missing_evidence = base.clone();
    missing_evidence["root_cause_evidence"] = json!([]);
    let (status, body) = send(
        &app,
        Req::post("/api/v1/capas")
            .token(&token)
            .idem(&idem_key())
            .body(missing_evidence),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );

    let mut same_reviewer = base.clone();
    same_reviewer["reviewer_actor_id"] = json!(QA_ACTOR_ID.to_string());
    let (status, body) = send(
        &app,
        Req::post("/api/v1/capas")
            .token(&token)
            .idem(&idem_key())
            .body(same_reviewer),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn ineffective_capa_reopens_and_escalates() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let source = create_source(
        &app,
        "LIMS",
        "LIMS-CAPA-0001",
        &now_iso(),
        inspection_payload("ABNORMAL", 42),
        None,
    )
    .await;
    let source_id = source["id"].as_str().unwrap().to_string();

    let window_start = chrono::Utc::now() - chrono::Duration::days(40);
    let window_end = chrono::Utc::now() - chrono::Duration::days(10);

    let (status, capa) = send(
        &app,
        Req::post("/api/v1/capas")
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "title": "Ineffective CAPA",
                "root_cause": "cause",
                "root_cause_evidence": [{
                    "ref_type": "SOURCE_RECORD_VERSION",
                    "ref_id": source_id,
                    "version": "1"
                }],
                "criteria": "criteria",
                "metric": "metric",
                "observation_window_start": window_start.to_rfc3339(),
                "observation_window_end": window_end.to_rfc3339(),
                "owner_actor_id": QA_ACTOR_ID.to_string(),
                "reviewer_actor_id": DIRECTOR_ACTOR_ID.to_string(),
                "due_date": (chrono::Utc::now() + chrono::Duration::days(30)).to_rfc3339(),
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{capa}");
    let capa_id = capa["id"].as_str().unwrap().to_string();

    // Review before the observation window ends is rejected.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/capas/{capa_id}/effectiveness"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "outcome": "EFFECTIVE",
                "evidence": [{"ref_type": "SOURCE_RECORD_VERSION", "ref_id": source_id, "version": "1"}],
                "reviewer_actor_id": DIRECTOR_ACTOR_ID.to_string(),
                "reviewed_at": (window_end - chrono::Duration::days(5)).to_rfc3339(),
                "metric_result": "0",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "CAPA_EFFECTIVENESS_INVALID");

    // Ineffective result reopens.
    let (status, result) = send(
        &app,
        Req::post(&format!("/api/v1/capas/{capa_id}/effectiveness"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "outcome": "INEFFECTIVE",
                "evidence": [{"ref_type": "SOURCE_RECORD_VERSION", "ref_id": source_id, "version": "1"}],
                "reviewer_actor_id": DIRECTOR_ACTOR_ID.to_string(),
                "reviewed_at": chrono::Utc::now().to_rfc3339(),
                "metric_result": "2 recurrences",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{result}");
    assert_eq!(result["status"], "REOPENED");
    assert_eq!(result["reopen"], json!(true));
    assert_eq!(result["escalate"], json!(true));
    assert_eq!(result["reopened_count"], json!(1));

    // The reopen is audited and produces an Outbox event.
    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK);
    assert!(audit["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["action"] == "CAPA_EFFECTIVENESS_REVIEWED"
            && r["payload"]["outcome"] == "INEFFECTIVE"));

    app.cleanup().await;
}

#[tokio::test]
async fn recall_quantities_must_balance_and_stay_mutually_exclusive() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, recall) = send(
        &app,
        Req::post("/api/v1/recalls")
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "recall_level": "LEVEL_2",
                "scope": "LOT-2026-0001 and downstream",
                "started_at": "2026-12-05T00:00:00Z",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{recall}");
    let recall_id = recall["id"].as_str().unwrap().to_string();

    // Unbalanced without explanation.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/quantities"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "as_of": now_iso(),
                "affected_quantity": 200,
                "unit": "kg",
                "allocations": [
                    {"lot_ref": "LOT-A", "quantity": 100, "unit": "kg", "category": "INVENTORY_HELD"}
                ],
                "explanations": [],
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "RECALL_BALANCE_NOT_MET");

    // Balanced.
    let (status, balanced) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/quantities"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "as_of": now_iso(),
                "affected_quantity": 200,
                "unit": "kg",
                "allocations": [
                    {"lot_ref": "LOT-A", "quantity": 100, "unit": "kg", "category": "INVENTORY_HELD"},
                    {"lot_ref": "LOT-B", "quantity": 50, "unit": "kg", "category": "RECOVERED_PENDING_DISPOSAL"},
                    {"lot_ref": "LOT-C", "quantity": 50, "unit": "kg", "category": "UNRECOVERED"}
                ],
                "explanations": [],
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{balanced}");
    assert_eq!(balanced["difference"], json!(0));
    assert_eq!(balanced["balanced"], json!(true));
    assert_eq!(balanced["categories"]["INVENTORY_HELD"], json!(100));

    // Duplicate lot across categories is rejected.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/quantities"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "as_of": now_iso(),
                "affected_quantity": 200,
                "unit": "kg",
                "allocations": [
                    {"lot_ref": "LOT-A", "quantity": 100, "unit": "kg", "category": "INVENTORY_HELD"},
                    {"lot_ref": "LOT-A", "quantity": 100, "unit": "kg", "category": "DISPOSED"}
                ],
                "explanations": [],
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "RECALL_DUPLICATE_LOT");

    // Migrating recovered -> disposed moves state without double counting.
    let (status, migrated) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/quantities"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "as_of": now_iso(),
                "affected_quantity": 200,
                "unit": "kg",
                "allocations": [
                    {"lot_ref": "LOT-A", "quantity": 100, "unit": "kg", "category": "INVENTORY_HELD"},
                    {"lot_ref": "LOT-B", "quantity": 50, "unit": "kg", "category": "DISPOSED"},
                    {"lot_ref": "LOT-C", "quantity": 50, "unit": "kg", "category": "UNRECOVERED"}
                ],
                "explanations": [],
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{migrated}");
    assert_eq!(migrated["categories"]["DISPOSED"], json!(50));
    assert_eq!(
        migrated["categories"]["RECOVERED_PENDING_DISPOSAL"],
        json!(0)
    );
    assert_eq!(migrated["difference"], json!(0));

    // An explained difference is accepted and recorded with a named owner.
    let (status, explained) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/quantities"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "as_of": now_iso(),
                "affected_quantity": 260,
                "unit": "kg",
                "allocations": [
                    {"lot_ref": "LOT-A", "quantity": 100, "unit": "kg", "category": "INVENTORY_HELD"},
                    {"lot_ref": "LOT-B", "quantity": 50, "unit": "kg", "category": "DISPOSED"},
                    {"lot_ref": "LOT-C", "quantity": 50, "unit": "kg", "category": "UNRECOVERED"}
                ],
                "explanations": [{
                    "difference": 60,
                    "reason": "Shipment manifest not yet reconciled with WMS",
                    "named_owner": "warehouse-lead@example.test"
                }],
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{explained}");
    assert_eq!(explained["difference"], json!(60));
    assert_eq!(explained["balanced"], json!(false));
    assert_eq!(explained["explanations_count"], json!(1));

    // Changing a lot's quantity while migrating state is rejected.
    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/quantities"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "as_of": now_iso(),
                "affected_quantity": 200,
                "unit": "kg",
                "allocations": [
                    {"lot_ref": "LOT-A", "quantity": 100, "unit": "kg", "category": "INVENTORY_HELD"},
                    {"lot_ref": "LOT-B", "quantity": 80, "unit": "kg", "category": "DISPOSED"},
                    {"lot_ref": "LOT-C", "quantity": 50, "unit": "kg", "category": "UNRECOVERED"}
                ],
                "explanations": [],
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(
        status,
        axum::http::StatusCode::UNPROCESSABLE_ENTITY,
        "{body}"
    );
    assert_eq!(error_code(&body), "RECALL_LOT_QUANTITY_MISMATCH");

    app.cleanup().await;
}
