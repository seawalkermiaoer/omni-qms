//! Final plan section 3.6 and 3.9: the outbox worker keeps a persistent
//! checkpoint, so a crashed worker never strands a command and two workers
//! never deliver the same command at the same time.

use chrono::{DateTime, Duration, Utc};
use qms_kernel::outbox::DeliveryState;
use qms_kernel::outbox_worker::{
    backoff_seconds, command_target, is_claimable, lease_deadline, MAX_BACKOFF_SECONDS,
};
use serde_json::json;

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("a valid timestamp")
        .with_timezone(&Utc)
}

fn now() -> DateTime<Utc> {
    at("2026-12-05T12:00:00Z")
}

#[test]
fn a_pending_message_without_a_claim_may_be_claimed() {
    assert!(is_claimable(DeliveryState::Pending, None, None, now()));
}

#[test]
fn a_live_claim_blocks_a_second_worker() {
    let until = now() + Duration::seconds(30);
    assert!(!is_claimable(
        DeliveryState::Pending,
        Some(until),
        None,
        now()
    ));
}

#[test]
fn an_expired_claim_is_taken_over_so_a_crash_never_strands_a_command() {
    let until = now() - Duration::seconds(1);
    assert!(is_claimable(
        DeliveryState::Pending,
        Some(until),
        None,
        now()
    ));
}

#[test]
fn a_delivered_message_is_never_claimed_again() {
    assert!(!is_claimable(DeliveryState::Published, None, None, now()));
}

#[test]
fn a_dead_letter_is_never_claimed_automatically() {
    assert!(!is_claimable(DeliveryState::DeadLetter, None, None, now()));
}

#[test]
fn a_backoff_delays_the_next_attempt() {
    let due = now() + Duration::seconds(10);
    assert!(!is_claimable(
        DeliveryState::Pending,
        None,
        Some(due),
        now()
    ));
    assert!(is_claimable(DeliveryState::Pending, None, Some(due), due));
}

#[test]
fn a_lease_always_has_a_future_deadline() {
    assert_eq!(lease_deadline(now(), 60), now() + Duration::seconds(60));
    // A misconfigured lease may never become a claim that is already expired.
    assert!(lease_deadline(now(), 0) > now());
    assert!(lease_deadline(now(), -5) > now());
}

#[test]
fn backoff_grows_with_the_attempts_and_stays_bounded() {
    assert!(backoff_seconds(1) < backoff_seconds(3));
    assert!(backoff_seconds(0) >= 1);
    assert_eq!(backoff_seconds(64), MAX_BACKOFF_SECONDS);
    assert_eq!(backoff_seconds(-1), backoff_seconds(0));
}

#[test]
fn only_a_command_has_a_delivery_target() {
    let command = json!({
        "type": "qms.containment.command_issued",
        "data": { "command_id": "CMD-1", "target_source_system": "WMS" },
    });
    assert_eq!(command_target(&command).as_deref(), Some("WMS"));

    let notification = json!({
        "type": "qms.event.created",
        "data": { "event_id": "11111111-1111-1111-1111-111111111111" },
    });
    assert_eq!(command_target(&notification), None);
    assert_eq!(command_target(&json!({})), None);
}
