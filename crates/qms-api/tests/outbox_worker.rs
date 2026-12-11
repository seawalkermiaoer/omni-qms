//! Real PostgreSQL tests: the persistent Outbox worker.
//!
//! Final plan sections 3.6, 3.9 and 3.10: a command is written back through the
//! source system's business API, the claim is a persistent checkpoint so that a
//! crashed worker never strands a command, retries are bounded and a successful
//! send never means the stock is actually isolated.

mod common;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::StatusCode;
use common::*;
use qms_api::outbox_worker::{
    claim_next, run_fleet_once, run_once, Endpoint, WorkerConfig, WorkerFleet,
};
use serde_json::{json, Value};
use sqlx::{Executor, Row};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

// ------------------------------------------------------------ source stub

/// A source-system business API stand-in that records what it received.
struct Stub {
    base_url: String,
    requests: Arc<Mutex<Vec<String>>>,
    handle: JoinHandle<()>,
}

impl Stub {
    fn count(&self) -> usize {
        self.requests.lock().expect("requests").len()
    }

    fn last(&self) -> String {
        self.requests
            .lock()
            .expect("requests")
            .last()
            .cloned()
            .unwrap_or_default()
    }
}

impl Drop for Stub {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

fn header_end(raw: &[u8]) -> Option<usize> {
    raw.windows(4).position(|window| window == b"\r\n\r\n")
}

fn declared_length(raw: &[u8], end: usize) -> usize {
    String::from_utf8_lossy(&raw[..end])
        .lines()
        .find_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0)
}

/// Answers every request with a fixed status line, or never answers at all when
/// `hang` is set so that a timeout can be observed.
async fn stub(status: u16, body: &'static str, hang: bool) -> Stub {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind stub");
    let base_url = format!("http://{}", listener.local_addr().expect("stub address"));
    let requests = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&requests);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let mut raw = Vec::new();
            let mut chunk = [0_u8; 4096];
            while let Ok(read) = socket.read(&mut chunk).await {
                if read == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..read]);
                if let Some(end) = header_end(&raw) {
                    if raw.len() >= end + 4 + declared_length(&raw, end) {
                        break;
                    }
                }
            }
            sink.lock()
                .expect("sink")
                .push(String::from_utf8_lossy(&raw).to_string());
            if hang {
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
            let response = format!(
                "HTTP/1.1 {status} STUB\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.flush().await;
            let _ = socket.shutdown().await;
        }
    });

    Stub {
        base_url,
        requests,
        handle,
    }
}

// ------------------------------------------------------------ fixtures

fn config(base_url: &str, system: &str, worker_id: &str) -> WorkerConfig {
    let mut endpoints = BTreeMap::new();
    endpoints.insert(
        system.to_string(),
        Endpoint::new(base_url, "/api/v1/commands"),
    );
    WorkerConfig::new(TENANT_A, worker_id, endpoints)
}

async fn source_fact(app: &TestApp, record_id: &str) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "source_record_id": record_id,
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
                "sync_run_id": "SYNC-WORKER-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source fact: {created}");
    created
}

