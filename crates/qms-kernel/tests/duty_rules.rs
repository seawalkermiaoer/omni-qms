//! Kernel tests: the daily / weekly / monthly duty chain.
//!
//! Final plan sections 6 and 7.5: the platform reads real OA duty and
//! rectification facts and surfaces missed, late, proxy-signed and unclosed
//! work. Every rule is deterministic and evidence-bound; an unknown rule is
//! refused rather than invented, and a fact that is not a gap never produces
//! a finding.

use qms_kernel::rules::rule;
use serde_json::{json, Value};

const DUTY_RULES: [&str; 4] = [
    "RULE_DUTY_MISSED",
    "RULE_DUTY_LATE",
    "RULE_DUTY_PROXY_SIGNED",
    "RULE_DUTY_ISSUE_OPEN",
];

fn evaluate(id: &str, payload: &Value) -> bool {
    let registered = rule(id).unwrap_or_else(|| panic!("{id} must be registered"));
    (registered.evaluate)(payload)
}

/// A duty that was performed on time, signed by the performer and whose
/// rectification is closed. Nothing may be raised against it.
fn compliant_duty() -> Value {
    json!({
        "duty_type": "DAILY_CHECK",
        "duty_status": "COMPLETED",
        "performed_by": "EMP-100",
        "signed_by": "EMP-100",
        "due_at": "2026-12-01T08:00:00Z",
        "performed_at": "2026-12-01T07:30:00Z",
        "issue_status": "CLOSED"
    })
}

#[test]
fn the_duty_chain_rules_are_registered_for_oa_only() {
    for id in DUTY_RULES {
        let registered = rule(id).unwrap_or_else(|| panic!("{id} must be registered"));
        assert_eq!(
            registered.source_systems,
            &["OA"],
            "{id} may only read OA duty facts"
        );
    }
}

#[test]
fn a_missed_duty_is_detected() {
    assert!(evaluate(
        "RULE_DUTY_MISSED",
        &json!({"duty_status": "MISSED"})
    ));
    assert!(!evaluate("RULE_DUTY_MISSED", &compliant_duty()));
}

#[test]
fn a_late_duty_is_detected_from_the_declared_status_or_the_timestamps() {
    assert!(evaluate("RULE_DUTY_LATE", &json!({"duty_status": "LATE"})));
    assert!(evaluate(
        "RULE_DUTY_LATE",
        &json!({
            "duty_status": "COMPLETED",
            "due_at": "2026-12-01T08:00:00Z",
            "performed_at": "2026-12-01T09:15:00Z"
        })
    ));
    assert!(!evaluate("RULE_DUTY_LATE", &compliant_duty()));
    // Without both timestamps lateness cannot be concluded, so nothing is raised.
    assert!(!evaluate(
        "RULE_DUTY_LATE",
        &json!({"duty_status": "COMPLETED"})
    ));
}

#[test]
fn proxy_signing_is_detected_only_when_both_identities_are_known() {
    assert!(evaluate(
        "RULE_DUTY_PROXY_SIGNED",
        &json!({"performed_by": "EMP-100", "signed_by": "EMP-200"})
    ));
    assert!(!evaluate("RULE_DUTY_PROXY_SIGNED", &compliant_duty()));
    // A missing identity is unknown, never assumed to be a proxy signature.
    assert!(!evaluate(
        "RULE_DUTY_PROXY_SIGNED",
        &json!({"performed_by": "EMP-100"})
    ));
    assert!(!evaluate(
        "RULE_DUTY_PROXY_SIGNED",
        &json!({"signed_by": "EMP-100"})
    ));
}

#[test]
fn an_unclosed_rectification_is_detected() {
    assert!(evaluate(
        "RULE_DUTY_ISSUE_OPEN",
        &json!({"issue_status": "OPEN"})
    ));
    assert!(!evaluate("RULE_DUTY_ISSUE_OPEN", &compliant_duty()));
}

#[test]
fn an_unknown_duty_rule_is_never_invented() {
    assert!(rule("RULE_DUTY_FABRICATED").is_none());
}
