//! Real PostgreSQL tests: the deterministic qualification and process rules.
//!
//! Final plan sections 7.1 and 7.3: an expired licence, a revoked authority and a
//! position mismatch must raise evidenced events, and process rules must cover
//! duration, data gaps, calibration and instrument failure. A rule only applies
//! to the source systems it declares, and it never fires on a fact that does not
//! match.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};

async fn source_fact(
    app: &TestApp,
    token: &str,
    source_system: &str,
    record_id: &str,
    payload: Value,
) -> Value {
    let (status, created) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "source_system": source_system,
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": "SITE-A",
                "occurred_at": "2026-12-05T08:00:00Z",
                "unit": "n/a",
                "payload": payload,
                "sync_run_id": "SYNC-QUAL-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "source fact: {created}");
    created
}

async fn event_from_rule(app: &TestApp, record_id: &str, rule_id: &str) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": record_id,
                "rule_id": rule_id,
                "severity": "MAJOR",
                "title": "确定性规则触发",
                "description": "规则命中的源事实",
                "dry_run": false
            })),
    )
    .await
}

#[tokio::test]
async fn an_expired_licence_raises_an_event_and_a_valid_licence_does_not() {
    let app = create_app().await;

    let expired = source_fact(
        &app,
        SOURCE_B_TOKEN,
        "ERP",
        "ERP-LIC-0001",
        json!({
            "license_ref": "LIC-2026-01",
            "expires_at": "2026-11-30T00:00:00Z",
            "as_of": "2026-12-05T00:00:00Z"
        }),
    )
    .await;
    let (status, event) = event_from_rule(
        &app,
        expired["id"].as_str().unwrap(),
        "RULE_LICENSE_EXPIRED",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{event}");
    assert_eq!(event["rule_id"], "RULE_LICENSE_EXPIRED", "{event}");
    assert_eq!(event["origin"], "DETERMINISTIC_RULE", "{event}");
    assert_eq!(
        event["source_refs"][0]["ref_id"],
        expired["id"].as_str().unwrap(),
        "the event must cite the source fact: {event}"
    );

    let valid = source_fact(
        &app,
        SOURCE_B_TOKEN,
        "ERP",
        "ERP-LIC-0002",
        json!({
            "license_ref": "LIC-2026-02",
            "expires_at": "2027-11-30T00:00:00Z",
            "as_of": "2026-12-05T00:00:00Z"
        }),
    )
    .await;
    let (status, refused) =
        event_from_rule(&app, valid["id"].as_str().unwrap(), "RULE_LICENSE_EXPIRED").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(error_code(&refused), "RULE_NOT_MATCHED", "{refused}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_qualification_rule_refuses_a_source_system_it_does_not_apply_to() {
    let app = create_app().await;

    let lims = source_fact(
        &app,
        SOURCE_TOKEN,
        "LIMS",
        "LIMS-QUAL-0001",
        json!({
            "license_ref": "LIC-2026-01",
            "expires_at": "2026-11-30T00:00:00Z",
            "as_of": "2026-12-05T00:00:00Z"
        }),
    )
    .await;
    let (status, refused) =
        event_from_rule(&app, lims["id"].as_str().unwrap(), "RULE_LICENSE_EXPIRED").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
    assert_eq!(
        error_code(&refused),
        "RULE_SOURCE_SYSTEM_MISMATCH",
        "{refused}"
    );

    let (status, unknown) =
        event_from_rule(&app, lims["id"].as_str().unwrap(), "RULE_MADE_UP").await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{unknown}");
    assert_eq!(error_code(&unknown), "RULE_NOT_FOUND", "{unknown}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_revoked_authority_and_a_position_mismatch_raise_events() {
    let app = create_app().await;

    let revoked = source_fact(
        &app,
        SOURCE_B_TOKEN,
        "HR",
        "HR-AUTH-0001",
        json!({
            "authority_ref": "AUTH-01",
            "authority_status": "REVOKED"
        }),
    )
    .await;
    let (status, event) = event_from_rule(
        &app,
        revoked["id"].as_str().unwrap(),
        "RULE_AUTHORITY_REVOKED",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{event}");

    let mismatch = source_fact(
        &app,
        SOURCE_B_TOKEN,
        "HR",
        "HR-POS-0001",
        json!({
            "required_role": "FOOD_SAFETY_OFFICER",
            "held_role": "WAREHOUSE_CLERK"
        }),
    )
    .await;
    let (status, event) = event_from_rule(
        &app,
        mismatch["id"].as_str().unwrap(),
        "RULE_POSITION_MISMATCH",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{event}");

    app.cleanup().await;
}

#[tokio::test]
async fn a_data_gap_an_overdue_calibration_and_an_instrument_failure_raise_events() {
    let app = create_app().await;

    let gap = source_fact(
        &app,
        SOURCE_TOKEN,
        "MES",
        "MES-GAP-0001",
        json!({ "gap_seconds": 3600, "max_gap_seconds": 900 }),
    )
    .await;
    let (status, event) = event_from_rule(&app, gap["id"].as_str().unwrap(), "RULE_DATA_GAP").await;
    assert_eq!(status, StatusCode::CREATED, "{event}");

    let calibration = source_fact(
        &app,
        SOURCE_TOKEN,
        "MES",
        "MES-CAL-0001",
        json!({
            "instrument_ref": "TEMP-01",
            "calibration_due_at": "2026-11-01T00:00:00Z",
            "as_of": "2026-12-05T00:00:00Z"
        }),
    )
    .await;
    let (status, event) = event_from_rule(
        &app,
        calibration["id"].as_str().unwrap(),
        "RULE_CALIBRATION_EXPIRED",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{event}");

    let failure = source_fact(
        &app,
        SOURCE_TOKEN,
        "MES",
        "MES-INST-0001",
        json!({ "instrument_ref": "TEMP-01", "instrument_status": "FAILED" }),
    )
    .await;
    let (status, event) = event_from_rule(
        &app,
        failure["id"].as_str().unwrap(),
        "RULE_INSTRUMENT_FAILURE",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{event}");

    let excursion = source_fact(
        &app,
        SOURCE_TOKEN,
        "MES",
        "MES-TEMP-0001",
        json!({
            "measured_value": 92,
            "limit_min": 80,
            "limit_max": 90,
            "duration_seconds": 1800,
            "limit_duration_seconds": 900
        }),
    )
    .await;
    let (status, event) = event_from_rule(
        &app,
        excursion["id"].as_str().unwrap(),
        "RULE_TEMP_EXCURSION_DURATION",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{event}");

    app.cleanup().await;
}
