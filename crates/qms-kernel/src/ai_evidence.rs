//! Final plan section 5: an agent generation keeps its input, the model and
//! prompt versions it ran with and the retrieved slices it was given, so an
//! audit can replay what was actually used. The output itself is the drafted
//! record, kept with its own version and audit chain. Replay reads this
//! evidence; it never claims that running the model again would produce the
//! same words.

use serde::{Deserialize, Serialize};

/// One retrieved slice the generation was given.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RagSlice {
    pub source: String,
    pub text: String,
}

/// What an agent generation must leave behind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiGeneration {
    pub model: String,
    pub prompt_version: String,
    pub input: String,
    #[serde(default)]
    pub rag_slices: Vec<RagSlice>,
}

/// Why a generation may not be recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AiEvidenceError {
    ModelRequired,
    PromptVersionRequired,
    InputRequired,
    SliceSourceRequired,
    SliceTextRequired,
}

impl AiEvidenceError {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ModelRequired => "AI_MODEL_REQUIRED",
            Self::PromptVersionRequired => "AI_PROMPT_VERSION_REQUIRED",
            Self::InputRequired => "AI_INPUT_REQUIRED",
            Self::SliceSourceRequired => "AI_RAG_SLICE_SOURCE_REQUIRED",
            Self::SliceTextRequired => "AI_RAG_SLICE_TEXT_REQUIRED",
        }
    }

    pub fn message(&self) -> &'static str {
        match self {
            Self::ModelRequired => "the model version of an agent generation is required",
            Self::PromptVersionRequired => "the prompt version of an agent generation is required",
            Self::InputRequired => "the input of an agent generation is required",
            Self::SliceSourceRequired => "a retrieved slice must name where it came from",
            Self::SliceTextRequired => "a retrieved slice must keep its text",
        }
    }
}

/// A generation may only be recorded when an audit could replay it.
pub fn validate_ai_generation(generation: &AiGeneration) -> Result<(), AiEvidenceError> {
    if generation.model.trim().is_empty() {
        return Err(AiEvidenceError::ModelRequired);
    }
    if generation.prompt_version.trim().is_empty() {
        return Err(AiEvidenceError::PromptVersionRequired);
    }
    if generation.input.trim().is_empty() {
        return Err(AiEvidenceError::InputRequired);
    }
    for slice in &generation.rag_slices {
        if slice.source.trim().is_empty() {
            return Err(AiEvidenceError::SliceSourceRequired);
        }
        if slice.text.trim().is_empty() {
            return Err(AiEvidenceError::SliceTextRequired);
        }
    }
    Ok(())
}
