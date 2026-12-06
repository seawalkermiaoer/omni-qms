//! Final plan section 5: an agent generation keeps its input, the model and
//! prompt versions it ran with and the retrieved slices it was given, so an
//! audit can replay what was actually used.

use qms_kernel::ai_evidence::{validate_ai_generation, AiEvidenceError, AiGeneration, RagSlice};

fn complete() -> AiGeneration {
    AiGeneration {
        model: "qms-drafter-2026-11".to_string(),
        prompt_version: "draft-v3".to_string(),
        input: "冷链温度曲线 2026-11-01 至 2026-11-03".to_string(),
        rag_slices: vec![RagSlice {
            source: "controlled_document:dddd0000-0000-0000-0000-000000000001@1.0".to_string(),
            text: "clause 4.2 cold chain limit".to_string(),
        }],
    }
}

#[test]
fn a_complete_generation_is_accepted() {
    assert_eq!(validate_ai_generation(&complete()), Ok(()));
}

#[test]
fn a_generation_that_retrieved_nothing_is_still_complete() {
    let mut generation = complete();
    generation.rag_slices.clear();
    assert_eq!(validate_ai_generation(&generation), Ok(()));
}

#[test]
fn the_model_version_is_required() {
    let mut generation = complete();
    generation.model = "   ".to_string();
    assert_eq!(
        validate_ai_generation(&generation),
        Err(AiEvidenceError::ModelRequired)
    );
}

#[test]
fn the_prompt_version_is_required() {
    let mut generation = complete();
    generation.prompt_version = String::new();
    assert_eq!(
        validate_ai_generation(&generation),
        Err(AiEvidenceError::PromptVersionRequired)
    );
}

#[test]
fn the_input_is_required() {
    let mut generation = complete();
    generation.input = "\n\t".to_string();
    assert_eq!(
        validate_ai_generation(&generation),
        Err(AiEvidenceError::InputRequired)
    );
}

#[test]
fn a_retrieved_slice_must_name_where_it_came_from() {
    let mut generation = complete();
    generation.rag_slices[0].source = " ".to_string();
    assert_eq!(
        validate_ai_generation(&generation),
        Err(AiEvidenceError::SliceSourceRequired)
    );
}

#[test]
fn a_retrieved_slice_must_keep_its_text() {
    let mut generation = complete();
    generation.rag_slices[0].text = String::new();
    assert_eq!(
        validate_ai_generation(&generation),
        Err(AiEvidenceError::SliceTextRequired)
    );
}

#[test]
fn every_refusal_names_itself() {
    for error in [
        AiEvidenceError::ModelRequired,
        AiEvidenceError::PromptVersionRequired,
        AiEvidenceError::InputRequired,
        AiEvidenceError::SliceSourceRequired,
        AiEvidenceError::SliceTextRequired,
    ] {
        assert!(error.as_str().starts_with("AI_"));
        assert!(!error.message().is_empty());
    }
}
