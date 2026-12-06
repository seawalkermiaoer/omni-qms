//! Final plan section 2: how a change is identified when a source system does
//! not version its records.
//!
//! A source system that carries no version may still be ingested, but the
//! platform may never invent a version or a collection time for it. The tenant
//! declares in the source data contract that the system identifies a change by
//! the digest of the delivered payload, and the platform stores that digest as
//! the change key next to an empty source version.

/// How a source system identifies that a record changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeScheme {
    /// The source system reports a version of its own.
    SourceVersion,
    /// The source system reports no version, so the digest of the delivered
    /// payload identifies the change.
    PayloadDigest,
}

impl ChangeScheme {
    pub fn as_str(self) -> &'static str {
        match self {
            ChangeScheme::SourceVersion => "SOURCE_VERSION",
            ChangeScheme::PayloadDigest => "PAYLOAD_DIGEST",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "SOURCE_VERSION" => Some(ChangeScheme::SourceVersion),
            "PAYLOAD_DIGEST" => Some(ChangeScheme::PayloadDigest),
            _ => None,
        }
    }
}

/// What identifies the version of a record that was delivered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeIdentity {
    pub scheme: ChangeScheme,
    pub key: String,
}

/// Why a delivered record could not be given a change identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangeError {
    /// No version arrived and the tenant never declared that this source
    /// system identifies changes by payload digest.
    VersionRequired,
    /// The digest that would carry the change identity is missing.
    DigestRequired,
}

impl ChangeError {
    pub fn code(&self) -> &'static str {
        match self {
            ChangeError::VersionRequired => "SOURCE_VERSION_REQUIRED",
            ChangeError::DigestRequired => "SOURCE_CHANGE_KEY_REQUIRED",
        }
    }

    pub fn message(&self) -> String {
        match self {
            ChangeError::VersionRequired => {
                "this source system reports no version and its data contract does not declare \
                 `version_scheme` PAYLOAD_DIGEST, so the platform refuses to invent one"
                    .to_string()
            }
            ChangeError::DigestRequired => {
                "a versionless record needs the digest of its payload as its change key".to_string()
            }
        }
    }
}

/// Identifies what changed, without ever fabricating a source version.
///
/// A blank version is treated as no version at all: an empty string is not a
/// version, and turning it into one would be a fabrication.
pub fn identify_change(
    source_version: Option<&str>,
    payload_hash: &str,
    declared: Option<ChangeScheme>,
) -> Result<ChangeIdentity, ChangeError> {
    match source_version.map(str::trim).filter(|raw| !raw.is_empty()) {
        Some(version) => Ok(ChangeIdentity {
            scheme: ChangeScheme::SourceVersion,
            key: version.to_string(),
        }),
        None => {
            if declared != Some(ChangeScheme::PayloadDigest) {
                return Err(ChangeError::VersionRequired);
            }
            let key = payload_hash.trim();
            if key.is_empty() {
                return Err(ChangeError::DigestRequired);
            }
            Ok(ChangeIdentity {
                scheme: ChangeScheme::PayloadDigest,
                key: key.to_string(),
            })
        }
    }
}
