//! Kernel tests: source fact envelope and correction semantics.
//!
//! Final plan sections 2 and 3: every source fact records source_system,
//! source_record_id, source_version, site_id, occurred_at, ingested_at, unit,
//! payload_hash and sync_run_id. Corrections append a version and an impact
//! assessment; signed evidence is never overwritten.

use chrono::{TimeZone, Utc};
use qms_kernel::canonical::{canonicalize, digest_value, sm3_hex};
use qms_kernel::source::{
    validate_correction, validate_fact, AffectedObject, CorrectionInput, ImpactAssessment,
    SourceError, SourceFact,
};
use serde_json::json;
use uuid::Uuid;

fn base_fact() -> SourceFact {
    let payload = json!({
        "test_code": "MICRO-01",
        "result": "ABNORMAL",
        "value": 42
    });
    let payload_hash = digest_value(&payload).expect("digest");
    SourceFact {
        source_system: "LIMS".to_string(),
        source_record_id: "LIMS-2026-0001".to_string(),
        source_version: Some("3".to_string()),
        site_id: "SITE-A".to_string(),
        occurred_at: Utc.with_ymd_and_hms(2026, 12, 1, 8, 0, 0).unwrap(),
        ingested_at: Utc.with_ymd_and_hms(2026, 12, 1, 8, 5, 0).unwrap(),
        unit: "cfu_per_25g".to_string(),
        quantity: Some(480),
        payload,
        payload_hash,
        sync_run_id: "SYNC-2026-12-01-001".to_string(),
    }
}

#[test]
fn complete_source_fact_is_accepted() {
    validate_fact(&base_fact()).expect("complete fact");
}

#[test]
fn a_negative_business_quantity_is_refused() {
    let mut fact = base_fact();
    fact.quantity = Some(-1);
    let err = validate_fact(&fact).expect_err("negative quantity");
    assert!(
        matches!(err, SourceError::NegativeQuantity { .. }),
        "{err:?}"
    );

    let mut correction = correction_input();
    correction.quantity = Some(-1);
    let err = validate_correction(1, &[], &correction).expect_err("negative quantity");
    assert!(
        matches!(err, SourceError::NegativeQuantity { .. }),
        "{err:?}"
    );
}

#[test]
fn every_mandatory_source_field_is_enforced() {
    for field in [
        "source_system",
        "source_record_id",
        "source_version",
        "site_id",
        "unit",
        "sync_run_id",
    ] {
        let mut fact = base_fact();
        match field {
            "source_system" => fact.source_system = String::new(),
            "source_record_id" => fact.source_record_id = String::new(),
            "source_version" => fact.source_version = Some(String::new()),
            "site_id" => fact.site_id = String::new(),
            "unit" => fact.unit = String::new(),
            "sync_run_id" => fact.sync_run_id = String::new(),
            _ => unreachable!(),
        }
        let err = validate_fact(&fact).expect_err(field);
        assert!(
            matches!(err, SourceError::MissingField { .. }),
            "expected MissingField for {field}, got {err:?}"
        );
    }
}

#[test]
fn a_versionless_fact_is_accepted_without_inventing_a_version() {
    let mut fact = base_fact();
    fact.source_version = None;
    validate_fact(&fact).expect("the envelope carries no version and invents none");
}

#[test]
fn a_versionless_correction_appends_the_platform_version() {
    let mut correction = correction_input();
    correction.source_version = None;
    let outcome = validate_correction(1, &[], &correction).expect("versionless correction");
    assert_eq!(outcome.append_version, 2);
    assert_eq!(outcome.superseded_version, 1);
}

#[test]
fn payload_hash_must_match_the_payload() {
    let mut fact = base_fact();
    fact.payload = json!({"test_code": "MICRO-01", "result": "NORMAL", "value": 1});
    let err = validate_fact(&fact).expect_err("tampered payload");
    assert!(
        matches!(err, SourceError::PayloadHashMismatch { .. }),
        "{err:?}"
    );
}

#[test]
fn payload_hash_is_key_order_independent() {
    let a = json!({"b": 2, "a": 1});
    let b = json!({"a": 1, "b": 2});
    assert_eq!(digest_value(&a).unwrap(), digest_value(&b).unwrap());
    assert_eq!(canonicalize(&a).unwrap(), "{\"a\":1,\"b\":2}");
}

