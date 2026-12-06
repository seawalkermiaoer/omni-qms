//! Containment state rules and timeout escalation.
//!
//! Final plan sections 3 and 6: sending an Outbox command is **not** a hold.
//! Verification requires a matching command, an actual held state and evidence.
//! Releasing one hold never releases other independent holds. Physical actions
//! are not rolled back.

use crate::evidence::EvidenceRef;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Containment lifecycle states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ContainmentState {
    Pending,
    Acknowledged,
    Verified,
    Failed,
}

impl ContainmentState {
    pub fn as_str(self) -> &'static str {
        match self {
            ContainmentState::Pending => "PENDING",
            ContainmentState::Acknowledged => "ACKNOWLEDGED",
            ContainmentState::Verified => "VERIFIED",
            ContainmentState::Failed => "FAILED",
        }
    }

    pub fn parse(value: &str) -> Option<ContainmentState> {
        match value {
            "PENDING" => Some(ContainmentState::Pending),
            "ACKNOWLEDGED" => Some(ContainmentState::Acknowledged),
            "VERIFIED" => Some(ContainmentState::Verified),
            "FAILED" => Some(ContainmentState::Failed),
            _ => None,
        }
    }
}

/// The status a source system reports for a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReportedStatus {
    Accepted,
    Rejected,
    Failed,
    Verified,
}

impl ReportedStatus {
    pub fn parse(value: &str) -> Option<ReportedStatus> {
        match value {
            "ACCEPTED" => Some(ReportedStatus::Accepted),
            "REJECTED" => Some(ReportedStatus::Rejected),
            "FAILED" => Some(ReportedStatus::Failed),
            "VERIFIED" => Some(ReportedStatus::Verified),
            _ => None,
        }
    }
}

/// The actual physical state the source system reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ActualState {
    Held,
    NotHeld,
    Unknown,
}

impl ActualState {
    pub fn parse(value: &str) -> Option<ActualState> {
        match value {
            "HELD" => Some(ActualState::Held),
            "NOT_HELD" => Some(ActualState::NotHeld),
            "UNKNOWN" => Some(ActualState::Unknown),
            _ => None,
        }
    }
}

/// The command that was published to the Outbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContainmentCommand {
    pub command_id: String,
    pub source_system: String,
    pub deadline_at: DateTime<Utc>,
}

/// A receipt from the source system for a published command.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceAck {
    pub command_id: String,
    pub source_system: String,
    pub status: ReportedStatus,
    pub actual_state: ActualState,
    pub evidence: Vec<EvidenceRef>,
    pub received_at: DateTime<Utc>,
}

/// Why a receipt was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContainmentError {
    CommandMismatch { expected: String, received: String },
    SourceSystemMismatch { expected: String, received: String },
    VerifiedRequiresHeldState,
    VerifiedRequiresEvidence,
    AlreadyVerified,
    FallbackRequiresReason,
    UnknownStateTransition,
}

impl ContainmentError {
    pub fn code(&self) -> &'static str {
        match self {
            ContainmentError::CommandMismatch { .. } => "CONTAINMENT_COMMAND_MISMATCH",
            ContainmentError::SourceSystemMismatch { .. } => "CONTAINMENT_SOURCE_SYSTEM_MISMATCH",
            ContainmentError::VerifiedRequiresHeldState => {
                "CONTAINMENT_VERIFIED_REQUIRES_HELD_STATE"
            }
            ContainmentError::VerifiedRequiresEvidence => "CONTAINMENT_VERIFIED_REQUIRES_EVIDENCE",
            ContainmentError::AlreadyVerified => "CONTAINMENT_ALREADY_VERIFIED",
            ContainmentError::FallbackRequiresReason => "CONTAINMENT_FALLBACK_REQUIRES_REASON",
            ContainmentError::UnknownStateTransition => "CONTAINMENT_UNKNOWN_STATE_TRANSITION",
        }
    }

    pub fn message(&self) -> String {
        match self {
            ContainmentError::CommandMismatch { expected, received } => {
                format!("receipt is for command {received} but the action issued {expected}")
            }
            ContainmentError::SourceSystemMismatch { expected, received } => format!(
                "receipt came from source system {received} but the command targeted {expected}"
            ),
            ContainmentError::VerifiedRequiresHeldState => {
                "a VERIFIED claim requires an actual held state".to_string()
            }
            ContainmentError::VerifiedRequiresEvidence => {
                "verification requires at least one evidence reference".to_string()
            }
            ContainmentError::AlreadyVerified => {
                "a verified containment action cannot be downgraded".to_string()
            }
            ContainmentError::FallbackRequiresReason => {
                "an on-site fallback requires a reason".to_string()
            }
            ContainmentError::UnknownStateTransition => {
                "the receipt does not describe a known state transition".to_string()
            }
        }
    }
}

