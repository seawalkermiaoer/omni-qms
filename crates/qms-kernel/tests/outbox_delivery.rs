//! Kernel tests: bounded delivery retries and dead letters.
//!
//! Final plan section 3: delivery uses a persistent checkpoint, a bounded number
//! of retries and a dead letter, and a failure is never hidden behind unlimited
//! retries. A delivered command is never attempted again, and a dead letter is
//! never retried automatically — only a human replay gives it a fresh budget.

use qms_kernel::outbox::{
    record_attempt, DeliveryError, DeliveryOutcome, DeliveryState, DEFAULT_MAX_ATTEMPTS,
};

#[test]
fn a_failed_attempt_within_the_bound_stays_pending() {
    let decision = record_attempt(DeliveryState::Pending, 0, 5, DeliveryOutcome::Failed)
        .expect("a first failure is retried");
    assert_eq!(decision.state, DeliveryState::Pending);
    assert_eq!(decision.attempts, 1);
}

#[test]
fn the_last_allowed_attempt_dead_letters_the_message() {
    let decision = record_attempt(DeliveryState::Pending, 4, 5, DeliveryOutcome::Failed)
        .expect("the last allowed attempt is recorded");
    assert_eq!(decision.state, DeliveryState::DeadLetter);
    assert_eq!(decision.attempts, 5);
}

#[test]
fn a_dead_letter_is_never_retried_automatically() {
    assert_eq!(
        record_attempt(DeliveryState::DeadLetter, 5, 5, DeliveryOutcome::Failed),
        Err(DeliveryError::DeadLettered)
    );
    assert_eq!(
        record_attempt(DeliveryState::DeadLetter, 5, 5, DeliveryOutcome::Delivered),
        Err(DeliveryError::DeadLettered)
    );
}

#[test]
fn a_delivered_command_is_never_attempted_again() {
    assert_eq!(
        record_attempt(DeliveryState::Published, 1, 5, DeliveryOutcome::Failed),
        Err(DeliveryError::AlreadyDelivered)
    );
}

#[test]
fn a_successful_attempt_publishes_the_message() {
    let decision = record_attempt(DeliveryState::Pending, 2, 5, DeliveryOutcome::Delivered)
        .expect("a successful attempt is recorded");
    assert_eq!(decision.state, DeliveryState::Published);
    assert_eq!(decision.attempts, 3);
}

#[test]
fn a_bound_below_one_is_refused() {
    assert_eq!(
        record_attempt(DeliveryState::Pending, 0, 0, DeliveryOutcome::Failed),
        Err(DeliveryError::InvalidMaxAttempts)
    );
}

#[test]
fn the_default_bound_retries_and_then_dead_letters() {
    let first = record_attempt(
        DeliveryState::Pending,
        0,
        DEFAULT_MAX_ATTEMPTS,
        DeliveryOutcome::Failed,
    )
    .expect("a first failure is retried");
    assert_eq!(first.state, DeliveryState::Pending);

    let last = record_attempt(
        DeliveryState::Pending,
        DEFAULT_MAX_ATTEMPTS - 1,
        DEFAULT_MAX_ATTEMPTS,
        DeliveryOutcome::Failed,
    )
    .expect("the last allowed attempt is recorded");
    assert_eq!(last.state, DeliveryState::DeadLetter);
}

#[test]
fn states_and_outcomes_round_trip_through_their_names() {
    for state in [
        DeliveryState::Pending,
        DeliveryState::Published,
        DeliveryState::DeadLetter,
    ] {
        assert_eq!(DeliveryState::parse(state.as_str()), Some(state));
    }
    assert_eq!(DeliveryState::parse("SOMETHING_ELSE"), None);
    for outcome in [DeliveryOutcome::Delivered, DeliveryOutcome::Failed] {
        assert_eq!(DeliveryOutcome::parse(outcome.as_str()), Some(outcome));
    }
    assert_eq!(DeliveryOutcome::parse("MAYBE"), None);
}
