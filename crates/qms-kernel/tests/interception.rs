//! Final plan section 3 item 11 and section 6: the shipment block promise.

use qms_kernel::interception::{
    assess_interception, validate_interception, InterceptionBlocker, InterceptionCapability,
    InterceptionError, SourceInterception,
};

fn atomic() -> SourceInterception {
    SourceInterception::new("WMS", InterceptionCapability::Atomic)
        .with_concurrency_test("RACE-TEST-2026-12-06")
}

fn codes(blockers: &[InterceptionBlocker]) -> Vec<&'static str> {
    blockers.iter().map(InterceptionBlocker::code).collect()
}

#[test]
fn an_atomic_source_proven_by_a_race_test_may_be_promised_to_block_shipments() {
    let assessment = assess_interception("WMS", Some(&atomic()));

    assert!(assessment.may_promise_blocked, "{assessment:?}");
    assert!(assessment.blockers.is_empty(), "{assessment:?}");
}

#[test]
fn an_undeclared_source_may_never_be_promised_to_block_shipments() {
    let assessment = assess_interception("WMS", None);

    assert!(!assessment.may_promise_blocked);
    assert_eq!(
        codes(&assessment.blockers),
        vec!["INTERCEPTION_CAPABILITY_UNDECLARED"]
    );
}

#[test]
fn an_unknown_capability_is_not_a_promise() {
    let entry = SourceInterception::new("WMS", InterceptionCapability::Unknown);

    let assessment = assess_interception("WMS", Some(&entry));

    assert!(!assessment.may_promise_blocked);
    assert_eq!(
        codes(&assessment.blockers),
        vec!["INTERCEPTION_CAPABILITY_UNKNOWN"]
    );
}

#[test]
fn an_atomic_claim_without_a_race_test_is_refused() {
    let entry = SourceInterception::new("WMS", InterceptionCapability::Atomic);

    let assessment = assess_interception("WMS", Some(&entry));

    assert!(!assessment.may_promise_blocked);
    assert_eq!(
        codes(&assessment.blockers),
        vec!["INTERCEPTION_CONCURRENCY_TEST_MISSING"]
    );
}

#[test]
fn a_blank_race_test_reference_does_not_prove_anything() {
    let entry =
        SourceInterception::new("WMS", InterceptionCapability::Atomic).with_concurrency_test("   ");

    let assessment = assess_interception("WMS", Some(&entry));

    assert!(!assessment.may_promise_blocked);
    assert_eq!(
        codes(&assessment.blockers),
        vec!["INTERCEPTION_CONCURRENCY_TEST_MISSING"]
    );
}

#[test]
fn a_non_atomic_source_is_never_promised_to_block_shipments() {
    let entry = SourceInterception::new("WMS", InterceptionCapability::NotAtomic)
        .with_onsite_fallback("仓储班长", "冻结实物并逐托盘核对");

    let assessment = assess_interception("WMS", Some(&entry));

    assert!(!assessment.may_promise_blocked);
    assert_eq!(codes(&assessment.blockers), vec!["INTERCEPTION_NOT_ATOMIC"]);
}

#[test]
fn a_non_atomic_source_without_rectification_or_fallback_also_lacks_a_fallback() {
    let entry = SourceInterception::new("WMS", InterceptionCapability::NotAtomic);

    let assessment = assess_interception("WMS", Some(&entry));

    assert!(!assessment.may_promise_blocked);
    assert_eq!(
        codes(&assessment.blockers),
        vec!["INTERCEPTION_NOT_ATOMIC", "INTERCEPTION_FALLBACK_MISSING"]
    );
}

#[test]
fn a_named_rectification_stands_behind_the_hold_but_does_not_create_the_promise() {
    let entry = SourceInterception::new("WMS", InterceptionCapability::NotAtomic)
        .with_remediation("发运与冻结改为同一事务，前置整改后再复测");

    let assessment = assess_interception("WMS", Some(&entry));

    assert!(!assessment.may_promise_blocked);
    assert_eq!(codes(&assessment.blockers), vec!["INTERCEPTION_NOT_ATOMIC"]);
}

#[test]
fn a_blank_rectification_does_not_stand_behind_the_hold() {
    let entry =
        SourceInterception::new("WMS", InterceptionCapability::NotAtomic).with_remediation("  ");

    let assessment = assess_interception("WMS", Some(&entry));

    assert_eq!(
        codes(&assessment.blockers),
        vec!["INTERCEPTION_NOT_ATOMIC", "INTERCEPTION_FALLBACK_MISSING"]
    );
}

#[test]
fn an_entry_without_a_source_system_may_not_be_registered() {
    let entry = SourceInterception::new("  ", InterceptionCapability::Atomic);

    assert_eq!(
        validate_interception(&entry),
        Err(InterceptionError::SourceSystemRequired)
    );
}

#[test]
fn a_fallback_without_a_named_owner_may_not_be_registered() {
    let entry = SourceInterception::new("WMS", InterceptionCapability::NotAtomic)
        .with_onsite_fallback("  ", "冻结实物");

    assert_eq!(
        validate_interception(&entry),
        Err(InterceptionError::FallbackOwnerRequired)
    );
}

#[test]
fn a_fallback_without_an_instruction_may_not_be_registered() {
    let entry = SourceInterception::new("WMS", InterceptionCapability::NotAtomic)
        .with_onsite_fallback("仓储班长", "   ");

    assert_eq!(
        validate_interception(&entry),
        Err(InterceptionError::FallbackInstructionRequired)
    );
}

#[test]
fn a_registered_entry_passes_validation() {
    let entry = SourceInterception::new("WMS", InterceptionCapability::NotAtomic)
        .with_onsite_fallback("仓储班长", "冻结实物并逐托盘核对");

    assert_eq!(validate_interception(&entry), Ok(()));
}

#[test]
fn capabilities_round_trip_and_unknown_values_are_refused() {
    for capability in [
        InterceptionCapability::Atomic,
        InterceptionCapability::NotAtomic,
        InterceptionCapability::Unknown,
    ] {
        assert_eq!(
            InterceptionCapability::parse(capability.as_str()),
            Some(capability)
        );
    }
    assert_eq!(InterceptionCapability::parse("MAYBE"), None);
}