#[test]
fn payload_hash_rejects_floating_point_values() {
    let value = json!({"measured": 1.5});
    assert!(
        canonicalize(&value).is_err(),
        "floats break deterministic jsonb round-trip"
    );
}

#[test]
fn sm3_is_the_digest_algorithm() {
    // SM3("abc") is a published test vector.
    assert_eq!(
        sm3_hex(b"abc"),
        "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0"
    );
}

fn correction_input() -> CorrectionInput {
    let payload = json!({"test_code": "MICRO-01", "result": "NORMAL", "value": 3});
    CorrectionInput {
        new_version: 2,
        source_version: Some("4".to_string()),
        occurred_at: Utc.with_ymd_and_hms(2026, 12, 2, 9, 0, 0).unwrap(),
        unit: "cfu_per_25g".to_string(),
        quantity: Some(120),
        payload_hash: digest_value(&payload).expect("digest"),
        payload,
        sync_run_id: "SYNC-2026-12-02-001".to_string(),
        reason: "Laboratory transcription error confirmed by analyst".to_string(),
        impact: ImpactAssessment {
            summary: "Re-evaluate release decision for LOT-2026-0001".to_string(),
            affected_objects: vec![AffectedObject {
                object_type: "QUALITY_EVENT".to_string(),
                object_id: Uuid::from_u128(1),
                evidence_version: 1,
                signed: true,
            }],
            requires_re_review: true,
            requires_resign: true,
        },
    }
}

#[test]
fn correction_appends_a_version_and_preserves_signed_versions() {
    let outcome = validate_correction(1, &[1], &correction_input()).expect("valid correction");
    assert_eq!(outcome.append_version, 2);
    assert_eq!(outcome.superseded_version, 1);
    assert_eq!(outcome.preserved_signed_versions, vec![1]);
    assert!(outcome.requires_re_review);
    assert!(outcome.requires_resign);
}

#[test]
fn correction_version_must_increase() {
    let mut correction = correction_input();
    correction.new_version = 1;
    let err = validate_correction(1, &[], &correction).expect_err("version must increase");
    assert!(
        matches!(err, SourceError::VersionNotIncreasing { .. }),
        "{err:?}"
    );
}

#[test]
fn correction_requires_a_reason() {
    let mut correction = correction_input();
    correction.reason = "   ".to_string();
    let err = validate_correction(1, &[], &correction).expect_err("reason required");
    assert!(matches!(err, SourceError::EmptyCorrectionReason), "{err:?}");
}

#[test]
fn correction_requires_an_impact_assessment() {
    let mut correction = correction_input();
    correction.impact.summary = String::new();
    let err = validate_correction(1, &[], &correction).expect_err("impact required");
    assert!(
        matches!(err, SourceError::ImpactAssessmentMissing),
        "{err:?}"
    );
}

#[test]
fn correction_that_ignores_signed_evidence_is_rejected() {
    let mut correction = correction_input();
    correction.impact.requires_resign = false;
    let err = validate_correction(1, &[1], &correction)
        .expect_err("signed evidence impact must be acknowledged");
    assert!(
        matches!(err, SourceError::InvalidImpactAssessment { .. }),
        "{err:?}"
    );

    let mut correction = correction_input();
    correction.impact.requires_re_review = false;
    let err = validate_correction(1, &[1], &correction)
        .expect_err("signed evidence impact must trigger re-review");
    assert!(
        matches!(err, SourceError::InvalidImpactAssessment { .. }),
        "{err:?}"
    );
}

#[test]
fn correction_payload_hash_must_match() {
    let mut correction = correction_input();
    correction.payload = json!({"test_code": "MICRO-01", "result": "ABNORMAL", "value": 99});
    let err = validate_correction(1, &[], &correction).expect_err("hash mismatch");
    assert!(
        matches!(err, SourceError::PayloadHashMismatch { .. }),
        "{err:?}"
    );
}

#[test]
fn correction_of_an_unsigned_version_does_not_force_resign() {
    let mut correction = correction_input();
    correction.impact.affected_objects = vec![AffectedObject {
        object_type: "QUALITY_EVENT".to_string(),
        object_id: Uuid::from_u128(2),
        evidence_version: 1,
        signed: false,
    }];
    correction.impact.requires_resign = false;
    let outcome = validate_correction(1, &[], &correction).expect("unsigned impact is fine");
    assert!(!outcome.requires_resign);
    assert!(outcome.preserved_signed_versions.is_empty());
}
