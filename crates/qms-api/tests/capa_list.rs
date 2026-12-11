//! Real PostgreSQL coverage for the persistent, tenant-scoped CAPA collection.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::*;
use serde_json::{json, Value};
use tower::ServiceExt;
use uuid::Uuid;

async fn create_capa(app: &TestApp, token: &str, title: &str, event_id: Option<&str>) -> Value {
    let (status, body) = send(
        app,
        Req::post("/api/v1/capas")
            .token(token)
            .idem(&idem_key())
            .body(json!({
                "event_id": event_id,
                "title": title,
                "root_cause": "Synthetic insulation failure",
                "root_cause_evidence": [{
                    "ref_type": "CONTROLLED_DOCUMENT",
                    "ref_id": DOC_EFFECTIVE_ID,
                    "version": "1.0"
                }],
                "criteria": "No excursions during the observation window",
                "metric": "excursion_count",
                "observation_window_start": "2026-11-01T00:00:00Z",
                "observation_window_end": "2026-12-01T00:00:00Z",
                "owner_actor_id": QA_ACTOR_ID,
                "reviewer_actor_id": DIRECTOR_ACTOR_ID,
                "due_date": "2027-01-01T00:00:00Z",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create CAPA: {body}");
    body
}

async fn create_event(app: &TestApp) -> String {
    let source = create_source_record(
        app,
        &idem_key(),
        json!({
            "test_code": "MICRO-01",
            "method_version": "M-1",
            "spec_version": "SPEC-1",
            "status": "ABNORMAL",
            "value": 99
        }),
    )
    .await;
    let (status, body) = send(
        app,
        Req::post("/api/v1/events/from-source")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_record_id": source["id"],
                "rule_id": "RULE_INSPECTION_ABNORMAL",
                "severity": "MAJOR",
                "title": "Synthetic CAPA list event",
                "description": "Deterministic rule on synthetic evidence",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "create event: {body}");
    body["id"].as_str().expect("event id").to_string()
}

async fn list_capas(app: &TestApp, token: &str, query: &str) -> Value {
    let (status, body) = send(app, Req::get(&format!("/api/v1/capas{query}")).token(token)).await;
    assert_eq!(status, StatusCode::OK, "list CAPAs: {body}");
    assert_eq!(
        body["total"],
        json!(body["items"].as_array().unwrap().len())
    );
    body
}

fn item_ids(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .expect("items array")
        .iter()
        .map(|item| item["id"].as_str().expect("CAPA id").to_string())
        .collect()
}

#[tokio::test]
async fn capa_list_returns_an_empty_collection() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let (status, body) = send(&app, Req::get("/api/v1/capas").token(&token)).await;
    // Clean up even when exercising the pre-implementation 405 response.
    app.cleanup().await;
    assert_eq!(status, StatusCode::OK, "list CAPAs: {body}");
    assert_eq!(body, json!({"items": [], "total": 0}));
}

#[tokio::test]
async fn capa_list_rereads_persisted_records_with_the_existing_wire_shape_without_writes() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let created = create_capa(&app, &token, "Synthetic persistent CAPA", None).await;
    let before: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM audit_records), (SELECT count(*) FROM outbox_messages)",
    )
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();

    // A newly built router and new pools have no access to prior request memory.
    let fresh = app_for_database(&app.database, app.object_store_root.clone()).await;
    for _ in 0..2 {
        let listed = list_capas(&fresh, &token, "").await;
        assert_eq!(listed, json!({"items": [created.clone()], "total": 1}));
    }
    assert!(created["event_id"].is_null());
    assert!(created["effectiveness_outcome"].is_null());
    assert!(created["effectiveness_reviewed_at"].is_null());
    assert!(created["root_cause_evidence"].is_array());

    let after: (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM audit_records), (SELECT count(*) FROM outbox_messages)",
    )
    .fetch_one(&app.admin_pool)
    .await
    .unwrap();
    assert_eq!(after, before, "GET must not append audit or outbox records");
    fresh.admin_pool.close().await;
    fresh.app_pool.close().await;
    app.cleanup().await;
}

#[tokio::test]
async fn capa_list_filters_by_event_before_applying_the_limit() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let event_a = create_event(&app).await;
    let event_b = create_event(&app).await;
    let first = create_capa(&app, &token, "Synthetic event A CAPA", Some(&event_a)).await;
    let second = create_capa(&app, &token, "Synthetic event A follow-up", Some(&event_a)).await;
    let other = create_capa(&app, &token, "Synthetic event B CAPA", Some(&event_b)).await;
    create_capa(&app, &token, "Synthetic unlinked CAPA", None).await;

    let all = list_capas(&app, &token, "").await;
    assert_eq!(all["total"], 4);
    let filtered = list_capas(&app, &token, &format!("?event_id={event_a}")).await;
    assert_eq!(filtered["items"], json!([second.clone(), first]));
    let limited = list_capas(&app, &token, &format!("?event_id={event_a}&limit=1")).await;
    assert_eq!(limited["items"], json!([second]));
    let other_list = list_capas(&app, &token, &format!("?event_id={event_b}")).await;
    assert_eq!(other_list["items"], json!([other]));
    let missing = list_capas(&app, &token, &format!("?event_id={}", Uuid::new_v4())).await;
    assert_eq!(missing, json!({"items": [], "total": 0}));
    app.cleanup().await;
}

