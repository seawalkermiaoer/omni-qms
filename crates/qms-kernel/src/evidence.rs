//! Versioned evidence pointers.

use crate::citation::RefType;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use crate::citation::RefType as EvidenceRefType;

/// A versioned pointer to an immutable evidence object.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceRef {
    pub ref_type: RefType,
    pub ref_id: Uuid,
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload_hash: Option<String>,
}
