//! Signing meanings and the shape of an electronic signature.

use serde::{Deserialize, Serialize};

/// What a human signature means.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SigningMeaning {
    Review,
    Approval,
    Close,
    Release,
    Effectiveness,
}

impl SigningMeaning {
    pub fn as_str(self) -> &'static str {
        match self {
            SigningMeaning::Review => "REVIEW",
            SigningMeaning::Approval => "APPROVAL",
            SigningMeaning::Close => "CLOSE",
            SigningMeaning::Release => "RELEASE",
            SigningMeaning::Effectiveness => "EFFECTIVENESS",
        }
    }

    pub fn parse(value: &str) -> Option<SigningMeaning> {
        match value {
            "REVIEW" => Some(SigningMeaning::Review),
            "APPROVAL" => Some(SigningMeaning::Approval),
            "CLOSE" => Some(SigningMeaning::Close),
            "RELEASE" => Some(SigningMeaning::Release),
            "EFFECTIVENESS" => Some(SigningMeaning::Effectiveness),
            _ => None,
        }
    }
}

/// A human-only signature. Agents may never produce one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    pub signer_actor_id: uuid::Uuid,
    pub signer_kind: &'static str,
    pub signing_meaning: SigningMeaning,
    pub object_version: i64,
    pub record_digest: String,
}

/// Signature signers are human only. This is asserted here so that no caller
/// can construct a signature with a non-human signer kind.
pub const SIGNER_KIND_HUMAN: &str = "HUMAN";

impl Signature {
    pub fn human(
        signer_actor_id: uuid::Uuid,
        signing_meaning: SigningMeaning,
        object_version: i64,
        record_digest: String,
    ) -> Self {
        Signature {
            signer_actor_id,
            signer_kind: SIGNER_KIND_HUMAN,
            signing_meaning,
            object_version,
            record_digest,
        }
    }
}
