//! Real PostgreSQL tests for the published contract document.
//!
//! Final plan section 4: the object contract must fix a versioned JSON Schema,
//! an OpenAPI document, the state machine and the traits. The document is part
//! of the contract, so it must be served by the running service rather than
//! maintained as a separate hand-written file that can drift.

mod common;

use common::*;
use qms_kernel::objects::OBJECT_NAMES;

#[tokio::test]
async fn openapi_document_publishes_all_fourteen_object_contracts() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, doc) = send(&app, Req::get("/api/v1/openapi.json").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{doc}");

    assert_eq!(doc["openapi"], "3.1.0");
    assert!(doc["info"]["version"].as_str().is_some(), "info.version");

    let schemas = doc["components"]["schemas"]
        .as_object()
        .expect("components.schemas");
    assert_eq!(OBJECT_NAMES.len(), 14);
    for name in OBJECT_NAMES {
        let schema = schemas
            .get(name)
            .unwrap_or_else(|| panic!("missing schema for {name}"));
        assert_eq!(schema["type"], "object", "{name} must be an object schema");
        assert!(
            schema["required"].as_array().is_some_and(|r| !r.is_empty()),
            "{name} must declare required fields"
        );
        assert!(
            schema["x-qms"]["states"]
                .as_array()
                .is_some_and(|s| !s.is_empty()),
            "{name} must publish its states"
        );
        assert!(
            schema["x-qms"]["initial_state"].as_str().is_some(),
            "{name} must publish its initial state"
        );
        assert!(
            schema["x-qms"]["transitions"].as_array().is_some(),
            "{name} must publish its transitions"
        );
        assert!(
            schema["x-qms"]["workflow_status"].as_str().is_some(),
            "{name} must state whether its workflow is implemented"
        );
    }

    // The document must describe the surface it actually serves.
    for path in [
        "/auth/login",
        "/auth/me",
        "/contracts/objects/{name}",
        "/documents",
        "/source-records",
        "/source-records/{id}/corrections",
        "/events",
        "/events/drafts",
        "/events/from-source",
        "/events/{id}",
        "/events/{id}/transition",
        "/events/{id}/esign",
        "/containment-actions",
        "/containment-actions/{id}/source-ack",
        "/capas",
        "/capas/{id}/effectiveness",
        "/recalls",
        "/recalls/{id}/quantities",
        "/audit",
        "/audit/verify",
        "/auto-oq/run",
        "/delegations",
        "/delegations/{id}/revoke",
        "/objects",
        "/objects/{object_type}/records",
        "/objects/{object_type}/records/{id}",
        "/objects/{object_type}/records/{id}/transition",
        "/objects/{object_type}/records/{id}/esign",
    ] {
        assert!(
            doc["paths"][path].is_object(),
            "path {path} must be documented, got {}",
            doc["paths"]
        );
    }

    assert!(doc["paths"]["/capas"]["get"].is_object());
    assert!(doc["paths"]["/capas"]["post"].is_object());

    let login_schema = &doc["paths"]["/auth/login"]["post"]["requestBody"]["content"]
        ["application/json"]["schema"];
    assert_eq!(
        login_schema["required"],
        serde_json::json!(["company_name", "email", "password"])
    );
    assert_eq!(login_schema["properties"]["company_name"]["type"], "string");
    assert_eq!(login_schema["properties"]["password"]["writeOnly"], true);

    // A contract document is still tenant-scoped surface: no anonymous read.
    let (anonymous, body) = send(&app, Req::get("/api/v1/openapi.json")).await;
    assert_eq!(
        anonymous,
        axum::http::StatusCode::UNAUTHORIZED,
        "anonymous read: {body}"
    );

    app.cleanup().await;
}

#[tokio::test]
async fn openapi_document_matches_the_served_object_contract() {
    let app = create_app().await;
    let token = qa_token(&app).await;

    let (status, doc) = send(&app, Req::get("/api/v1/openapi.json").token(&token)).await;
    assert_eq!(status, axum::http::StatusCode::OK, "{doc}");

    let (status, contract) = send(
        &app,
        Req::get("/api/v1/contracts/objects/QualityEvent").token(&token),
    )
    .await;
    assert_eq!(status, axum::http::StatusCode::OK, "{contract}");

    let published = &doc["components"]["schemas"]["QualityEvent"];
    assert_eq!(published["required"], contract["schema"]["required"]);
    assert_eq!(published["x-qms"]["states"], contract["states"]);
    assert_eq!(
        published["x-qms"]["initial_state"],
        contract["initial_state"]
    );
    assert_eq!(published["x-qms"]["transitions"], contract["transitions"]);
    assert_eq!(
        published["x-qms"]["workflow_status"],
        contract["workflow_status"]
    );

    app.cleanup().await;
}
