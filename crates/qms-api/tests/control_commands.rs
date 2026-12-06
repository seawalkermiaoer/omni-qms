//! Real PostgreSQL tests: control-command preconditions.
//!
//! Final plan section 3 item 9: a control command carries a unique id, the
//! target and the version of that target the decision was taken against, the
//! authorization basis it was issued under and a deadline. It is written back
//! only through the source system's business API — never by touching a source
//! database — and a command that passed its deadline is never delivered again.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use chrono::Utc;
use common::*;
use qms_api::outbox_worker::{run_once, Endpoint, WorkerConfig};
use serde_json::{json, Value};
use sqlx::Row;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

// ------------------------------------------------------------ source stub

/// A business-API stand-in that only counts the calls it received.
struct CountingStub {
    base_url: String,
    calls: Arc<Mutex<usize>>,
    handle: JoinHandle<()>,
}

impl CountingStub {
    fn calls(&self) -> usize {
        *self.calls.lock().expect("calls")
    }
}

impl Drop for CountingStub {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn counting_stub() -> CountingStub {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind stub");
    let base_url = format!("http://{}", listener.local_addr().expect("stub address"));
    let calls = Arc::new(Mutex::new(0_usize));
    let sink = Arc::clone(&calls);
    let handle = tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            *sink.lock().expect("sink") += 1;
            let mut chunk = [0_u8; 2048];
            let _ = socket.read(&mut chunk).await;
            let _ = socket
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
                .await;
            let _ = socket.shutdown().await;
        }
    });
    CountingStub {
        base_url,
        calls,
        handle,
    }
}

fn worker(base_url: &str, system: &str) -> WorkerConfig {
    let mut endpoints = BTreeMap::new();
    endpoints.insert(
        system.to_string(),
        Endpoint::new(base_url, "/api/v1/commands"),
    );
    WorkerConfig::new(TENANT_A, "worker-command-preconditions", endpoints)
}

// ------------------------------------------------------------ fixtures

async fn quality_event(app: &TestApp, suffix: &str) -> (Value, Value) {
    let (status, fact) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "source_record_id": format!("LIMS-COMMAND-{suffix}"),
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": "2026-12-01T08:00:00Z",
                "unit": "cfu_per_25g",
                "payload": {
                    "test_code": "MICRO-01",
                    "method_version": "M-1",
                    "spec_version": "SPEC-1",
                    "status": "ABNORMAL",
                    "value": 42
                },
                "sync_run_id": "SYNC-COMMAND-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source fact: {fact}");

    let (status, event) = send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": fact["id"].as_str().unwrap(),
                "rule_id": "RULE_INSPECTION_ABNORMAL",
                "severity": "MAJOR",
                "title": "Synthetic abnormal inspection result",
                "description": "deterministic rule fired on linked LIMS evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "from-source: {event}");
    (fact, event)
}

fn command_body(event_id: &str, deadline_at: &str) -> Value {
    json!({
        "event_id": event_id,
        "action_type": "LOT_HOLD",
        "hold_reason": "MICROBIOLOGICAL",
        "target_source_system": "WMS",
        "target_ref": "LOT-2026-0001",
        "target_version": "1",
        "authorization_basis": {"kind": "HUMAN_DECISION", "reference": "QA-DECISION-0001"},
        "quantity": 100,
        "unit": "kg",
        "deadline_at": deadline_at,
        "dry_run": false
    })
}

