//! Kernel tests: the on-site manual fallback.
//!
//! Final plan sections 3 and 6: when the source system cannot be reached, an
//! authorized human attests the actual on-site state. A fallback still needs a
//! reason and evidence, and it never downgrades a verified hold.

use chrono::Utc;
use qms_kernel::citation::RefType;
use qms_kernel::containment::{
    apply_manual_fallback, ActualState, ContainmentError, ContainmentState, ManualFallback,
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

fn fallback(actual_state: ActualState, reason: &str, with_evidence: bool) -> ManualFallback {
    ManualFallback {
        actual_state,
        reason: reason.to_string(),
        evidence: if with_evidence {
            vec![evidence()]
        } else {
            Vec::new()
        },
        performed_at: Utc::now(),
    }
}

#[test]
fn an_on_site_fallback_verifies_a_hold_when_the_lot_is_reported_held() {
    let next = apply_manual_fallback(
        ContainmentState::Pending,
        &fallback(ActualState::Held, "源系统断网，现场已贴封条并拍照", true),
    )
    .expect("a held attestation with a reason and evidence verifies the hold");
    assert_eq!(next, ContainmentState::Verified);
}

#[test]
fn an_on_site_fallback_that_reports_the_lot_as_not_held_fails_the_hold() {
    let next = apply_manual_fallback(
        ContainmentState::Acknowledged,
        &fallback(ActualState::NotHeld, "现场核查：批次已发运", true),
    )
    .expect("a not-held attestation fails the hold");
    assert_eq!(next, ContainmentState::Failed);
}

#[test]
fn an_on_site_fallback_without_a_reason_is_refused() {
    let error = apply_manual_fallback(
        ContainmentState::Pending,
        &fallback(ActualState::Held, "   ", true),
    )
    .expect_err("a fallback without a reason is refused");
    assert_eq!(error, ContainmentError::FallbackRequiresReason);
}

#[test]
fn an_on_site_fallback_without_evidence_is_refused() {
    let error = apply_manual_fallback(
        ContainmentState::Pending,
        &fallback(ActualState::Held, "现场已冻结", false),
    )
    .expect_err("a fallback without evidence is refused");
    assert_eq!(error, ContainmentError::VerifiedRequiresEvidence);
}

#[test]
fn an_on_site_fallback_never_downgrades_a_verified_hold() {
    let error = apply_manual_fallback(
        ContainmentState::Verified,
        &fallback(ActualState::NotHeld, "事后改口", true),
    )
    .expect_err("a verified hold is never downgraded");
    assert_eq!(error, ContainmentError::AlreadyVerified);
}
