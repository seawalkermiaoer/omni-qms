//! Outbox worker policy: what may be claimed, for how long, and when the next
//! attempt is due.
//!
//! Final plan section 3.6: delivery keeps a persistent checkpoint so that a
//! crashed worker never strands a command and two workers never deliver the
//! same command at the same time; a failure backs off instead of turning into
//! a hot retry loop.

use chrono::{DateTime, Duration, Utc};
use serde_json::Value;

use crate::outbox::DeliveryState;

/// How long a claim is held before another worker may take the message over.
pub const DEFAULT_LEASE_SECONDS: i64 = 60;

/// The longest wait between two attempts of the same message.
pub const MAX_BACKOFF_SECONDS: i64 = 300;

/// The moment a claim taken now stops protecting the message.
pub fn lease_deadline(now: DateTime<Utc>, lease_seconds: i64) -> DateTime<Utc> {
    now + Duration::seconds(lease_seconds.max(1))
}

/// A message may be claimed when it is still pending, no live claim protects it
/// and its backoff has elapsed.
pub fn is_claimable(
    state: DeliveryState,
    claim_expires_at: Option<DateTime<Utc>>,
    next_attempt_at: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> bool {
    state == DeliveryState::Pending
        && claim_expires_at.is_none_or(|until| until <= now)
        && next_attempt_at.is_none_or(|due| due <= now)
}

/// Bounded exponential backoff in seconds.
pub fn backoff_seconds(attempts: i32) -> i64 {
    let exponent = attempts.clamp(0, 16) as u32;
    (1_i64 << exponent).min(MAX_BACKOFF_SECONDS)
}

/// The moment the next attempt of a failed message becomes due.
pub fn next_attempt_at(now: DateTime<Utc>, attempts: i32) -> DateTime<Utc> {
    now + Duration::seconds(backoff_seconds(attempts))
}

/// The source system a command must be written back to, if the message is a
/// command at all. Platform notifications carry no target and are never
/// claimed by the worker.
pub fn command_target(cloudevent: &Value) -> Option<String> {
    cloudevent
        .get("data")?
        .get("target_source_system")?
        .as_str()
        .map(str::to_string)
}
