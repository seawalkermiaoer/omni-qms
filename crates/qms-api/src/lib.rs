//! OMNI-QMS HTTP surface.
//!
//! Every tenant-scoped request opens a transaction that pins `app.tenant_id`
//! from the authenticated server-side context only, and PostgreSQL row level
//! security does the rest. Identity is never read from caller headers.

pub mod auth;
pub mod config;
pub mod db;
pub mod error;
pub mod middleware;
pub mod openapi;
pub mod routes;
pub mod seed;
pub mod state;

use axum::routing::{get, post};
use axum::Router;

use crate::state::AppState;

/// `GET /api/v1/openapi.json`
async fn openapi_document() -> axum::Json<serde_json::Value> {
    axum::Json(crate::openapi::document())
}

/// Builds the complete HTTP surface.
///
/// Layer order is outermost first: request id, then authentication, then
/// idempotency, then the routes.
pub fn build_router(state: AppState) -> Router {
    use routes::{audit, delegations, events, objects, platform, quality, source};

    let api = Router::new()
        .route("/auth/login", post(platform::login_handler))
        .route("/auth/me", get(platform::me))
        .route("/contracts/objects/{name}", get(platform::object_contract))
        .route("/documents", get(platform::list_documents))
        .route("/documents/{id}", get(platform::document_detail))
        .route(
            "/source-records",
            post(source::create_source_record).get(source::list_source_records),
        )
        .route("/source-records/{id}", get(source::source_record_detail))
        .route(
            "/source-records/{id}/corrections",
            post(source::create_correction),
        )
        .route("/events", get(events::list_events))
        .route("/events/drafts", post(events::create_draft))
        .route("/events/from-source", post(events::create_from_source))
        .route(
            "/events/{id}",
            get(events::event_detail).patch(events::revise_event),
        )
        .route("/events/{id}/transition", post(events::transition_event))
        .route("/events/{id}/esign", post(events::esign_event))
        .route(
            "/containment-actions",
            post(quality::create_containment).get(quality::list_containment),
        )
        .route(
            "/containment-actions/{id}/source-ack",
            post(quality::source_ack),
        )
        .route("/capas", post(quality::create_capa))
        .route(
            "/capas/{id}/effectiveness",
            post(quality::capa_effectiveness),
        )
        .route(
            "/recalls",
            post(quality::create_recall).get(quality::list_recalls),
        )
        .route("/recalls/{id}/quantities", post(quality::recall_quantities))
        .route(
            "/delegations",
            post(delegations::create_delegation).get(delegations::list_delegations),
        )
        .route(
            "/delegations/{id}/revoke",
            post(delegations::revoke_delegation),
        )
        .route("/objects", get(objects::list_contracts))
        .route(
            "/objects/{object_type}/records",
            post(objects::create_record).get(objects::list_records),
        )
        .route(
            "/objects/{object_type}/records/{id}",
            get(objects::record_detail).patch(objects::revise_record),
        )
        .route(
            "/objects/{object_type}/records/{id}/transition",
            post(objects::transition_record),
        )
        .route(
            "/objects/{object_type}/records/{id}/esign",
            post(objects::esign_record),
        )
        .route("/audit", get(audit::list_audit))
        .route("/audit/verify", get(audit::verify_audit))
        .route("/auto-oq/run", get(audit::auto_oq))
        .route("/openapi.json", get(openapi_document))
        .with_state(state.clone());

    Router::new()
        .route("/health", get(platform::health))
        .nest("/api/v1", api)
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::idempotency_middleware,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            middleware::auth_middleware,
        ))
        .layer(axum::middleware::from_fn(middleware::request_id_middleware))
        .with_state(state)
}
