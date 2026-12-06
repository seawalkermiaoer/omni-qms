//! Kernel tests: change identification for a source system without versions.
//!
//! Final plan section 2: when the source version is missing the platform defines
//! an auditable way to identify a change, and never fabricates a version or a
//! collection time.

use qms_kernel::change_identification::{
    identify_change, ChangeError, ChangeIdentity, ChangeScheme,
};

const DIGEST: &str = "66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0";

#[test]
fn a_reported_version_identifies_the_change() {
    let identity = identify_change(Some(" 3 "), DIGEST, Some(ChangeScheme::SourceVersion))
        .expect("a version identifies the change");
    assert_eq!(
        identity,
        ChangeIdentity {
            scheme: ChangeScheme::SourceVersion,
            key: "3".to_string(),
        }
    );
}

#[test]
fn a_declared_digest_scheme_identifies_a_change_without_a_version() {
    let identity = identify_change(None, DIGEST, Some(ChangeScheme::PayloadDigest))
        .expect("the payload digest identifies the change");
    assert_eq!(identity.scheme, ChangeScheme::PayloadDigest);
    assert_eq!(identity.key, DIGEST);
}

#[test]
fn an_undeclared_system_may_not_deliver_a_record_without_a_version() {
    for declared in [None, Some(ChangeScheme::SourceVersion)] {
        let error = identify_change(None, DIGEST, declared).expect_err("no scheme was declared");
        assert_eq!(error, ChangeError::VersionRequired);
        assert_eq!(error.code(), "SOURCE_VERSION_REQUIRED");
    }
}

#[test]
fn a_blank_version_is_not_a_version() {
    for version in [Some(""), Some("   ")] {
        let error = identify_change(version, DIGEST, Some(ChangeScheme::SourceVersion))
            .expect_err("a blank version may not be stored as one");
        assert_eq!(error, ChangeError::VersionRequired);
        // Under a declared digest scheme a blank version is simply no version,
        // so the digest carries the identity instead of an invented version.
        let identity = identify_change(version, DIGEST, Some(ChangeScheme::PayloadDigest))
            .expect("a blank version is no version at all");
        assert_eq!(identity.scheme, ChangeScheme::PayloadDigest);
        assert_eq!(identity.key, DIGEST);
    }
}

#[test]
fn a_versionless_record_needs_a_digest() {
    let error = identify_change(None, "  ", Some(ChangeScheme::PayloadDigest))
        .expect_err("without a digest nothing identifies the change");
    assert_eq!(error, ChangeError::DigestRequired);
    assert_eq!(error.code(), "SOURCE_CHANGE_KEY_REQUIRED");
}

#[test]
fn a_versioned_system_may_still_report_its_own_version() {
    let identity = identify_change(Some("7"), DIGEST, Some(ChangeScheme::PayloadDigest))
        .expect("a reported version wins over the declared scheme");
    assert_eq!(identity.scheme, ChangeScheme::SourceVersion);
    assert_eq!(identity.key, "7");
}

#[test]
fn schemes_parse_their_persisted_names() {
    assert_eq!(
        ChangeScheme::parse("SOURCE_VERSION"),
        Some(ChangeScheme::SourceVersion)
    );
    assert_eq!(
        ChangeScheme::parse("PAYLOAD_DIGEST"),
        Some(ChangeScheme::PayloadDigest)
    );
    assert_eq!(ChangeScheme::parse("TIMESTAMP"), None);
    assert_eq!(ChangeScheme::SourceVersion.as_str(), "SOURCE_VERSION");
    assert_eq!(ChangeScheme::PayloadDigest.as_str(), "PAYLOAD_DIGEST");
}

#[test]
fn every_refusal_names_itself() {
    assert_eq!(
        ChangeError::VersionRequired.code(),
        "SOURCE_VERSION_REQUIRED"
    );
    assert!(!ChangeError::VersionRequired.message().is_empty());
    assert_eq!(
        ChangeError::DigestRequired.code(),
        "SOURCE_CHANGE_KEY_REQUIRED"
    );
    assert!(!ChangeError::DigestRequired.message().is_empty());
}
