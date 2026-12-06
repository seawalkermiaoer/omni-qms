//! Real PostgreSQL tests: the daily / weekly / monthly duty chain.
//!
//! Final plan sections 6 and 7.5: real OA duty and rectification facts are read
//! and missed, late, proxy-signed and unclosed work is surfaced. A fact that is
//! not a gap never produces a finding, a duty rule may only read OA evidence,
//! and an agent may not create a duty finding at all — it may only summarise
//! what the evidence already says.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};

async fn oa_fact(app: &TestApp, record_id: &str, payload: Value) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_B_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "OA",
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": "2026-12-01T08:00:00Z",
                "unit": "duty_record",
                "payload": payload,
                "sync_run_id": "SYNC-OA-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "oa fact: {created}");
    created
}

async fn duty_finding(
    app: &TestApp,
    source_id: &str,
    rule_id: &str,
    title: &str,
) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_B_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": source_id,
                "rule_id": rule_id,
                "severity": "MAJOR",
                "title": title,
                "description": "deterministic duty rule fired on OA evidence",
                "dry_run": false
            })),
    )
    .await
}

fn compliant_duty() -> Value {
    json!({
        "duty_type": "DAILY_CHECK",
        "duty_status": "COMPLETED",
        "performed_by": "EMP-100",
        "signed_by": "EMP-100",
        "due_at": "2026-12-01T08:00:00Z",
        "performed_at": "2026-12-01T07:30:00Z",
        "issue_status": "CLOSED"
    })
}

#[tokio::test]
async fn missed_late_proxy_signed_and_unclosed_duties_become_deterministic_events() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let missed = oa_fact(
        &app,
        "OA-DUTY-0001",
        json!({"duty_type": "DAILY_CHECK", "duty_status": "MISSED"}),
    )
    .await;
    let late = oa_fact(
        &app,
        "OA-DUTY-0002",
        json!({
            "duty_type": "WEEKLY_INSPECTION",
            "duty_status": "COMPLETED",
            "due_at": "2026-12-01T08:00:00Z",
            "performed_at": "2026-12-02T09:15:00Z"
        }),
    )
    .await;
    let proxy = oa_fact(
        &app,
        "OA-DUTY-0003",
        json!({
            "duty_type": "MONTHLY_DISPATCH",
            "duty_status": "COMPLETED",
            "performed_by": "EMP-100",
            "signed_by": "EMP-200"
        }),
    )
    .await;
    let unclosed = oa_fact(
        &app,
        "OA-DUTY-0004",
        json!({"duty_type": "DAILY_CHECK", "duty_status": "COMPLETED", "issue_status": "OPEN"}),
    )
    .await;

    for (source, rule_id, title) in [
        (&missed, "RULE_DUTY_MISSED", "每日检查漏做"),
        (&late, "RULE_DUTY_LATE", "每周排查迟做"),
        (&proxy, "RULE_DUTY_PROXY_SIGNED", "月度调度代签"),
        (&unclosed, "RULE_DUTY_ISSUE_OPEN", "整改问题未关闭"),
    ] {
        let (status, event) =
            duty_finding(&app, source["id"].as_str().unwrap(), rule_id, title).await;
        assert_eq!(status, StatusCode::CREATED, "{rule_id}: {event}");
        assert_eq!(event["rule_id"], rule_id, "{event}");
        assert_eq!(event["rule_matched"], true, "{rule_id}: {event}");
    }

    let (status, listed) = send(&app, Req::get("/api/v1/events").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let items = listed["items"].as_array().expect("items");
    assert_eq!(items.len(), 4, "{listed}");
    for title in [
        "每日检查漏做",
        "每周排查迟做",
        "月度调度代签",
        "整改问题未关闭",
    ] {
        assert!(
            items.iter().any(|item| item["title"] == title),
            "{title} must be listed: {listed}"
        );
    }

    app.cleanup().await;
}

#[tokio::test]
async fn a_compliant_duty_creates_no_event() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let fact = oa_fact(&app, "OA-DUTY-OK-0001", compliant_duty()).await;

    for rule_id in [
        "RULE_DUTY_MISSED",
        "RULE_DUTY_LATE",
        "RULE_DUTY_PROXY_SIGNED",
        "RULE_DUTY_ISSUE_OPEN",
    ] {
        let (status, body) = duty_finding(
            &app,
            fact["id"].as_str().unwrap(),
            rule_id,
            "must not be created",
        )
        .await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{rule_id}: {body}"
        );
        assert_eq!(error_code(&body), "RULE_NOT_MATCHED", "{rule_id}: {body}");
        assert_error_shape(&body);
    }

    let (status, listed) = send(&app, Req::get("/api/v1/events").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(
        listed["items"].as_array().expect("items").len(),
        0,
        "a compliant duty must not produce a finding: {listed}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn a_duty_rule_may_not_read_another_source_system() {
    let app = create_app().await;

    let (status, lims) = send(
        &app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "source_record_id": "LIMS-DUTY-0001",
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": "2026-12-01T08:00:00Z",
                "unit": "cfu_per_25g",
                "payload": {"duty_status": "MISSED"},
                "sync_run_id": "SYNC-TEST-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{lims}");

    let (status, body) = send(
        &app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": lims["id"].as_str().unwrap(),
                "rule_id": "RULE_DUTY_MISSED",
                "severity": "MAJOR",
                "title": "must not be created",
                "description": "OA duty rule against LIMS evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(error_code(&body), "RULE_SOURCE_SYSTEM_MISMATCH", "{body}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_agent_may_not_create_a_duty_finding() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let fact = oa_fact(
        &app,
        "OA-DUTY-AGENT-0001",
        json!({"duty_type": "DAILY_CHECK", "duty_status": "MISSED"}),
    )
    .await;

    let (status, body) = send(
        &app,
        Req::post("/api/v1/events/from-source")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": fact["id"].as_str().unwrap(),
                "rule_id": "RULE_DUTY_MISSED",
                "severity": "MAJOR",
                "title": "agent written duty finding",
                "description": "an agent may only summarise evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_error_shape(&body);

    let (status, listed) = send(&app, Req::get("/api/v1/events").token(&token)).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    assert_eq!(
        listed["items"].as_array().expect("items").len(),
        0,
        "an agent must not be able to write a duty finding: {listed}"
    );

    app.cleanup().await;
}
