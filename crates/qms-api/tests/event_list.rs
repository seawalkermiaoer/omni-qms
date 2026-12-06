//! Real PostgreSQL tests for `GET /api/v1/events?limit=N`.
//!
//! The list endpoint must return items that are byte-for-byte identical to the
//! single-event endpoint, ordered newest first, and tenant scoped by row level
//! security.

mod common;

use common::*;
use serde_json::{json, Value};
use std::time::Duration;

fn draft_body(title: &str) -> Value {
    json!({
        "title": title,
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

/// Creates one AI drafted event and returns its id.
async fn create_draft(app: &TestApp, title: &str) -> String {
    let (status, body) = send(
        app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(draft_body(title)),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::CREATED, "draft: {body}");
    body["id"].as_str().expect("draft id").to_string()
}

async fn list_events(app: &TestApp, token: &str, query: &str) -> Value {
    let (status, body) = send(
        app,
        Req::get(&format!("/api/v1/events{query}")).token(token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "list: {body}");
    body
}

fn item_ids(list: &Value) -> Vec<String> {
    list["items"]
        .as_array()
        .expect("items must be an array")
        .iter()
        .map(|item| item["id"].as_str().expect("item id").to_string())
        .collect()
}

#[tokio::test]
async fn event_list_items_match_the_single_event_shape() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let first = create_draft(&app, "Synthetic excursion A").await;
    tokio::time::sleep(Duration::from_millis(10)).await;
    let second = create_draft(&app, "Synthetic excursion B").await;

    let list = list_events(&app, &token, "").await;
    let items = list["items"].as_array().expect("items array");
    assert_eq!(items.len(), 2, "{list}");
    assert_eq!(list["total"].as_u64(), Some(2), "{list}");

    for item in items {
        let id = item["id"].as_str().expect("item id");
        let (status, detail) = send(
            &app,
            Req::get(&format!("/api/v1/events/{id}")).token(&token),
        )
        .await;
        assert_eq!(status, axum::http::StatusCode::OK, "{detail}");
        assert_eq!(
            item, &detail,
            "a list item must have exactly the same shape as the detail response"
        );

        // The documented wire fields must all be present.
        for field in [
            "id",
            "biz_code",
            "title",
            "description",
            "severity",
            "status",
            "version",
            "origin",
            "created_by_kind",
            "trait_ref",
            "trait_payload",
            "citations",
            "source_refs",
            "closure_assessment",
            "closed_at",
        ] {
            assert!(
                item.get(field).is_some(),
                "missing wire field {field}: {item}"
            );
        }
        assert!(item["citations"].is_array(), "{item}");
        assert!(item["source_refs"].is_array(), "{item}");
        assert!(
            item["closure_assessment"]["is_clear"].is_boolean(),
            "{item}"
        );
        assert!(item["closure_assessment"]["blockers"].is_array(), "{item}");
    }

    let ids = item_ids(&list);
    assert!(ids.contains(&first) && ids.contains(&second), "{ids:?}");

    app.cleanup().await;
}

#[tokio::test]
async fn event_list_is_ordered_newest_first() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let mut created = Vec::new();
    for index in 0..3 {
        created.push(create_draft(&app, &format!("Synthetic excursion {index}")).await);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let list = list_events(&app, &token, "").await;
    let ids = item_ids(&list);

    let mut expected = created.clone();
    expected.reverse();
    assert_eq!(ids, expected, "the list must be ordered newest first");

    app.cleanup().await;
}

#[tokio::test]
async fn event_list_honours_the_limit_parameter() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let mut created = Vec::new();
    for index in 0..3 {
        created.push(create_draft(&app, &format!("Synthetic excursion {index}")).await);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    created.reverse();

    let limited = list_events(&app, &token, "?limit=2").await;
    assert_eq!(item_ids(&limited), created[..2].to_vec(), "{limited}");
    assert_eq!(limited["total"].as_u64(), Some(2), "{limited}");

    // A non-positive limit falls back to the default page size.
    let fallback = list_events(&app, &token, "?limit=0").await;
    assert_eq!(item_ids(&fallback), created, "{fallback}");

    app.cleanup().await;
}

#[tokio::test]
async fn event_list_is_tenant_scoped_by_row_level_security() {
    let app = create_app().await;
    let token_a = qa_token(&app).await;
    let token_b = tenant_b_token(&app).await;

    let event_id = create_draft(&app, "Synthetic tenant A excursion").await;

    let list_a = list_events(&app, &token_a, "").await;
    assert_eq!(item_ids(&list_a), vec![event_id.clone()], "{list_a}");

    // Tenant B is a different authenticated context; RLS must hide the row.
    let list_b = list_events(&app, &token_b, "").await;
    assert!(
        list_b["items"].as_array().expect("items array").is_empty(),
        "tenant B must not see tenant A events: {list_b}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn event_list_requires_an_authenticated_context() {
    let app = create_app().await;

    let (status, body) = send(&app, Req::get("/api/v1/events")).await;
    assert_eq!(status, axum::http::StatusCode::UNAUTHORIZED, "{body}");
    assert_error_shape(&body);

    app.cleanup().await;
}

#[tokio::test]
async fn event_list_rejects_caller_controlled_identity_headers() {
    let app = create_app().await;
    let token = qa_token(&app).await;
    create_draft(&app, "Synthetic excursion").await;

    let (status, body) = send(
        &app,
        Req::get("/api/v1/events")
            .token(&token)
            .header("X-Tenant-Id", &TENANT_B.to_string()),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::BAD_REQUEST, "{body}");
    assert_eq!(error_code(&body), "CALLER_CONTROLLED_IDENTITY_REJECTED");
    assert_error_shape(&body);

    app.cleanup().await;
}
