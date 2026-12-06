//! Kernel tests: deletion markers and inbound ingest failure handling.
//!
//! Final plan section 3 item 6: a source system may delete a fact, and the
//! platform records that as a marker version instead of erasing history. An
//! ingest that keeps failing is dead-lettered after a bounded number of
//! attempts instead of being retried forever.

use chrono::{TimeZone, Utc};
use qms_kernel::source::{
    ingest_failure_status, validate_deletion, AffectedObject, DeletionInput, ImpactAssessment,
    IngestFailureStatus, SourceError, MAX_INGEST_ATTEMPTS,
};
use uuid::Uuid;

fn deletion_input() -> DeletionInput {
    DeletionInput {
        new_version: 2,
        source_version: Some("4".to_string()),
        occurred_at: Utc.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap(),
        unit: "cfu_per_25g".to_string(),
        sync_run_id: "SYNC-2026-12-03-001".to_string(),
        reason: "The sample was voided by the laboratory".to_string(),
        impact: ImpactAssessment {
            summary: "Re-evaluate the release decision for LOT-2026-0001".to_string(),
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
fn a_deletion_appends_a_marker_version_and_preserves_signed_versions() {
    let outcome = validate_deletion(1, &[1], false, &deletion_input()).expect("valid deletion");
    assert_eq!(outcome.append_version, 2);
    assert_eq!(outcome.superseded_version, 1);
    assert_eq!(outcome.preserved_signed_versions, vec![1]);
    assert!(outcome.requires_re_review);
    assert!(outcome.requires_resign);
}

#[test]
fn a_deletion_must_increase_the_version() {
    let mut input = deletion_input();
    input.new_version = 1;
    let err = validate_deletion(1, &[], false, &input).expect_err("version must increase");
    assert!(
        matches!(err, SourceError::VersionNotIncreasing { .. }),
        "{err:?}"
    );
}

#[test]
fn a_deletion_requires_a_reason() {
    let mut input = deletion_input();
    input.reason = "   ".to_string();
    let err = validate_deletion(1, &[], false, &input).expect_err("reason required");
    assert!(matches!(err, SourceError::EmptyDeletionReason), "{err:?}");
}

#[test]
fn a_deletion_requires_an_impact_assessment() {
    let mut input = deletion_input();
    input.impact.summary = String::new();
    let err = validate_deletion(1, &[], false, &input).expect_err("impact required");
    assert!(matches!(err, SourceError::DeletionImpactMissing), "{err:?}");
}

#[test]
fn a_deletion_that_ignores_signed_evidence_is_rejected() {
    let mut input = deletion_input();
    input.impact.requires_resign = false;
    let err = validate_deletion(1, &[1], false, &input)
        .expect_err("signed evidence impact must be acknowledged");
    assert!(
        matches!(err, SourceError::InvalidDeletionImpact { .. }),
        "{err:?}"
    );

    let mut input = deletion_input();
    input.impact.requires_re_review = false;
    let err = validate_deletion(1, &[1], false, &input)
        .expect_err("signed evidence impact must trigger re-review");
    assert!(
        matches!(err, SourceError::InvalidDeletionImpact { .. }),
        "{err:?}"
    );
}

#[test]
fn an_already_deleted_record_cannot_be_deleted_again() {
    let err = validate_deletion(2, &[], true, &deletion_input())
        .expect_err("a second deletion is refused");
    assert!(matches!(err, SourceError::AlreadyDeleted), "{err:?}");
}

#[test]
fn a_deletion_requires_the_mandatory_envelope_fields() {
    for field in ["source_version", "unit", "sync_run_id"] {
        let mut input = deletion_input();
        match field {
            "source_version" => input.source_version = Some(String::new()),
            "unit" => input.unit = String::new(),
            "sync_run_id" => input.sync_run_id = String::new(),
            _ => unreachable!(),
        }
        let err = validate_deletion(1, &[], false, &input).expect_err(field);
        assert!(
            matches!(err, SourceError::MissingField { .. }),
            "expected MissingField for {field}, got {err:?}"
        );
    }
}

#[test]
fn a_versionless_deletion_appends_the_platform_version() {
    let mut input = deletion_input();
    input.source_version = None;
    let outcome = validate_deletion(1, &[], false, &input).expect("versionless deletion");
    assert_eq!(outcome.append_version, 2);
}

#[test]
fn an_ingest_failure_is_dead_lettered_after_the_attempt_limit() {
    assert_eq!(MAX_INGEST_ATTEMPTS, 3);
    assert_eq!(
        ingest_failure_status(1, MAX_INGEST_ATTEMPTS),
        IngestFailureStatus::Open
    );
    assert_eq!(
        ingest_failure_status(MAX_INGEST_ATTEMPTS - 1, MAX_INGEST_ATTEMPTS),
        IngestFailureStatus::Open
    );
    assert_eq!(
        ingest_failure_status(MAX_INGEST_ATTEMPTS, MAX_INGEST_ATTEMPTS),
        IngestFailureStatus::DeadLetter
    );
    assert_eq!(
        ingest_failure_status(MAX_INGEST_ATTEMPTS + 5, MAX_INGEST_ATTEMPTS),
        IngestFailureStatus::DeadLetter
    );
}

#[test]
fn ingest_failure_status_parses_its_persisted_names() {
    assert_eq!(
        IngestFailureStatus::parse("OPEN"),
        Some(IngestFailureStatus::Open)
    );
    assert_eq!(
        IngestFailureStatus::parse("DEAD_LETTER"),
        Some(IngestFailureStatus::DeadLetter)
    );
    assert_eq!(
        IngestFailureStatus::parse("REPLAYED"),
        Some(IngestFailureStatus::Replayed)
    );
    assert_eq!(IngestFailureStatus::parse("UNKNOWN"), None);
}