#[tokio::test]
async fn capa_list_is_ordered_by_created_at_then_id_descending() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let mut ids = Vec::new();
    for index in 0..3 {
        let created = create_capa(
            &app,
            &token,
            &format!("Synthetic ordered CAPA {index}"),
            None,
        )
        .await;
        ids.push(Uuid::parse_str(created["id"].as_str().unwrap()).unwrap());
    }
    ids.sort();
    sqlx::query("UPDATE capas SET created_at = '2026-12-01T00:00:00Z' WHERE tenant_id = $1")
        .bind(TENANT_A)
        .execute(&app.admin_pool)
        .await
        .unwrap();
    // The greatest UUID is older; timestamp ordering must take precedence.
    sqlx::query("UPDATE capas SET created_at = '2026-11-01T00:00:00Z' WHERE id = $1")
        .bind(ids[2])
        .execute(&app.admin_pool)
        .await
        .unwrap();
    let listed = list_capas(&app, &token, "").await;
    assert_eq!(
        item_ids(&listed),
        vec![ids[1].to_string(), ids[0].to_string(), ids[2].to_string()]
    );
    app.cleanup().await;
}

#[tokio::test]
async fn capa_list_limits_default_to_200_and_are_capped_at_1000() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    let created = create_capa(&app, &token, "Synthetic limit fixture", None).await;
    // Only this harness-owned database is populated, using real migrated columns.
    sqlx::query(
        "INSERT INTO capas
            (id, tenant_id, event_id, title, root_cause, root_cause_evidence, criteria, metric,
             observation_window_start, observation_window_end, owner_actor_id, reviewer_actor_id,
             due_date, status, created_by_actor_id, created_at)
         SELECT md5('capa-list-' || n::text)::uuid, tenant_id, event_id, title, root_cause,
                root_cause_evidence, criteria, metric, observation_window_start,
                observation_window_end, owner_actor_id, reviewer_actor_id, due_date, status,
                created_by_actor_id, created_at + n * interval '1 second'
           FROM capas CROSS JOIN generate_series(1, 1004) AS n WHERE id = $1",
    )
    .bind(Uuid::parse_str(created["id"].as_str().unwrap()).unwrap())
    .execute(&app.admin_pool)
    .await
    .unwrap();

    for (query, expected) in [
        ("", 200),
        ("?limit=2", 2),
        ("?limit=0", 200),
        ("?limit=-5", 200),
        ("?limit=1001", 1000),
    ] {
        let listed = list_capas(&app, &token, query).await;
        assert_eq!(listed["total"], expected, "query {query}: {listed}");
    }
    app.cleanup().await;
}

#[tokio::test]
async fn capa_list_is_tenant_scoped_even_with_another_tenants_event_filter() {
    let app = create_app().await;
    let token_a = qa_token(&app).await;
    let token_b = tenant_b_token(&app).await;
    let event_a = create_event(&app).await;
    let capa_a = create_capa(&app, &token_a, "Synthetic tenant A CAPA", Some(&event_a)).await;
    let capa_b = create_capa(&app, &token_b, "Synthetic tenant B CAPA", None).await;
    assert_eq!(capa_a["tenant_id"], json!(TENANT_A));
    assert_eq!(capa_b["tenant_id"], json!(TENANT_B));
    assert_eq!(
        list_capas(&app, &token_a, "").await["items"],
        json!([capa_a])
    );
    assert_eq!(
        list_capas(&app, &token_b, "").await["items"],
        json!([capa_b])
    );
    let hidden = list_capas(&app, &token_b, &format!("?event_id={event_a}")).await;
    assert_eq!(hidden, json!({"items": [], "total": 0}));
    app.cleanup().await;
}

#[tokio::test]
async fn capa_list_preserves_authenticated_read_and_identity_header_boundaries() {
    let app = create_app().await;
    let (status, body) = send(&app, Req::get("/api/v1/capas")).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    assert_error_shape(&body);
    let token = qa_token(&app).await;
    let (status, body) = send(
        &app,
        Req::get("/api/v1/capas")
            .token(&token)
            .header("X-Tenant-Id", &TENANT_B.to_string()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(error_code(&body), "CALLER_CONTROLLED_IDENTITY_REJECTED");
    // Reads use the same ReqCtx boundary as recalls, not CAPA write authorization.
    let operator = login(&app, OPERATOR_EMAIL, OPERATOR_PASSWORD).await;
    assert_eq!(list_capas(&app, &operator, "").await["total"], 0);
    app.cleanup().await;
}

#[tokio::test]
async fn capa_list_rejects_invalid_uuid_and_non_integer_limits_at_query_extraction() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    // Axum query rejections are plain text, so do not use the JSON-only send helper.
    for query in [
        "?event_id=not-a-uuid",
        "?event_id=",
        "?limit=invalid",
        "?limit=9223372036854775808",
    ] {
        let response = app
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/api/v1/capas{query}"))
                    .header("Authorization", format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "query {query}");
    }
    app.cleanup().await;
}
