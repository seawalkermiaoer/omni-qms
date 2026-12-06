//! Outbox delivery policy: bounded retries and dead letters.
//!
//! Final plan section 3: delivery keeps a persistent checkpoint, retries a
//! bounded number of times and then dead-letters the message instead of hiding
//! a failure behind unlimited retries. A delivered command is never attempted
//! again, and a dead letter is never retried automatically: only a human replay
//! gives it a fresh budget.

use serde::{Deserialize, Serialize};

/// The bounded number of delivery attempts before a message is dead-lettered.
pub const DEFAULT_MAX_ATTEMPTS: i32 = 5;

/// Where a message is in its delivery life cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeliveryState {
    Pending,
    Published,
    DeadLetter,
    /// The command passed its deadline before it was delivered; it is never
    /// delivered afterwards and never retried automatically.
    Expired,
}

impl DeliveryState {
    pub fn as_str(self) -> &'static str {
        match self {
            DeliveryState::Pending => "PENDING",
            DeliveryState::Published => "PUBLISHED",
            DeliveryState::DeadLetter => "DEAD_LETTER",
            DeliveryState::Expired => "EXPIRED",
        }
    }

    pub fn parse(value: &str) -> Option<DeliveryState> {
        match value {
            "PENDING" => Some(DeliveryState::Pending),
            "PUBLISHED" => Some(DeliveryState::Published),
            "DEAD_LETTER" => Some(DeliveryState::DeadLetter),
            "EXPIRED" => Some(DeliveryState::Expired),
            _ => None,
        }
    }
}

/// What a connector reported for one delivery attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DeliveryOutcome {
    Delivered,
    Failed,
    /// The command was never sent because its deadline had already passed.
    Expired,
}

impl DeliveryOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            DeliveryOutcome::Delivered => "DELIVERED",
            DeliveryOutcome::Failed => "FAILED",
            DeliveryOutcome::Expired => "EXPIRED",
        }
    }

    pub fn parse(value: &str) -> Option<DeliveryOutcome> {
        match value {
            "DELIVERED" => Some(DeliveryOutcome::Delivered),
            "FAILED" => Some(DeliveryOutcome::Failed),
            "EXPIRED" => Some(DeliveryOutcome::Expired),
            _ => None,
        }
    }
}

/// Why an attempt may not be recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeliveryError {
    AlreadyDelivered,
    DeadLettered,
    Expired,
    InvalidMaxAttempts,
}

/// The state a message moves to, and its attempt count after the attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeliveryDecision {
    pub state: DeliveryState,
    pub attempts: i32,
}

/// Records one delivery attempt and decides where the message goes next.
pub fn record_attempt(
    current: DeliveryState,
    attempts: i32,
    max_attempts: i32,
    outcome: DeliveryOutcome,
) -> Result<DeliveryDecision, DeliveryError> {
    if max_attempts < 1 {
        return Err(DeliveryError::InvalidMaxAttempts);
    }
    match current {
        DeliveryState::Published => return Err(DeliveryError::AlreadyDelivered),
        DeliveryState::DeadLetter => return Err(DeliveryError::DeadLettered),
        DeliveryState::Expired => return Err(DeliveryError::Expired),
        DeliveryState::Pending => {}
    }

    let attempts = attempts + 1;
    let state = match outcome {
        DeliveryOutcome::Delivered => DeliveryState::Published,
        DeliveryOutcome::Expired => DeliveryState::Expired,
        DeliveryOutcome::Failed if attempts >= max_attempts => DeliveryState::DeadLetter,
        DeliveryOutcome::Failed => DeliveryState::Pending,
    };
    Ok(DeliveryDecision { state, attempts })
}