/// Issues a real hold command and returns `(action id, outbox message id)`.
async fn hold_command(app: &TestApp, token: &str, suffix: &str, system: &str) -> (String, String) {
    let lims = source_fact(app, &format!("LIMS-WORKER-{suffix}")).await;
    let (status, event) = send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": lims["id"].as_str().unwrap(),
                "rule_id": "RULE_INSPECTION_ABNORMAL",
                "severity": "MAJOR",
                "title": "Synthetic abnormal inspection result",
                "description": "deterministic rule fired on linked LIMS evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "from-source: {event}");

    let (status, containment) = send(
        app,
        Req::post("/api/v1/containment-actions")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "event_id": event["id"].as_str().unwrap(),
                "action_type": "LOT_HOLD",
                "hold_reason": "MICROBIOLOGICAL",
                "target_source_system": system,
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
    assert_eq!(status, StatusCode::CREATED, "hold command: {containment}");
    (
        containment["id"].as_str().expect("action id").to_string(),
        containment["outbox_message_id"]
            .as_str()
            .expect("outbox message id")
            .to_string(),
    )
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

/// Moves the persisted backoff into the past. The bound and the delay itself are
/// the kernel's; this only lets the test observe the next attempt without
/// waiting for it.
async fn fast_forward(app: &TestApp, outbox_id: &str) {
    app.admin_pool
        .execute(
            format!(
                "UPDATE outbox_messages
                    SET next_attempt_at = now() - interval '1 second'
                  WHERE id = '{outbox_id}'"
            )
            .as_str(),
        )
        .await
        .expect("fast forward");
}

// ------------------------------------------------------------ tests

#[tokio::test]
async fn a_command_is_delivered_through_the_source_system_business_api() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (action_id, outbox_id) = hold_command(&app, &token, "0001", "WMS").await;
    let server = stub(200, r#"{"accepted":true}"#, false).await;

    let report = run_once(&app.app_pool, &config(&server.base_url, "WMS", "worker-a"))
        .await
        .expect("run the worker");
    assert_eq!(report.claimed, 1, "{report:?}");
    assert_eq!(report.delivered, 1, "{report:?}");
    assert_eq!(report.failed, 0, "{report:?}");
    assert_eq!(server.count(), 1, "one delivery per claimed message");

    let sent = server.last();
    assert!(
        sent.starts_with("POST /api/v1/commands HTTP/1.1"),
        "the command must go to the business API: {sent}"
    );
    assert!(
        sent.to_ascii_lowercase()
            .contains("content-type: application/json"),
        "{sent}"
    );
    assert!(
        sent.contains("qms.containment.command_issued"),
        "the whole CloudEvent is the payload: {sent}"
    );
    assert!(sent.contains("LOT-2026-0001"), "{sent}");
    assert!(
        sent.to_ascii_lowercase().contains("idempotency-key:"),
        "the source system must be able to deduplicate: {sent}"
    );

    let message = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(message["status"], "PUBLISHED", "{message}");
    assert_eq!(message["attempts"], 1, "{message}");
    assert!(message["published_at"].is_string(), "{message}");
    assert!(message["claimed_by"].is_null(), "{message}");
    assert!(message["next_attempt_at"].is_null(), "{message}");
    assert!(message["last_error"].is_null(), "{message}");

    let (status, audit) = send(&app, Req::get("/api/v1/audit?limit=500").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{audit}");
    let entry = audit["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["action"] == "OUTBOX_DELIVERY_ATTEMPT")
        .unwrap_or_else(|| panic!("the delivery must be audited: {audit}"));
    assert_eq!(entry["actor_kind"], "SYSTEM", "{entry}");
    assert_eq!(entry["payload"]["outcome"], "DELIVERED", "{entry}");

    // Section 3.10: a successful send is not a verified isolation.
    let (status, actions) = send(&app, Req::get("/api/v1/containment-actions").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{actions}");
    let action = actions["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == action_id.as_str())
        .unwrap_or_else(|| panic!("the action must be listed: {actions}"));
    assert_eq!(
        action["status"], "PENDING",
        "delivery must never verify the containment: {action}"
    );
    assert!(action["verified_at"].is_null(), "{action}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_refused_command_is_retried_a_bounded_number_of_times_and_then_dead_lettered() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, outbox_id) = hold_command(&app, &token, "0002", "WMS").await;
    let server = stub(503, r#"{"error":"downstream unavailable"}"#, false).await;
    let worker = config(&server.base_url, "WMS", "worker-a");

    let first = run_once(&app.app_pool, &worker).await.expect("first run");
    assert_eq!(first.claimed, 1, "{first:?}");
    assert_eq!(first.failed, 1, "{first:?}");

    let message = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(message["status"], "PENDING", "{message}");
    assert_eq!(message["attempts"], 1, "{message}");
    assert!(
        message["last_error"]
            .as_str()
            .unwrap_or_default()
            .contains("503"),
        "the failure must stay visible: {message}"
    );
    assert!(
        message["next_attempt_at"].is_string(),
        "a failure must back off instead of spinning: {message}"
    );

    // The backoff is real: nothing is due yet.
    let blocked = run_once(&app.app_pool, &worker).await.expect("second run");
    assert_eq!(blocked.claimed, 0, "{blocked:?}");
    assert_eq!(server.count(), 1, "the backoff must hold");

    for expected in 2..=5 {
        fast_forward(&app, &outbox_id).await;
        let report = run_once(&app.app_pool, &worker).await.expect("retry");
        assert_eq!(report.claimed, 1, "{report:?}");
        let message = outbox_message(&app, &token, &outbox_id).await;
        assert_eq!(message["attempts"], expected, "{message}");
        if expected < 5 {
            assert_eq!(message["status"], "PENDING", "{message}");
            assert_eq!(report.dead_lettered, 0, "{report:?}");
        } else {
            assert_eq!(message["status"], "DEAD_LETTER", "{message}");
            assert_eq!(report.dead_lettered, 1, "{report:?}");
            assert!(message["dead_lettered_at"].is_string(), "{message}");
        }
    }
    assert_eq!(server.count(), 5, "the bound is five attempts");

    // A dead letter is never retried automatically, not even once the backoff
    // has elapsed.
    fast_forward(&app, &outbox_id).await;
    let after = run_once(&app.app_pool, &worker).await.expect("after");
    assert_eq!(after.claimed, 0, "{after:?}");
    assert_eq!(server.count(), 5, "a dead letter must stay dead");

    app.cleanup().await;
}

#[tokio::test]
async fn a_live_claim_blocks_a_second_worker_and_an_expired_claim_is_taken_over() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, outbox_id) = hold_command(&app, &token, "0003", "WMS").await;
    let server = stub(200, r#"{"accepted":true}"#, false).await;

    let first = claim_next(&app.app_pool, &config(&server.base_url, "WMS", "worker-a"))
        .await
        .expect("first claim")
        .expect("a pending command must be claimable");
    assert_eq!(first.id.to_string(), outbox_id, "the command is claimed");
    assert_eq!(first.target_system, "WMS");

    let blocked = claim_next(&app.app_pool, &config(&server.base_url, "WMS", "worker-b"))
        .await
        .expect("second claim");
    assert!(
        blocked.is_none(),
        "a live claim must block a second worker: {blocked:?}"
    );

    let message = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(message["claimed_by"], "worker-a", "{message}");
    assert_eq!(message["status"], "PENDING", "{message}");
    assert_eq!(message["attempts"], 0, "{message}");

    // The worker crashed: the lease expires and the command must not be stranded.
    app.admin_pool
        .execute(
            format!(
                "UPDATE outbox_messages
                    SET claim_expires_at = now() - interval '1 second'
                  WHERE id = '{outbox_id}'"
            )
            .as_str(),
        )
        .await
        .expect("expire the lease");

    let taken_over = claim_next(&app.app_pool, &config(&server.base_url, "WMS", "worker-b"))
        .await
        .expect("takeover claim")
        .expect("an expired claim must be taken over");
    assert_eq!(taken_over.id.to_string(), outbox_id);

    let message = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(message["claimed_by"], "worker-b", "{message}");
    assert_eq!(server.count(), 0, "claiming must not deliver");

    app.cleanup().await;
}

#[tokio::test]
async fn a_platform_notification_is_never_claimed() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    source_fact(&app, "LIMS-WORKER-0004").await;
    let server = stub(200, r#"{"accepted":true}"#, false).await;

    let report = run_once(&app.app_pool, &config(&server.base_url, "WMS", "worker-a"))
        .await
        .expect("run the worker");
    assert_eq!(report.claimed, 0, "{report:?}");
    assert_eq!(server.count(), 0, "only commands have a delivery target");

    let (status, listed) = send(&app, Req::get("/api/v1/outbox").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let items = listed["items"].as_array().expect("items");
    assert!(
        !items.is_empty(),
        "the notification must be visible: {listed}"
    );
    for item in items {
        assert_eq!(item["status"], "PENDING", "{item}");
        assert_eq!(item["attempts"], 0, "{item}");
        assert!(item["claimed_by"].is_null(), "{item}");
    }

    app.cleanup().await;
}

#[tokio::test]
async fn a_command_for_a_system_without_an_endpoint_is_left_for_a_human() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, outbox_id) = hold_command(&app, &token, "0005", "WMS").await;
    let server = stub(200, r#"{"accepted":true}"#, false).await;

    let report = run_once(&app.app_pool, &config(&server.base_url, "ERP", "worker-a"))
        .await
        .expect("run the worker");
    assert_eq!(report.claimed, 0, "{report:?}");
    assert_eq!(server.count(), 0);

    let message = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(message["status"], "PENDING", "{message}");
    assert_eq!(message["attempts"], 0, "{message}");
    assert!(message["claimed_by"].is_null(), "{message}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_timeout_is_a_recorded_failure_and_never_a_silent_success() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, outbox_id) = hold_command(&app, &token, "0006", "WMS").await;
    let server = stub(200, "{}", true).await;

    let mut worker = config(&server.base_url, "WMS", "worker-a");
    worker.request_timeout = Duration::from_millis(250);

    let report = run_once(&app.app_pool, &worker).await.expect("run");
    assert_eq!(report.claimed, 1, "{report:?}");
    assert_eq!(report.delivered, 0, "{report:?}");
    assert_eq!(report.failed, 1, "{report:?}");

    let message = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(message["status"], "PENDING", "{message}");
    assert_eq!(message["attempts"], 1, "{message}");
    assert!(message["published_at"].is_null(), "{message}");
    assert!(
        message["last_error"]
            .as_str()
            .unwrap_or_default()
            .contains("timeout"),
        "a timeout must be recorded as such: {message}"
    );
    assert!(message["claimed_by"].is_null(), "{message}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_unreachable_endpoint_is_a_recorded_failure() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, outbox_id) = hold_command(&app, &token, "0007", "WMS").await;

    // Port 1 on the loopback interface is not listening.
    let mut worker = config("http://127.0.0.1:1", "WMS", "worker-a");
    worker.request_timeout = Duration::from_millis(500);

    let report = run_once(&app.app_pool, &worker).await.expect("run");
    assert_eq!(report.claimed, 1, "{report:?}");
    assert_eq!(report.failed, 1, "{report:?}");

    let message = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(message["status"], "PENDING", "{message}");
    assert_eq!(message["attempts"], 1, "{message}");
    assert!(message["claimed_by"].is_null(), "{message}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_human_replay_is_immediately_claimable_again() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, outbox_id) = hold_command(&app, &token, "0008", "WMS").await;
    let server = stub(503, r#"{"error":"downstream unavailable"}"#, false).await;
    let worker = config(&server.base_url, "WMS", "worker-a");

    for _ in 0..5 {
        fast_forward(&app, &outbox_id).await;
        run_once(&app.app_pool, &worker).await.expect("attempt");
    }
    let dead = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(dead["status"], "DEAD_LETTER", "{dead}");

    let (status, replayed) = send(
        &app,
        Req::post(&format!("/api/v1/outbox/{outbox_id}/replay"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({"reason": "源系统恢复，人工重放", "dry_run": false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replayed}");

    let server = stub(200, r#"{"accepted":true}"#, false).await;
    let worker = config(&server.base_url, "WMS", "worker-a");
    let report = run_once(&app.app_pool, &worker)
        .await
        .expect("after replay");
    assert_eq!(report.claimed, 1, "{report:?}");
    assert_eq!(report.delivered, 1, "{report:?}");

    let message = outbox_message(&app, &token, &outbox_id).await;
    assert_eq!(message["status"], "PUBLISHED", "{message}");
    assert_eq!(message["attempts"], 1, "{message}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_claimed_command_is_never_delivered_twice_by_two_workers() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (_, outbox_id) = hold_command(&app, &token, "0009", "WMS").await;
    let server = stub(200, r#"{"accepted":true}"#, false).await;

    let first = claim_next(&app.app_pool, &config(&server.base_url, "WMS", "worker-a"))
        .await
        .expect("claim")
        .expect("claimable");
    assert_eq!(first.id.to_string(), outbox_id);

    // A second worker sees the live claim and does nothing at all.
    let second = run_once(&app.app_pool, &config(&server.base_url, "WMS", "worker-b"))
        .await
        .expect("second worker");
    assert_eq!(second.claimed, 0, "{second:?}");
    assert_eq!(server.count(), 0);

    app.cleanup().await;
}

#[tokio::test]
async fn the_worker_only_ever_touches_its_own_tenant() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    hold_command(&app, &token, "0010", "WMS").await;
    let server = stub(200, r#"{"accepted":true}"#, false).await;

    let mut worker = config(&server.base_url, "WMS", "worker-a");
    worker.tenant_id = TENANT_B;

    let report = run_once(&app.app_pool, &worker).await.expect("run");
    assert_eq!(report.claimed, 0, "{report:?}");
    assert_eq!(server.count(), 0);

    let message = outbox_message(&app, &token, &hold_command_id(&app).await).await;
    assert_eq!(message["status"], "PENDING", "{message}");
    assert_eq!(message["attempts"], 0, "{message}");

    app.cleanup().await;
}

/// Reads the single command message of tenant A straight from the database.
async fn hold_command_id(app: &TestApp) -> String {
    let row = sqlx::query(
        "SELECT id FROM outbox_messages
          WHERE tenant_id = $1 AND cloudevent->'data'->>'target_source_system' = 'WMS'
          ORDER BY created_at DESC LIMIT 1",
    )
    .bind(TENANT_A)
    .fetch_one(&app.admin_pool)
    .await
    .expect("the command row");
    row.get::<uuid::Uuid, _>("id").to_string()
}

#[tokio::test]
async fn fleet_routes_each_tenants_commands_to_its_own_endpoint() {
    let app = create_app().await;
    let server_a = stub(200, r#"{"accepted":true}"#, false).await;
    let server_b = stub(200, r#"{"accepted":true}"#, false).await;
    let id_a = uuid::Uuid::new_v4();
    let id_b = uuid::Uuid::new_v4();
    for (id, tenant) in [(id_a, TENANT_A), (id_b, TENANT_B)] {
        sqlx::query("INSERT INTO outbox_messages (id, tenant_id, cloudevent) VALUES ($1, $2, $3)")
            .bind(id).bind(tenant)
            .bind(json!({"id": id.to_string(), "data": {"tenant_id": tenant.to_string(), "target_source_system": "WMS"}}))
            .execute(&app.admin_pool).await.unwrap();
    }
    let fleet = WorkerFleet::from_json(&json!([
        {"tenant_id": TENANT_A, "endpoints": {"WMS": {"url": format!("{}/commands", server_a.base_url)}}},
        {"tenant_id": TENANT_B, "endpoints": {"WMS": {"url": format!("{}/commands", server_b.base_url)}}}
    ]).to_string()).unwrap();
    let reports = run_fleet_once(&app.app_pool, &fleet).await;
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].1.as_ref().unwrap().delivered, 1);
    assert_eq!(reports[1].1.as_ref().unwrap().delivered, 1);
    assert!(server_a.last().contains(&id_a.to_string()));
    assert!(!server_a.last().contains(&id_b.to_string()));
    assert!(server_b.last().contains(&id_b.to_string()));
    assert!(!server_b.last().contains(&id_a.to_string()));
    app.cleanup().await;
}

#[tokio::test]
async fn fleet_continues_other_tenants_when_one_is_paused() {
    let app = create_app().await;
    let server = stub(200, r#"{"accepted":true}"#, false).await;
    sqlx::query("UPDATE tenants SET status = 'SUSPENDED' WHERE id = $1")
        .bind(TENANT_A)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let id = uuid::Uuid::new_v4();
    sqlx::query("INSERT INTO outbox_messages (id, tenant_id, cloudevent) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(TENANT_B)
        .bind(json!({"id": id.to_string(), "data": {"target_source_system": "WMS"}}))
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let fleet = WorkerFleet::from_json(&json!([
        {"tenant_id": TENANT_A, "endpoints": {"WMS": {"url": format!("{}/commands", server.base_url)}}},
        {"tenant_id": TENANT_B, "endpoints": {"WMS": {"url": format!("{}/commands", server.base_url)}}}
    ]).to_string()).unwrap();
    let reports = run_fleet_once(&app.app_pool, &fleet).await;
    assert!(reports[0].1.is_err());
    assert_eq!(reports[1].1.as_ref().unwrap().delivered, 1);
    assert_eq!(server.count(), 1);
    app.cleanup().await;
}

#[tokio::test]
async fn paused_tenant_retains_an_in_flight_delivery_outcome_but_cannot_claim_again() {
    let app = create_app().await;
    let id = uuid::Uuid::new_v4();
    sqlx::query("INSERT INTO outbox_messages (id, tenant_id, cloudevent) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(TENANT_A)
        .bind(json!({"id": id.to_string(), "data": {"target_source_system": "WMS"}}))
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let worker = config("http://127.0.0.1:9000", "WMS", "in-flight-worker");
    let message = claim_next(&app.app_pool, &worker).await.unwrap().unwrap();
    sqlx::query("UPDATE tenants SET status = 'SUSPENDED' WHERE id = $1")
        .bind(TENANT_A)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let state = qms_api::outbox_worker::record_outcome(
        &app.app_pool,
        &worker,
        &message,
        qms_kernel::outbox::DeliveryOutcome::Delivered,
        "HTTP 200",
    )
    .await
    .unwrap();
    assert_eq!(state, qms_kernel::outbox::DeliveryState::Published);
    assert!(claim_next(&app.app_pool, &worker).await.is_err());
    let stored: String = sqlx::query_scalar("SELECT status FROM outbox_messages WHERE id = $1")
        .bind(id)
        .fetch_one(&app.admin_pool)
        .await
        .unwrap();
    assert_eq!(stored, "PUBLISHED");
    app.cleanup().await;
}

#[tokio::test]
async fn suspension_and_delivery_audits_use_the_same_tenant_first_lock_order() {
    let app = create_app().await;
    let id = uuid::Uuid::new_v4();
    sqlx::query("INSERT INTO outbox_messages (id, tenant_id, cloudevent) VALUES ($1, $2, $3)")
        .bind(id)
        .bind(TENANT_A)
        .bind(json!({"id": id.to_string(), "data": {"target_source_system": "WMS"}}))
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let worker = config("http://127.0.0.1:9000", "WMS", "suspension-race");
    let message = claim_next(&app.app_pool, &worker).await.unwrap().unwrap();
    let mut admin = app.admin_pool.begin().await.unwrap();
    sqlx::query("SELECT set_config('app.tenant_id', $1, true)")
        .bind(TENANT_A.to_string())
        .execute(&mut *admin)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM tenants WHERE id = $1 FOR UPDATE")
        .bind(TENANT_A)
        .fetch_one(&mut *admin)
        .await
        .unwrap();
    sqlx::query("UPDATE tenants SET status = 'SUSPENDED' WHERE id = $1")
        .bind(TENANT_A)
        .execute(&mut *admin)
        .await
        .unwrap();
    let pool = app.app_pool.clone();
    let delivery = tokio::spawn(async move {
        qms_api::outbox_worker::record_outcome(
            &pool,
            &worker,
            &message,
            qms_kernel::outbox::DeliveryOutcome::Delivered,
            "HTTP 200",
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE datname = current_database() AND usename = 'qms_app' AND wait_event_type = 'Lock')",
            ).fetch_one(&app.admin_pool).await.unwrap();
            if blocked { break; }
            tokio::task::yield_now().await;
        }
    }).await.expect("delivery should wait on tenant lock");
    let audited = tokio::time::timeout(
        Duration::from_secs(5),
        qms_api::db::append_audit(
            &mut admin,
            qms_api::db::AuditParams::new(
                TENANT_A,
                "SYSTEM",
                TENANT_A,
                "TENANT_STATUS_CHANGED",
                "SECURITY",
                json!({"status": "SUSPENDED"}),
            ),
        ),
    )
    .await;
    match audited {
        Ok(Ok(_)) => admin.commit().await.unwrap(),
        _ => {
            admin.rollback().await.unwrap();
            panic!("tenant suspension audit must not deadlock with delivery");
        }
    }
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(5), delivery)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        qms_kernel::outbox::DeliveryState::Published
    );
    app.cleanup().await;
}

#[test]
fn fleet_rejects_duplicate_tenants_empty_routes_and_header_injection() {
    let tenant = TENANT_A;
    for raw in [
        "[]".to_string(),
        json!([{"tenant_id": tenant, "endpoints": {}}]).to_string(),
        json!([
            {"tenant_id": tenant, "endpoints": {"WMS": {"url": "http://127.0.0.1:9000/commands"}}},
            {"tenant_id": tenant, "endpoints": {"WMS": {"url": "http://127.0.0.1:9001/commands"}}}
        ]).to_string(),
        json!([{"tenant_id": tenant, "endpoints": {"WMS": {"url": "http://127.0.0.1:9000/commands", "token": "safe\r\nInjected: value"}}}]).to_string(),
    ] {
        assert!(WorkerFleet::from_json(&raw).is_err());
    }
}