async fn issue(app: &TestApp, token: &str, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/containment-actions")
            .token(token)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

async fn issued_command(app: &TestApp, token: &str, suffix: &str) -> (Value, Value, Value) {
    let (fact, event) = quality_event(app, suffix).await;
    let (status, containment) = issue(
        app,
        token,
        command_body(event["id"].as_str().unwrap(), "2027-01-01T00:00:00Z"),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "hold command: {containment}");
    (fact, event, containment)
}

async fn outbox_message(app: &TestApp, token: &str, outbox_id: &str) -> Value {
    let (status, listed) = send(app, Req::get("/api/v1/outbox").token(token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    listed["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == outbox_id)
        .unwrap_or_else(|| panic!("the message must be listed: {listed}"))
        .clone()
}

// ------------------------------------------------------------ tests

#[tokio::test]
async fn a_command_must_carry_the_target_version_and_the_authorization_basis() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, event) = quality_event(&app, "0001").await;
    let event_id = event["id"].as_str().unwrap();

    let mut without_version = command_body(event_id, "2027-01-01T00:00:00Z");
    without_version
        .as_object_mut()
        .unwrap()
        .remove("target_version");
    let (status, refused) = issue(&app, &token, without_version).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "COMMAND_TARGET_VERSION_REQUIRED");
    assert_error_shape(&refused);

    let mut without_basis = command_body(event_id, "2027-01-01T00:00:00Z");
    without_basis
        .as_object_mut()
        .unwrap()
        .remove("authorization_basis");
    let (status, refused) = issue(&app, &token, without_basis).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "COMMAND_AUTHORIZATION_BASIS_REQUIRED");

    let mut without_reference = command_body(event_id, "2027-01-01T00:00:00Z");
    without_reference["authorization_basis"]["reference"] = json!("   ");
    let (status, refused) = issue(&app, &token, without_reference).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "COMMAND_AUTHORIZATION_BASIS_REQUIRED");

    let mut unknown_kind = command_body(event_id, "2027-01-01T00:00:00Z");
    unknown_kind["authorization_basis"]["kind"] = json!("VIBES");
    let (status, refused) = issue(&app, &token, unknown_kind).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "COMMAND_AUTHORIZATION_KIND_UNKNOWN");

    // None of the refused commands may leave anything behind.
    let (status, actions) = send(&app, Req::get("/api/v1/containment-actions").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{actions}");
    assert_eq!(actions["items"].as_array().expect("items").len(), 0);

    app.cleanup().await;
}

#[tokio::test]
async fn a_command_with_a_deadline_in_the_past_is_refused() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, event) = quality_event(&app, "0002").await;

    let (status, refused) = issue(
        &app,
        &token,
        command_body(event["id"].as_str().unwrap(), "2020-01-01T00:00:00Z"),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "COMMAND_DEADLINE_IN_PAST");

    app.cleanup().await;
}

