//! Final plan section 5 and gate 4: an actor may be scoped to a set of sites,
//! and a scoped actor may never read, write or export another site's records.
//! The tenant boundary is unchanged; the site boundary narrows it.

mod common;

use axum::http::StatusCode;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use common::*;
use serde_json::json;
use serde_json::Value;

async fn create_at_site(app: &TestApp, record_id: &str, site: &str) -> Value {
    let (status, body) = send(
        app,
        Req::post("/api/v1/source-records")
            .token(SOURCE_TOKEN)
            .idem(&idem_key())
            .body(json!({
                "source_system": "LIMS",
                "source_record_id": record_id,
                "source_version": "1",
                "site_id": site,
                "occurred_at": "2026-12-01T08:00:00Z",
                "unit": "cfu_per_25g",
                "payload": {"record_category": "LIMS_RESULT"},
                "sync_run_id": "SYNC-SITE-001",
                "object_type": "QUALITY_EVENT",
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body
}

async fn scope_actor(app: &TestApp, email: &str, sites: &[&str]) {
    sqlx::query("UPDATE actors SET site_scope = $1 WHERE email = $2")
        .bind(
            sites
                .iter()
                .map(|site| site.to_string())
                .collect::<Vec<_>>(),
        )
        .bind(email)
        .execute(&app.admin_pool)
        .await
        .expect("scope the actor");
}

fn sites_of(body: &Value) -> Vec<String> {
    body["items"]
        .as_array()
        .expect("items")
        .iter()
        .map(|item| item["site_id"].as_str().unwrap_or_default().to_string())
        .collect()
}

#[tokio::test]
async fn a_site_scoped_actor_never_reads_writes_or_exports_another_site() {
    let app = create_app().await;
    let at_a = create_at_site(&app, "SRC-SITE-A", "SITE-A").await;
    let at_b = create_at_site(&app, "SRC-SITE-B", "SITE-B").await;
    let b_id = at_b["id"].as_str().expect("id").to_string();

    // An unscoped actor still sees the whole tenant.
    let qa = qa_token(&app).await;
    let (status, body) = send(
        &app,
        Req::get("/api/v1/source-records?limit=200").token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(sites_of(&body).contains(&"SITE-B".to_string()), "{body}");

    // Evidence captured on the other site while the actor could still see it.
    let (status, body) = send(
        &app,
        Req::post("/api/v1/attachments")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "object_type": "SOURCE_RECORD",
                "object_id": b_id,
                "kind": "IMAGE",
                "file_name": "other-site.png",
                "content_type": "image/png",
                "content_base64": STANDARD.encode(b"bytes"),
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let other_site_attachment = body["id"].as_str().expect("attachment id").to_string();

    scope_actor(&app, QA_EMAIL, &["SITE-A"]).await;

    // The same session is now scoped to SITE-A.
    let (status, body) = send(
        &app,
        Req::get("/api/v1/source-records?limit=200").token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        sites_of(&body).iter().all(|site| site == "SITE-A"),
        "a scoped actor must only see its own sites: {body}"
    );

    let (status, body) = send(
        &app,
        Req::get(&format!("/api/v1/source-records/{b_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");

    // An export may not carry another site's records out either.
    let (status, body) = send(
        &app,
        Req::get("/api/v1/exports?object_type=SOURCE_RECORD").token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item["site_id"] == "SITE-A"),
        "{body}"
    );

    // Evidence may not be attached to an object in another site.
    let (status, body) = send(
        &app,
        Req::post("/api/v1/attachments")
            .token(&qa)
            .idem(&idem_key())
            .body(json!({
                "object_type": "SOURCE_RECORD",
                "object_id": b_id,
                "kind": "IMAGE",
                "file_name": "other-site.png",
                "content_type": "image/png",
                "content_base64": STANDARD.encode(b"bytes"),
                "dry_run": false
            })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_eq!(error_code(&body), "ATTACHMENT_OBJECT_NOT_FOUND");

    // Evidence already filed on another site's object stays unreachable by id.
    let (status, body) = send(
        &app,
        Req::get(&format!(
            "/api/v1/attachments?object_type=SOURCE_RECORD&object_id={b_id}"
        ))
        .token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(
        body["items"].as_array().expect("items").is_empty(),
        "evidence of another site must not be listed: {body}"
    );

    for suffix in ["", "/content"] {
        let (status, body) = send(
            &app,
            Req::get(&format!(
                "/api/v1/attachments/{other_site_attachment}{suffix}"
            ))
            .token(&qa),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
        assert_eq!(error_code(&body), "ATTACHMENT_NOT_FOUND");
    }

    // A record of the actor's own site is still reachable.
    let a_id = at_a["id"].as_str().expect("id").to_string();
    let (status, body) = send(
        &app,
        Req::get(&format!("/api/v1/source-records/{a_id}")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // The source system itself is not scoped and keeps working.
    let (status, body) = send(
        &app,
        Req::get(&format!("/api/v1/source-records/{b_id}")).token(SOURCE_TOKEN),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_actor_without_a_site_scope_still_sees_the_whole_tenant() {
    let app = create_app().await;
    create_at_site(&app, "SRC-SCOPE-A", "SITE-A").await;
    create_at_site(&app, "SRC-SCOPE-B", "SITE-B").await;

    let director = director_token(&app).await;
    let (status, body) = send(
        &app,
        Req::get("/api/v1/source-records?limit=200").token(&director),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(sites_of(&body).contains(&"SITE-A".to_string()), "{body}");
    assert!(sites_of(&body).contains(&"SITE-B".to_string()), "{body}");

    app.cleanup().await;
}