/// Issuing a command is never a hold.
pub fn initial_state() -> ContainmentState {
    ContainmentState::Pending
}

fn is_verifying(ack: &SourceAck) -> bool {
    matches!(
        ack.status,
        ReportedStatus::Accepted | ReportedStatus::Verified
    ) && ack.actual_state == ActualState::Held
        && !ack.evidence.is_empty()
}

/// Applies a source receipt to the current containment state.
pub fn apply_source_ack(
    current: ContainmentState,
    command: &ContainmentCommand,
    ack: &SourceAck,
) -> Result<ContainmentState, ContainmentError> {
    if ack.command_id != command.command_id {
        return Err(ContainmentError::CommandMismatch {
            expected: command.command_id.clone(),
            received: ack.command_id.clone(),
        });
    }
    if ack.source_system != command.source_system {
        return Err(ContainmentError::SourceSystemMismatch {
            expected: command.source_system.clone(),
            received: ack.source_system.clone(),
        });
    }

    if current == ContainmentState::Verified {
        // An identical, still-verifying receipt is idempotent; anything else
        // would downgrade a verified hold.
        return if is_verifying(ack) {
            Ok(ContainmentState::Verified)
        } else {
            Err(ContainmentError::AlreadyVerified)
        };
    }

    if matches!(
        ack.status,
        ReportedStatus::Rejected | ReportedStatus::Failed
    ) {
        return Ok(ContainmentState::Failed);
    }

    if ack.status == ReportedStatus::Verified {
        if ack.actual_state != ActualState::Held {
            return Err(ContainmentError::VerifiedRequiresHeldState);
        }
        if ack.evidence.is_empty() {
            return Err(ContainmentError::VerifiedRequiresEvidence);
        }
        return Ok(ContainmentState::Verified);
    }

    match ack.actual_state {
        ActualState::NotHeld => Ok(ContainmentState::Failed),
        ActualState::Unknown => Ok(ContainmentState::Acknowledged),
        ActualState::Held => {
            if ack.evidence.is_empty() {
                Err(ContainmentError::VerifiedRequiresEvidence)
            } else {
                Ok(ContainmentState::Verified)
            }
        }
    }
}

/// An authorized human attesting the actual on-site state, used when the source
/// system cannot be reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManualFallback {
    pub actual_state: ActualState,
    pub reason: String,
    pub evidence: Vec<EvidenceRef>,
    pub performed_at: DateTime<Utc>,
}

/// Applies an on-site fallback to the current containment state.
///
/// A fallback is not a source receipt: it never fabricates one, it needs a
/// reason and evidence, and it never downgrades a verified hold.
pub fn apply_manual_fallback(
    current: ContainmentState,
    fallback: &ManualFallback,
) -> Result<ContainmentState, ContainmentError> {
    if current == ContainmentState::Verified {
        return Err(ContainmentError::AlreadyVerified);
    }
    if fallback.reason.trim().is_empty() {
        return Err(ContainmentError::FallbackRequiresReason);
    }
    if fallback.evidence.is_empty() {
        return Err(ContainmentError::VerifiedRequiresEvidence);
    }
    match fallback.actual_state {
        ActualState::Held => Ok(ContainmentState::Verified),
        ActualState::NotHeld => Ok(ContainmentState::Failed),
        ActualState::Unknown => Ok(ContainmentState::Acknowledged),
    }
}

/// Timeout escalation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Escalation {
    None,
    Owner,
    Director,
}

impl Escalation {
    pub fn as_str(self) -> &'static str {
        match self {
            Escalation::None => "NONE",
            Escalation::Owner => "OWNER",
            Escalation::Director => "DIRECTOR",
        }
    }
}

/// Computes the escalation level from the deadline.
pub fn escalation_for(
    state: ContainmentState,
    deadline_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Escalation {
    if now <= deadline_at {
        return Escalation::None;
    }
    match state {
        ContainmentState::Pending => Escalation::Director,
        ContainmentState::Acknowledged => Escalation::Owner,
        ContainmentState::Verified | ContainmentState::Failed => Escalation::None,
    }
}

/// Convenience alias so callers do not need to import two modules.
pub type EvidenceReference = EvidenceRef;
