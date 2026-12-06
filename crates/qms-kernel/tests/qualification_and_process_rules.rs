//! Kernel tests: the deterministic rules for qualification and process control.
//!
//! Final plan sections 7.1 and 7.3: an expired licence, a revoked authority and a
//! position mismatch must be detectable, and process rules must cover limits,
//! duration, gaps, calibration and instrument failure. A rule that cannot see
//! the fields it needs must not fire: an unknown field is never treated as a
//! pass and never treated as a failure.

use qms_kernel::rules;
use serde_json::{json, Value};

fn fires(rule_id: &str, payload: Value) -> bool {
    let rule = rules::rule(rule_id).unwrap_or_else(|| panic!("{rule_id} must be registered"));
    (rule.evaluate)(&payload)
}

#[test]
fn an_expired_licence_is_flagged_and_a_valid_one_is_not() {
    assert!(fires(
        "RULE_LICENSE_EXPIRED",
        json!({ "license_ref": "LIC-2026-01", "expires_at": "2026-11-30T00:00:00Z", "as_of": "2026-12-05T00:00:00Z" })
    ));
    assert!(!fires(
        "RULE_LICENSE_EXPIRED",
        json!({ "license_ref": "LIC-2026-01", "expires_at": "2027-11-30T00:00:00Z", "as_of": "2026-12-05T00:00:00Z" })
    ));
}

#[test]
fn a_licence_rule_never_guesses_when_the_dates_are_missing_or_unparsable() {
    assert!(!fires(
        "RULE_LICENSE_EXPIRED",
        json!({ "license_ref": "LIC-2026-01", "expires_at": "2026-11-30T00:00:00Z" })
    ));
    assert!(!fires(
        "RULE_LICENSE_EXPIRED",
        json!({ "license_ref": "LIC-2026-01", "expires_at": "not-a-date", "as_of": "2026-12-05T00:00:00Z" })
    ));
}

#[test]
fn a_revoked_authority_is_flagged() {
    assert!(fires(
        "RULE_AUTHORITY_REVOKED",
        json!({ "authority_ref": "AUTH-01", "authority_status": "REVOKED" })
    ));
    assert!(!fires(
        "RULE_AUTHORITY_REVOKED",
        json!({ "authority_ref": "AUTH-01", "authority_status": "ACTIVE" })
    ));
}

#[test]
fn a_position_mismatch_is_flagged_only_when_both_roles_are_known() {
    assert!(fires(
        "RULE_POSITION_MISMATCH",
        json!({ "required_role": "FOOD_SAFETY_OFFICER", "held_role": "WAREHOUSE_CLERK" })
    ));
    assert!(!fires(
        "RULE_POSITION_MISMATCH",
        json!({ "required_role": "FOOD_SAFETY_OFFICER", "held_role": "FOOD_SAFETY_OFFICER" })
    ));
    assert!(!fires(
        "RULE_POSITION_MISMATCH",
        json!({ "required_role": "FOOD_SAFETY_OFFICER", "held_role": "  " })
    ));
    assert!(!fires(
        "RULE_POSITION_MISMATCH",
        json!({ "required_role": "FOOD_SAFETY_OFFICER" })
    ));
}

#[test]
fn an_excursion_only_counts_when_it_lasts_longer_than_the_allowed_duration() {
    let outside_limits = json!({ "measured_value": 92.0, "limit_min": 80.0, "limit_max": 90.0 });
    let mut long = outside_limits.clone();
    long["duration_seconds"] = json!(1800);
    long["limit_duration_seconds"] = json!(900);
    assert!(fires("RULE_TEMP_EXCURSION_DURATION", long));

    let mut short = outside_limits.clone();
    short["duration_seconds"] = json!(300);
    short["limit_duration_seconds"] = json!(900);
    assert!(!fires("RULE_TEMP_EXCURSION_DURATION", short));

    assert!(!fires(
        "RULE_TEMP_EXCURSION_DURATION",
        json!({ "measured_value": 85.0, "limit_min": 80.0, "limit_max": 90.0, "duration_seconds": 1800, "limit_duration_seconds": 900 })
    ));
    assert!(!fires("RULE_TEMP_EXCURSION_DURATION", outside_limits));
}

#[test]
fn a_data_gap_longer_than_the_allowed_gap_is_flagged() {
    assert!(fires(
        "RULE_DATA_GAP",
        json!({ "gap_seconds": 3600, "max_gap_seconds": 900 })
    ));
    assert!(!fires(
        "RULE_DATA_GAP",
        json!({ "gap_seconds": 600, "max_gap_seconds": 900 })
    ));
    assert!(!fires("RULE_DATA_GAP", json!({ "max_gap_seconds": 900 })));
}

#[test]
fn an_overdue_calibration_is_flagged() {
    assert!(fires(
        "RULE_CALIBRATION_EXPIRED",
        json!({ "instrument_ref": "TEMP-01", "calibration_due_at": "2026-11-01T00:00:00Z", "as_of": "2026-12-05T00:00:00Z" })
    ));
    assert!(!fires(
        "RULE_CALIBRATION_EXPIRED",
        json!({ "instrument_ref": "TEMP-01", "calibration_due_at": "2027-01-01T00:00:00Z", "as_of": "2026-12-05T00:00:00Z" })
    ));
    assert!(!fires(
        "RULE_CALIBRATION_EXPIRED",
        json!({ "instrument_ref": "TEMP-01", "as_of": "2026-12-05T00:00:00Z" })
    ));
}

#[test]
fn a_failed_instrument_is_flagged() {
    assert!(fires(
        "RULE_INSTRUMENT_FAILURE",
        json!({ "instrument_ref": "TEMP-01", "instrument_status": "FAILED" })
    ));
    assert!(!fires(
        "RULE_INSTRUMENT_FAILURE",
        json!({ "instrument_ref": "TEMP-01", "instrument_status": "RUNNING" })
    ));
}

#[test]
fn every_new_rule_is_registered_and_declares_the_source_systems_it_applies_to() {
    for id in [
        "RULE_LICENSE_EXPIRED",
        "RULE_AUTHORITY_REVOKED",
        "RULE_POSITION_MISMATCH",
        "RULE_TEMP_EXCURSION_DURATION",
        "RULE_DATA_GAP",
        "RULE_CALIBRATION_EXPIRED",
        "RULE_INSTRUMENT_FAILURE",
    ] {
        let rule = rules::rule(id).unwrap_or_else(|| panic!("{id} must be registered"));
        assert!(
            !rule.source_systems.is_empty(),
            "{id} must declare the source systems it applies to"
        );
        assert!(
            !rule.condition.trim().is_empty(),
            "{id} must state a condition"
        );
    }
    assert!(rules::rule("RULE_MADE_UP").is_none());
}
