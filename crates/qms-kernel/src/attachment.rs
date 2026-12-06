//! Evidence attachments.
//!
//! Final plan sections 5, 8 and 12: evidence such as disposal photos and
//! videos lives outside the database in a content-addressed object store. The
//! kernel owns the deterministic part — what an attachment must carry, how
//! large it may be and how its bytes are verified against the recorded digest
//! — so that the same rule is enforced by the API and by the Auto-OQ evidence
//! run.

use crate::canonical::sm3_hex;

/// The largest attachment the transport accepts, in bytes.
///
/// Content travels as base64 inside a JSON body that the request middleware
/// caps at 8 MiB, so the raw limit stays below that ceiling.
pub const MAX_ATTACHMENT_BYTES: i64 = 4 * 1024 * 1024;

/// What kind of evidence an attachment is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AttachmentKind {
    Image,
    Video,
    Document,
    Other,
}

impl AttachmentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            AttachmentKind::Image => "IMAGE",
            AttachmentKind::Video => "VIDEO",
            AttachmentKind::Document => "DOCUMENT",
            AttachmentKind::Other => "OTHER",
        }
    }

    pub fn parse(value: &str) -> Option<AttachmentKind> {
        match value {
            "IMAGE" => Some(AttachmentKind::Image),
            "VIDEO" => Some(AttachmentKind::Video),
            "DOCUMENT" => Some(AttachmentKind::Document),
            "OTHER" => Some(AttachmentKind::Other),
            _ => None,
        }
    }
}

/// Why an attachment was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AttachmentError {
    FileNameRequired,
    ContentTypeRequired,
    EmptyContent,
    TooLarge { size_bytes: i64, max_bytes: i64 },
    UnknownKind(String),
    HashMismatch { expected: String, actual: String },
}

impl AttachmentError {
    /// Stable machine readable code used by the HTTP layer.
    pub fn code(&self) -> &'static str {
        match self {
            AttachmentError::FileNameRequired => "ATTACHMENT_FILENAME_REQUIRED",
            AttachmentError::ContentTypeRequired => "ATTACHMENT_CONTENT_TYPE_REQUIRED",
            AttachmentError::EmptyContent => "ATTACHMENT_EMPTY",
            AttachmentError::TooLarge { .. } => "ATTACHMENT_TOO_LARGE",
            AttachmentError::UnknownKind(_) => "ATTACHMENT_KIND_UNKNOWN",
            AttachmentError::HashMismatch { .. } => "ATTACHMENT_HASH_MISMATCH",
        }
    }

    pub fn message(&self) -> String {
        match self {
            AttachmentError::FileNameRequired => "an attachment needs a file name".to_string(),
            AttachmentError::ContentTypeRequired => {
                "an attachment needs a content type".to_string()
            }
            AttachmentError::EmptyContent => "an attachment needs content".to_string(),
            AttachmentError::TooLarge {
                size_bytes,
                max_bytes,
            } => format!("attachment of {size_bytes} bytes exceeds the {max_bytes} byte limit"),
            AttachmentError::UnknownKind(kind) => format!("unknown attachment kind {kind}"),
            AttachmentError::HashMismatch { expected, actual } => format!(
                "stored content does not match the recorded digest: expected {expected}, found {actual}"
            ),
        }
    }
}

impl std::fmt::Display for AttachmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for AttachmentError {}

/// What is recorded about one attachment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachmentMetadata {
    pub file_name: String,
    pub content_type: String,
    pub kind: AttachmentKind,
    pub size_bytes: i64,
    pub content_hash: String,
}

/// The SM3 digest of the attachment bytes, lower-case hex.
pub fn content_hash(bytes: &[u8]) -> String {
    sm3_hex(bytes)
}

/// Validates one attachment and derives its recorded metadata.
pub fn build_metadata(
    file_name: &str,
    content_type: &str,
    kind: &str,
    bytes: &[u8],
    max_bytes: i64,
) -> Result<AttachmentMetadata, AttachmentError> {
    if file_name.trim().is_empty() {
        return Err(AttachmentError::FileNameRequired);
    }
    if content_type.trim().is_empty() {
        return Err(AttachmentError::ContentTypeRequired);
    }
    let kind = AttachmentKind::parse(kind.trim())
        .ok_or_else(|| AttachmentError::UnknownKind(kind.trim().to_string()))?;
    if bytes.is_empty() {
        return Err(AttachmentError::EmptyContent);
    }
    let size_bytes = bytes.len() as i64;
    if size_bytes > max_bytes {
        return Err(AttachmentError::TooLarge {
            size_bytes,
            max_bytes,
        });
    }

    Ok(AttachmentMetadata {
        file_name: file_name.trim().to_string(),
        content_type: content_type.trim().to_string(),
        kind,
        size_bytes,
        content_hash: content_hash(bytes),
    })
}

/// Verifies stored bytes against the digest recorded when the evidence was
/// captured. A mismatch means the stored evidence was altered.
pub fn verify_content(bytes: &[u8], expected_hash: &str) -> Result<(), AttachmentError> {
    let actual = content_hash(bytes);
    if actual == expected_hash {
        Ok(())
    } else {
        Err(AttachmentError::HashMismatch {
            expected: expected_hash.to_string(),
            actual,
        })
    }
}
