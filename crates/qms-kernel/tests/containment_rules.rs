//! Kernel tests: containment state rules and timeout escalation.
//!
//! Final plan sections 3 and 6: distinguish pending / acknowledged / verified /
//! failed; sending an Outbox command is not a hold; verification requires a
//! matching command, an actual held state and evidence; releasing one hold
//! never releases other independent holds; physical actions are not rolled back.

use chrono::{Duration, TimeZone, Utc};
use qms_kernel::citation::RefType;
use qms_kernel::closure::remaining_independent_holds;
use qms_kernel::closure::ContainmentSummary;
use qms_kernel::containment::{
    apply_source_ack, escalation_for, initial_state, ActualState, ContainmentCommand,
    ContainmentError, ContainmentState, Escalation, ReportedStatus, SourceAck,
};
use qms_kernel::evidence::EvidenceRef;
use uuid::Uuid;

fn evidence() -> EvidenceRef {
    EvidenceRef {
        ref_type: RefType::EvidenceSnapshot,
        ref_id: Uuid::from_u128(42),
        version: "1".to_string(),
        payload_hash: Some("a".repeat(64)),
    }
}

fn command() -> ContainmentCommand {
    ContainmentCommand {
        command_id: "CMD-2026-0001".to_string(),
        source_system: "WMS".to_string(),
        deadline_at: Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap(),
    }
}

fn ack(status: ReportedStatus, actual: ActualState, with_evidence: bool) -> SourceAck {
    SourceAck {
        command_id: "CMD-2026-0001".to_string(),
        source_system: "WMS".to_string(),
        status,
        actual_state: actual,
        evidence: if with_evidence {
            vec![evidence()]
        } else {
            vec![]
        },
        received_at: Utc.with_ymd_and_hms(2026, 12, 5, 10, 0, 0).unwrap(),
    }
}

#[test]
fn issuing_a_command_is_not_a_hold() {
    assert_eq!(initial_state(), ContainmentState::Pending);
    assert_ne!(initial_state(), ContainmentState::Verified);
}

#[test]
fn accepted_command_without_actual_state_is_only_acknowledged() {
    let state = apply_source_ack(
        ContainmentState::Pending,
        &command(),
        &ack(ReportedStatus::Accepted, ActualState::Unknown, false),
    )
    .expect("ack accepted");
    assert_eq!(state, ContainmentState::Acknowledged);
}

#[test]
fn held_state_with_matching_command_and_evidence_verifies() {
    let state = apply_source_ack(
        ContainmentState::Acknowledged,
        &command(),
        &ack(ReportedStatus::Accepted, ActualState::Held, true),
    )
    .expect("verified");
    assert_eq!(state, ContainmentState::Verified);
}

#[test]
fn verified_requires_actual_held_state() {
    let err = apply_source_ack(
        ContainmentState::Acknowledged,
        &command(),
        &ack(ReportedStatus::Verified, ActualState::NotHeld, true),
    )
    .expect_err("not held cannot verify");
    assert!(
        matches!(err, ContainmentError::VerifiedRequiresHeldState),
        "{err:?}"
    );

    let err = apply_source_ack(
        ContainmentState::Acknowledged,
        &command(),
        &ack(ReportedStatus::Verified, ActualState::Unknown, true),
    )
    .expect_err("unknown cannot verify");
    assert!(
        matches!(err, ContainmentError::VerifiedRequiresHeldState),
        "{err:?}"
    );
}

#[test]
fn verified_requires_evidence() {
    let err = apply_source_ack(
        ContainmentState::Acknowledged,
        &command(),
        &ack(ReportedStatus::Verified, ActualState::Held, false),
    )
    .expect_err("evidence required");
    assert!(
        matches!(err, ContainmentError::VerifiedRequiresEvidence),
        "{err:?}"
    );
}

#[test]
fn ack_for_a_different_command_is_rejected() {
    let mut wrong = ack(ReportedStatus::Accepted, ActualState::Held, true);
    wrong.command_id = "CMD-OTHER".to_string();
    let err = apply_source_ack(ContainmentState::Pending, &command(), &wrong)
        .expect_err("command mismatch");
    assert!(
        matches!(err, ContainmentError::CommandMismatch { .. }),
        "{err:?}"
    );
}

