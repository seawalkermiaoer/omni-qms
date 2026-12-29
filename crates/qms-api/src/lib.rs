//! OMNI-QMS HTTP surface.
//!
//! Every tenant-scoped request opens a transaction that pins `app.tenant_id`
//! from the authenticated server-side context only, and PostgreSQL row level
//! security does the rest. Identity is never read from caller headers.

pub mod auth;
pub mod config;
pub mod crypto;
pub mod db;
pub mod error;
pub mod middleware;
pub mod openapi;
pub mod outbox_worker;
pub mod routes;
pub mod seed;
pub mod sso;
pub mod state;
pub mod storage;
pub mod tenant_admin;

use axum::routing::{delete, get, patch, post, put};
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
    use routes::{
        acceptance, actors, admin, attachments, audit, contract, contract_manufacturing,
        delegations, delivery, events, exports, genealogy, interception, objects, outbox, platform,
        qualification, quality, responsibility, retention, sites, source, sso, sync,
    };

    let api = Router::new()
        .route("/platform/bootstrap", get(platform::bootstrap_handler))
        .route("/auth/login", post(platform::login_handler))
        .route("/auth/logout", post(platform::logout_handler))
        .route("/auth/me", get(platform::me))
        .route(
            "/auth/signing-password",
            put(platform::set_signing_password_handler),
        )
        .route("/auth/sso/{provider}/authorize", get(sso::authorize))
        .route("/auth/sso/{provider}/callback", get(sso::callback))
        .route("/auth/sso/exchange", post(sso::exchange_ticket))
        .route("/sites", get(sites::list_visible_sites))
        .route(
            "/admin/branding",
            get(admin::get_branding).put(admin::update_branding),
        )
        .route(
            "/admin/sites",
            get(sites::list_admin_sites).post(sites::create_site),
        )
        .route("/admin/sites/{id}", patch(sites::update_site))
        .route("/admin/sso/providers", get(admin::list_sso_providers))
        .route(
            "/admin/sso/providers/{provider}",
            put(admin::upsert_sso_provider),
        )
        .route(
            "/admin/actors",
            get(admin::list_admin_actors).post(admin::create_admin_actor),
        )
        .route("/admin/actors/{id}", patch(admin::update_admin_actor))
        .route(
            "/admin/actors/{id}/external-identities",
            post(admin::bind_external_identity),
        )
        .route(
            "/admin/actors/{id}/external-identities/{provider}",
            delete(admin::unbind_external_identity),
        )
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
        .route(
            "/source-records/{id}/deletions",
            post(source::create_deletion),
        )
        .route("/source-ingest-failures", get(source::list_ingest_failures))
        .route(
            "/source-ingest-failures/{id}/replay",
            post(source::replay_ingest_failure),
        )
        .route(
            "/sync-runs",
            post(sync::declare_sync_run).get(sync::list_sync_runs),
        )
        .route("/sync-runs/{id}", get(sync::sync_run_detail))
        .route(
            "/sync-runs/{id}/explanations",
            post(sync::record_explanation),
        )
        .route("/source-freshness", get(sync::list_source_freshness))
        .route(
            "/source-freshness/{source_system}",
            put(sync::set_freshness_policy),
        )
        .route(
            "/source-responsibilities",
            get(responsibility::list_source_responsibilities),
        )
        .route(
            "/source-responsibilities/{source_system}",
            put(responsibility::set_source_responsibility),
        )
        .route("/source-contracts", get(contract::list_source_contracts))
        .route(
            "/source-contracts/{source_system}",
            put(contract::set_source_contract),
        )
        .route(
            "/source-contracts/{source_system}/readiness",
            get(contract::contract_readiness),
        )
        .route(
            "/source-interception/{source_system}",
            get(interception::get_source_interception).put(interception::set_source_interception),
        )
        .route("/delivery/package", get(delivery::delivery_package))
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
            "/events/{id}/ai-generation",
            get(events::event_ai_generation),
        )
        .route("/qualification/blocks", get(qualification::my_blocks))
        .route(
            "/containment-actions",
            post(quality::create_containment).get(quality::list_containment),
        )
        .route(
            "/containment-actions/{id}/source-ack",
            post(quality::source_ack),
        )
        .route(
            "/containment-actions/{id}/manual-fallback",
            post(quality::manual_fallback),
        )
        .route(
            "/capas",
            post(quality::create_capa).get(quality::list_capas),
        )
        .route(
            "/capas/{id}/effectiveness",
            post(quality::capa_effectiveness),
        )
        .route(
            "/recalls",
            post(quality::create_recall).get(quality::list_recalls),
        )
        .route("/recalls/{id}/quantities", post(quality::recall_quantities))
        .route("/recalls/{id}/statutory", post(quality::record_statutory))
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
        .route(
            "/attachments",
            post(attachments::capture_attachment)
                .get(attachments::list_attachments)
                // The outer middleware already caps a body at 8 MiB; the
                // extractor default of 2 MiB would reject base64 evidence.
                .layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/attachments/{id}", get(attachments::attachment_detail))
        .route(
            "/attachments/{id}/content",
            get(attachments::attachment_content),
        )
        .route("/exports", get(exports::export_records))
        .route("/outbox", get(outbox::list_outbox))
        .route("/outbox/{id}/replay", post(outbox::replay_outbox))
        .route(
            "/outbox/{id}/delivery-attempt",
            post(outbox::delivery_attempt),
        )
        .route(
            "/retention/rules",
            post(retention::create_rule).get(retention::list_rules),
        )
        .route(
            "/retention/objects/{object_type}/{object_id}",
            get(retention::evaluate_object_endpoint),
        )
        .route("/retention/holds", post(retention::place_hold))
        .route(
            "/retention/holds/{id}/release",
            post(retention::release_hold),
        )
        .route("/retention/disposals", post(retention::approve_disposal))
        .route("/acceptance/rounds", post(acceptance::record_round))
        .route("/acceptance/gates", get(acceptance::list_gates))
        .route("/acceptance/gates/{gate}", get(acceptance::gate_detail))
        .route(
            "/acceptance/gates/{gate}/close",
            post(acceptance::close_gate),
        )
        .route(
            "/acceptance/gates/{gate}/sign-off",
            post(acceptance::sign_off),
        )
        .route(
            "/acceptance/gates/{gate}/defects/{defect_ref}/resolve",
            post(acceptance::resolve_defect),
        )
        .route(
            "/acceptance/gates/{gate}/defects/{defect_ref}/waive",
            post(acceptance::waive_defect_endpoint),
        )
        .route(
            "/acceptance/baselines",
            post(acceptance::record_baseline).get(acceptance::list_baselines),
        )
        .route("/genealogy/lots", post(genealogy::register_lot))
        .route("/genealogy/edges", post(genealogy::record_edge))
        .route("/genealogy/trace-back", get(genealogy::trace_back_endpoint))
        .route(
            "/genealogy/trace-forward",
            get(genealogy::trace_forward_endpoint),
        )
        .route(
            "/contract-manufacturing/agreements",
            post(contract_manufacturing::create_agreement)
                .get(contract_manufacturing::list_agreements),
        )
        .route(
            "/contract-manufacturing/agreements/{id}",
            get(contract_manufacturing::agreement_detail),
        )
        .route(
            "/contract-manufacturing/agreements/{id}/confirmations",
            post(contract_manufacturing::confirm_agreement),
        )
        .route(
            "/contract-manufacturing/agreements/{id}/evidence",
            post(contract_manufacturing::record_evidence),
        )
        .route(
            "/contract-manufacturing/agreements/{id}/report-obligations",
            post(contract_manufacturing::create_report_obligation),
        )
        .route(
            "/contract-manufacturing/report-obligations",
            get(contract_manufacturing::list_report_obligations),
        )
        .route(
            "/contract-manufacturing/report-obligations/{id}/submit",
            post(contract_manufacturing::submit_report),
        )
        .route("/openapi.json", get(openapi_document))
        .route("/actors/{id}/site-scope", post(actors::set_site_scope))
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