#[tokio::test]
async fn a_command_id_is_never_issued_twice() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, event) = quality_event(&app, "0003").await;
    let event_id = event["id"].as_str().unwrap();

    let mut body = command_body(event_id, "2027-01-01T00:00:00Z");
    body["command_id"] = json!("CMD-CLIENT-0001");
    let (status, created) = issue(&app, &token, body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["command_id"], "CMD-CLIENT-0001", "{created}");

    let (status, refused) = issue(&app, &token, body).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(error_code(&refused), "COMMAND_ID_NOT_UNIQUE");

    let (status, actions) = send(&app, Req::get("/api/v1/containment-actions").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{actions}");
    assert_eq!(
        actions["items"].as_array().expect("items").len(),
        1,
        "a refused duplicate must not issue a second command: {actions}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn the_issued_command_records_its_preconditions_and_authorization() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, _, containment) = issued_command(&app, &token, "0004").await;

    assert_eq!(containment["target_version"], "1", "{containment}");
    assert_eq!(
        containment["authorization_basis"],
        json!({"kind": "HUMAN_DECISION", "reference": "QA-DECISION-0001"}),
        "{containment}"
    );

    let outbox_id = containment["outbox_message_id"].as_str().unwrap();
    let message = outbox_message(&app, &token, outbox_id).await;
    let data = &message["cloudevent"]["data"];
    assert_eq!(data["target_version"], "1", "{message}");
    assert_eq!(
        data["authorization_basis"]["reference"], "QA-DECISION-0001",
        "{message}"
    );

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{audit}");
    let entry = audit["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| {
            item["action"] == "CONTAINMENT_COMMAND_ISSUED"
                && item["object_id"] == containment["id"].as_str().unwrap()
        })
        .unwrap_or_else(|| panic!("the issued command must be audited: {audit}"));
    assert_eq!(entry["payload"]["target_version"], "1", "{entry}");
    assert_eq!(
        entry["payload"]["authorization_basis"]["kind"], "HUMAN_DECISION",
        "{entry}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_receipt_for_a_moved_target_is_refused() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (fact, _, containment) = issued_command(&app, &token, "0005").await;
    let action_id = containment["id"].as_str().unwrap().to_string();
    let command_id = containment["command_id"].as_str().unwrap().to_string();
    let evidence = json!([{
        "ref_type": "SOURCE_RECORD_VERSION",
        "ref_id": fact["id"].as_str().unwrap(),
        "version": "1"
    }]);

    let mut moved = json!({
        "command_id": command_id,
        "source_system": "WMS",
        "status": "ACCEPTED",
        "actual_state": "UNKNOWN",
        "evidence": evidence,
        "dry_run": false
    });
    moved["target_version"] = json!("2");
    let (status, refused) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/source-ack"
        ))
        .token(SOURCE_TOKEN)
        .idem(&idem_key())
        .body(moved),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(error_code(&refused), "COMMAND_TARGET_VERSION_MISMATCH");

    // A receipt that does not state which version it acted on is refused too.
    let (status, refused) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/source-ack"
        ))
        .token(SOURCE_TOKEN)
        .idem(&idem_key())
        .body(json!({
            "command_id": command_id,
            "source_system": "WMS",
            "status": "ACCEPTED",
            "actual_state": "UNKNOWN",
            "evidence": evidence,
            "dry_run": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(error_code(&refused), "COMMAND_TARGET_VERSION_MISMATCH");

    let (status, acked) = send(
        &app,
        Req::post(&format!(
            "/api/v1/containment-actions/{action_id}/source-ack"
        ))
        .token(SOURCE_TOKEN)
        .idem(&idem_key())
        .body(json!({
            "command_id": command_id,
            "target_version": "1",
            "source_system": "WMS",
            "status": "ACCEPTED",
            "actual_state": "UNKNOWN",
            "evidence": evidence,
            "dry_run": false
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{acked}");
    assert_eq!(acked["status"], "ACKNOWLEDGED", "{acked}");

    let recorded =
        sqlx::query("SELECT target_version FROM containment_acks WHERE action_id = $1::uuid")
            .bind(&action_id)
            .fetch_one(&app.admin_pool)
            .await
            .expect("read the receipt");
    assert_eq!(recorded.get::<String, _>("target_version"), "1");

    app.cleanup().await;
}

#[tokio::test]
async fn a_command_that_passed_its_deadline_is_never_delivered_and_never_replayed() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, event) = quality_event(&app, "0006").await;
    let deadline = (Utc::now() + chrono::Duration::seconds(2)).to_rfc3339();
    let (status, containment) = issue(
        &app,
        &token,
        command_body(event["id"].as_str().unwrap(), &deadline),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{containment}");
    let outbox_id = containment["outbox_message_id"]
        .as_str()
        .unwrap()
        .to_string();

    tokio::time::sleep(Duration::from_secs(3)).await;

    let server = counting_stub().await;
    let report = run_once(&app.app_pool, &worker(&server.base_url, "WMS"))
        .await
        .expect("run the worker");
    assert_eq!(report.claimed, 1, "{report:?}");
    assert_eq!(report.expired, 1, "{report:?}");
    assert_eq!(report.delivered, 0, "{report:?}");
    assert_eq!(
        server.calls(),
        0,
        "a command that passed its deadline must never reach the source system"
    );

    let message = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(message["status"], "EXPIRED", "{message}");
    assert!(message["expired_at"].is_string(), "{message}");
    assert!(
        message["last_error"]
            .as_str()
            .unwrap_or_default()
            .contains("deadline"),
        "the reason must stay visible: {message}"
    );

    // It is never claimed again, never replayed and never attempted again.
    let again = run_once(&app.app_pool, &worker(&server.base_url, "WMS"))
        .await
        .expect("second run");
    assert_eq!(again.claimed, 0, "{again:?}");
    assert_eq!(server.calls(), 0);

    let (status, replayed) = send(
        &app,
        Req::post(&format!("/api/v1/outbox/{outbox_id}/replay"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"reason": "源系统恢复", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{replayed}");
    assert_eq!(error_code(&replayed), "OUTBOX_EXPIRED");

    let (status, attempted) = send(
        &app,
        Req::post(&format!("/api/v1/outbox/{outbox_id}/delivery-attempt"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"outcome": "FAILED", "detail": "重试", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{attempted}");
    assert_eq!(error_code(&attempted), "OUTBOX_EXPIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_write_back_channel_that_targets_a_database_is_refused() {
    for channel in [
        "postgres://wms@db.internal:5432/wms",
        "postgresql://wms@db.internal:5432/wms",
        "mysql://wms@db.internal:3306/wms",
        "mssql://wms@db.internal:1433/wms",
        "jdbc:postgresql://db.internal/wms",
        "file:///var/lib/wms/master.db",
    ] {
        let refused = Endpoint::from_url(channel).expect_err(channel);
        assert!(
            refused.to_string().contains("source database"),
            "{channel}: {refused}"
        );
    }

    assert!(
        Endpoint::from_url("http://wms.internal/api/v1/commands").is_ok(),
        "the business API is the only allowed channel"
    );
}
