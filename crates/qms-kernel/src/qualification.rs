//! Final plan section 7.1: a qualification finding blocks approvals.
//!
//! An expired licence, a revoked authority or a position mismatch is not only an
//! alarm. While the finding is open, the person it is about may not sign, close,
//! release, start a recall or approve effectiveness. The policy lives in the
//! kernel so that no HTTP handler can drift from it.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::gate::{required_gate, Action, Gate};

/// The deterministic rules whose findings block a person's approvals.
pub const BLOCKING_RULES: [&str; 3] = [
    "RULE_LICENSE_EXPIRED",
    "RULE_AUTHORITY_REVOKED",
    "RULE_POSITION_MISMATCH",
];

pub fn is_blocking_rule(rule_id: &str) -> bool {
    BLOCKING_RULES.contains(&rule_id)
}

/// Only the G3 approvals are gated. Reading, drafting and bounded record writing
/// stay available so that the finding itself can still be worked on.
pub fn blocks_approval(action: Action) -> bool {
    required_gate(action) == Gate::G3
}

/// One qualification finding recorded against a person.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub rule_id: String,
    pub event_id: Uuid,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Qualification {
    Clear,
    Blocked(Vec<Finding>),
}

impl Qualification {
    pub fn is_blocked(&self) -> bool {
        matches!(self, Qualification::Blocked(_))
    }

    pub fn findings(&self) -> &[Finding] {
        match self {
            Qualification::Clear => &[],
            Qualification::Blocked(findings) => findings,
        }
    }
}

/// A finding stops blocking once it is resolved.
fn resolved(status: &str) -> bool {
    matches!(status, "CLOSED" | "CANCELLED")
}

/// The person a finding is about may never resolve it themselves: unblocking
/// yourself would defeat the block. Anyone else may resolve it.
pub fn may_resolve(subject_actor_id: Option<Uuid>, actor_id: Uuid) -> bool {
    subject_actor_id != Some(actor_id)
}

/// Decides whether a person may still approve. A finding that is not about
/// qualification, or that is already resolved, never blocks.
pub fn evaluate(findings: &[Finding]) -> Qualification {
    let blocking: Vec<Finding> = findings
        .iter()
        .filter(|finding| is_blocking_rule(&finding.rule_id) && !resolved(&finding.status))
        .cloned()
        .collect();

    if blocking.is_empty() {
        Qualification::Clear
    } else {
        Qualification::Blocked(blocking)
    }
}