#[test]
fn ack_from_a_different_source_system_is_rejected() {
    let mut wrong = ack(ReportedStatus::Accepted, ActualState::Held, true);
    wrong.source_system = "ERP".to_string();
    let err = apply_source_ack(ContainmentState::Pending, &command(), &wrong)
        .expect_err("source system mismatch");
    assert!(
        matches!(err, ContainmentError::SourceSystemMismatch { .. }),
        "{err:?}"
    );
}

#[test]
fn rejected_or_not_held_becomes_failed() {
    let state = apply_source_ack(
        ContainmentState::Pending,
        &command(),
        &ack(ReportedStatus::Rejected, ActualState::NotHeld, false),
    )
    .expect("failed");
    assert_eq!(state, ContainmentState::Failed);

    let state = apply_source_ack(
        ContainmentState::Acknowledged,
        &command(),
        &ack(ReportedStatus::Accepted, ActualState::NotHeld, true),
    )
    .expect("failed");
    assert_eq!(state, ContainmentState::Failed);

    let state = apply_source_ack(
        ContainmentState::Pending,
        &command(),
        &ack(ReportedStatus::Failed, ActualState::Unknown, false),
    )
    .expect("failed");
    assert_eq!(state, ContainmentState::Failed);
}

#[test]
fn repeated_identical_ack_is_idempotent() {
    let a = ack(ReportedStatus::Accepted, ActualState::Held, true);
    let first = apply_source_ack(ContainmentState::Pending, &command(), &a).expect("first");
    let second = apply_source_ack(first, &command(), &a).expect("repeat");
    assert_eq!(first, second);
    assert_eq!(second, ContainmentState::Verified);
}

#[test]
fn verified_action_cannot_be_downgraded() {
    let err = apply_source_ack(
        ContainmentState::Verified,
        &command(),
        &ack(ReportedStatus::Rejected, ActualState::NotHeld, false),
    )
    .expect_err("verified is terminal");
    assert!(matches!(err, ContainmentError::AlreadyVerified), "{err:?}");
}

#[test]
fn timeout_escalation_is_computed_from_the_deadline() {
    let cmd = command();
    let before = cmd.deadline_at - Duration::minutes(1);
    let after = cmd.deadline_at + Duration::minutes(1);

    assert_eq!(
        escalation_for(ContainmentState::Pending, cmd.deadline_at, before),
        Escalation::None
    );
    assert_eq!(
        escalation_for(ContainmentState::Pending, cmd.deadline_at, after),
        Escalation::Director
    );
    assert_eq!(
        escalation_for(ContainmentState::Acknowledged, cmd.deadline_at, after),
        Escalation::Owner
    );
    assert_eq!(
        escalation_for(ContainmentState::Verified, cmd.deadline_at, after),
        Escalation::None
    );
}

#[test]
fn releasing_one_hold_keeps_other_independent_holds() {
    let holds = vec![
        ContainmentSummary {
            action_id: Uuid::from_u128(1),
            state: ContainmentState::Verified,
            hold_reason: "MICROBIOLOGICAL".to_string(),
        },
        ContainmentSummary {
            action_id: Uuid::from_u128(2),
            state: ContainmentState::Verified,
            hold_reason: "LABEL_CLAIM".to_string(),
        },
        ContainmentSummary {
            action_id: Uuid::from_u128(3),
            state: ContainmentState::Pending,
            hold_reason: "FOREIGN_BODY".to_string(),
        },
    ];

    let remaining = remaining_independent_holds(&holds, Uuid::from_u128(1));
    assert_eq!(remaining.len(), 2);
    assert!(remaining.iter().all(|h| h.action_id != Uuid::from_u128(1)));
    assert!(remaining.iter().any(|h| h.hold_reason == "LABEL_CLAIM"));
    assert!(remaining.iter().any(|h| h.hold_reason == "FOREIGN_BODY"));
}
