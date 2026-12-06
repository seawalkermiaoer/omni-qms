//! Real PostgreSQL tests: statutory recall clocks (final plan sections 7.7 and 8).
//!
//! The system reminds and collects evidence. It never decides on its own that a
//! recall may skip a statutory step, and a public notice is never exempt by
//! default.

mod common;

use common::*;
use serde_json::{json, Value};

fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339()
}

fn hours_ago(hours: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::hours(hours)).to_rfc3339()
}

fn days_ago(days: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::days(days)).to_rfc3339()
}

fn days_from_now(days: i64) -> String {
    (chrono::Utc::now() + chrono::Duration::days(days)).to_rfc3339()
}

async fn create_recall(app: &TestApp, token: &str, level: &str, started_at: &str) -> String {
    let (status, recall) = send(
        app,
        Req::post("/api/v1/recalls")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "recall_level": level,
                "scope": "LOT-2026-0001",
                "started_at": started_at,
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "{recall}");
    recall["id"].as_str().expect("recall id").to_string()
}

fn codes(body: &Value) -> Vec<String> {
    body["clock_assessment"]["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|finding| finding["code"].as_str().unwrap_or_default().to_string())
        .collect()
}

async fn fetch_recall(app: &TestApp, token: &str, recall_id: &str) -> Value {
    let (status, body) = send(app, Req::get("/api/v1/recalls").token(token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    body["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|item| item["id"] == json!(recall_id))
        .cloned()
        .expect("the recall is listed")
}

#[tokio::test]
async fn a_late_start_is_reported_as_overdue_for_the_level() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let recall_id = create_recall(&app, &token, "LEVEL_1", &now_iso()).await;

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/statutory"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({ "risk_known_at": hours_ago(72), "dry_run": false })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(
        codes(&body).contains(&"START_OVERDUE".to_string()),
        "{body}"
    );
    assert_eq!(body["clock_assessment"]["level"], "LEVEL_1");
}

#[tokio::test]
async fn a_start_inside_the_window_is_not_overdue() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let recall_id = create_recall(&app, &token, "LEVEL_3", &now_iso()).await;

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/statutory"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({ "risk_known_at": hours_ago(2), "dry_run": false })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(
        !codes(&body).contains(&"START_OVERDUE".to_string()),
        "{body}"
    );
}

#[tokio::test]
async fn an_extension_only_counts_with_the_regulator_approval_on_record() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let recall_id = create_recall(&app, &token, "LEVEL_1", &days_ago(40)).await;

    let (status, unapproved) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/statutory"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "plan_reported_at": days_ago(40),
                "completed_at": days_ago(1),
                "extension_until": days_from_now(10),
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{unapproved}");
    assert!(
        codes(&unapproved).contains(&"EXTENSION_NOT_APPROVED".to_string()),
        "{unapproved}"
    );
    assert!(
        codes(&unapproved).contains(&"COMPLETION_OVERDUE".to_string()),
        "{unapproved}"
    );

    let (status, approved) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/statutory"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({ "extension_regulator_ref": "REG-2026-0001", "dry_run": false })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{approved}");
    assert!(
        !codes(&approved).contains(&"EXTENSION_NOT_APPROVED".to_string()),
        "{approved}"
    );
    assert!(
        !codes(&approved).contains(&"COMPLETION_OVERDUE".to_string()),
        "{approved}"
    );
}

#[tokio::test]
async fn the_public_notice_exception_is_never_the_default() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let recall_id = create_recall(&app, &token, "LEVEL_2", &now_iso()).await;

    let unknown = fetch_recall(&app, &token, &recall_id).await;
    assert_eq!(unknown["clock_assessment"]["public_notice_required"], true);

    let (status, exempt) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/statutory"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({
                "sold_to_consumers": false,
                "notification_sufficient": true,
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{exempt}");
    assert_eq!(exempt["clock_assessment"]["public_notice_required"], false);

    let (status, failed) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/statutory"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({ "notification_failed_at": now_iso(), "dry_run": false })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{failed}");
    assert_eq!(failed["clock_assessment"]["public_notice_required"], true);
    assert!(
        codes(&failed).contains(&"NOTIFICATION_FAILED".to_string()),
        "{failed}"
    );
}

#[tokio::test]
async fn a_level_one_recall_may_never_be_exempt_from_progress_reports() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let recall_id = create_recall(&app, &token, "LEVEL_1", &now_iso()).await;

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/statutory"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({ "progress_report_exempt": true, "dry_run": false })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{body}");
    assert!(
        codes(&body).contains(&"PROGRESS_EXEMPTION_NOT_ALLOWED".to_string()),
        "{body}"
    );
}

#[tokio::test]
async fn a_dry_run_previews_the_clocks_without_writing() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let recall_id = create_recall(&app, &token, "LEVEL_1", &now_iso()).await;

    let (status, preview) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/statutory"))
            .token(&token)
            .idem(&idem_key())
            .body(json!({ "risk_known_at": hours_ago(72), "dry_run": true })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{preview}");
    assert_eq!(preview["dry_run"], true);
    assert!(
        codes(&preview).contains(&"START_OVERDUE".to_string()),
        "{preview}"
    );

    let stored = fetch_recall(&app, &token, &recall_id).await;
    assert!(
        !codes(&stored).contains(&"START_OVERDUE".to_string()),
        "{stored}"
    );
}

#[tokio::test]
async fn an_agent_may_never_record_statutory_milestones() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let recall_id = create_recall(&app, &token, "LEVEL_2", &now_iso()).await;

    let (status, body) = send(
        &app,
        Req::post(&format!("/api/v1/recalls/{recall_id}/statutory"))
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(json!({ "completed_at": now_iso(), "dry_run": false })),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::FORBIDDEN, "{body}");
    assert_eq!(error_code(&body), "AGENT_G3_REJECTED");
    assert_error_shape(&body);
}
