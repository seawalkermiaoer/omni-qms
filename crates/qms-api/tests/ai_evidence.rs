//! Final plan section 5: what an agent generation must keep so an audit can
//! replay it, and what a draft without that evidence is refused for.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{json, Value};
use uuid::Uuid;

fn generation() -> Value {
    json!({
        "model": "qms-drafter-2026-11",
        "prompt_version": "draft-v3",
        "input": "冷链温度曲线 2026-11-01 至 2026-11-03",
        "rag_slices": [{
            "source": "controlled_document:dddd0000-0000-0000-0000-000000000001@1.0",
            "text": "clause 4.2 cold chain limit"
        }]
    })
}

fn draft_body(ai_generation: Value) -> Value {
    json!({
        "title": "AI evidence draft",
        "description": "Agent drafted event for human review",
        "severity": "MAJOR",
        "site_id": "SITE-A",
        "citations": [{
            "ref_type": "CONTROLLED_DOCUMENT",
            "ref_id": DOC_EFFECTIVE_ID.to_string(),
            "version": "1.0",
            "quote": "clause 4.2 cold chain limit"
        }],
        "source_refs": [],
        "ai_generation": ai_generation,
        "dry_run": false
    })
}

async fn draft(app: &TestApp, body: Value) -> (StatusCode, Value) {
    send(
        app,
        Req::post("/api/v1/events/drafts")
            .token(AGENT_TOKEN)
            .idem(&idem_key())
            .body(body),
    )
    .await
}

#[tokio::test]
async fn a_draft_without_generation_evidence_is_refused() {
    let app = create_app().await;
    let mut body = draft_body(generation());
    body.as_object_mut()
        .expect("object")
        .remove("ai_generation");

    let (status, response) = draft(&app, body).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{response}");
    assert_eq!(error_code(&response), "AI_GENERATION_EVIDENCE_REQUIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_generation_without_a_model_version_is_refused() {
    let app = create_app().await;
    let mut evidence = generation();
    evidence["model"] = json!("  ");

    let (status, response) = draft(&app, draft_body(evidence)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{response}");
    assert_eq!(error_code(&response), "AI_MODEL_REQUIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_generation_without_a_prompt_version_is_refused() {
    let app = create_app().await;
    let mut evidence = generation();
    evidence["prompt_version"] = json!("");

    let (status, response) = draft(&app, draft_body(evidence)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{response}");
    assert_eq!(error_code(&response), "AI_PROMPT_VERSION_REQUIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn a_generation_without_its_input_is_refused() {
    let app = create_app().await;
    let mut evidence = generation();
    evidence["input"] = json!("");

    let (status, response) = draft(&app, draft_body(evidence)).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{response}");
    assert_eq!(error_code(&response), "AI_INPUT_REQUIRED");

    app.cleanup().await;
}

#[tokio::test]
async fn the_stored_generation_can_be_replayed_and_another_tenant_cannot_read_it() {
    let app = create_app().await;
    let (status, created) = draft(&app, draft_body(generation())).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let event_id = created["id"].as_str().expect("event id").to_string();

    let qa = qa_token(&app).await;
    let (status, replay) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}/ai-generation")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{replay}");
    assert_eq!(replay["event_id"], json!(event_id));
    assert_eq!(replay["model"], json!("qms-drafter-2026-11"));
    assert_eq!(replay["prompt_version"], json!("draft-v3"));
    assert_eq!(
        replay["input"],
        json!("冷链温度曲线 2026-11-01 至 2026-11-03")
    );
    assert_eq!(replay["rag_slices"].as_array().expect("slices").len(), 1);
    assert_eq!(
        replay["rag_slices"][0]["text"],
        json!("clause 4.2 cold chain limit")
    );
    assert_eq!(replay["actor_kind"], json!("AGENT"));

    let other = tenant_b_token(&app).await;
    let (status, refused) = send(
        &app,
        Req::get(&format!("/api/v1/events/{event_id}/ai-generation")).token(&other),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");

    app.cleanup().await;
}

#[tokio::test]
async fn an_event_without_a_generation_has_no_replay() {
    let app = create_app().await;
    let qa = qa_token(&app).await;
    let unknown = Uuid::new_v4();

    let (status, response) = send(
        &app,
        Req::get(&format!("/api/v1/events/{unknown}/ai-generation")).token(&qa),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{response}");

    app.cleanup().await;
}
