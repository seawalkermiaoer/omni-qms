//! Final plan sections 5, 8 and 12: evidence attachments are content addressed,
//! size bounded and verifiable against the recorded digest.

use qms_kernel::attachment::{
    build_metadata, content_hash, verify_content, AttachmentError, AttachmentKind,
    MAX_ATTACHMENT_BYTES,
};
use qms_kernel::canonical::sm3_hex;

#[test]
fn an_attachment_must_carry_a_file_name_a_content_type_and_bytes() {
    let missing_name = build_metadata("", "image/png", "IMAGE", b"bytes", MAX_ATTACHMENT_BYTES)
        .expect_err("a nameless attachment must be refused");
    assert_eq!(missing_name, AttachmentError::FileNameRequired);
    assert_eq!(missing_name.code(), "ATTACHMENT_FILENAME_REQUIRED");

    let missing_type = build_metadata("photo.png", "   ", "IMAGE", b"bytes", MAX_ATTACHMENT_BYTES)
        .expect_err("an attachment without a content type must be refused");
    assert_eq!(missing_type, AttachmentError::ContentTypeRequired);
    assert_eq!(missing_type.code(), "ATTACHMENT_CONTENT_TYPE_REQUIRED");

    let empty = build_metadata("photo.png", "image/png", "IMAGE", b"", MAX_ATTACHMENT_BYTES)
        .expect_err("an empty attachment must be refused");
    assert_eq!(empty, AttachmentError::EmptyContent);
    assert_eq!(empty.code(), "ATTACHMENT_EMPTY");
}

#[test]
fn an_unknown_kind_is_refused() {
    let error = build_metadata(
        "clip.mp3",
        "audio/mpeg",
        "AUDIO",
        b"bytes",
        MAX_ATTACHMENT_BYTES,
    )
    .expect_err("an unknown kind must be refused");
    assert_eq!(error, AttachmentError::UnknownKind("AUDIO".to_string()));
    assert_eq!(error.code(), "ATTACHMENT_KIND_UNKNOWN");
}

#[test]
fn an_oversized_attachment_is_refused_and_the_limit_is_reported() {
    let error = build_metadata("scan.pdf", "application/pdf", "DOCUMENT", &[7u8; 11], 10)
        .expect_err("an oversized attachment must be refused");
    assert_eq!(
        error,
        AttachmentError::TooLarge {
            size_bytes: 11,
            max_bytes: 10
        }
    );
    assert_eq!(error.code(), "ATTACHMENT_TOO_LARGE");

    let at_limit = build_metadata("scan.pdf", "application/pdf", "DOCUMENT", &[7u8; 10], 10)
        .expect("exactly at the limit is allowed");
    assert_eq!(at_limit.size_bytes, 10);
}

#[test]
fn the_recorded_hash_is_the_sm3_digest_of_the_bytes() {
    let bytes = b"disposal photo evidence";
    let metadata = build_metadata(
        "disposal.png",
        "image/png",
        "IMAGE",
        bytes,
        MAX_ATTACHMENT_BYTES,
    )
    .expect("metadata");

    assert_eq!(metadata.content_hash, sm3_hex(bytes));
    assert_eq!(metadata.content_hash, content_hash(bytes));
    assert_eq!(metadata.content_hash.len(), 64);
    assert_eq!(metadata.kind, AttachmentKind::Image);
    assert_eq!(metadata.size_bytes, bytes.len() as i64);
}

#[test]
fn a_modified_body_does_not_verify_against_the_recorded_hash() {
    let recorded = content_hash(b"original evidence");

    verify_content(b"original evidence", &recorded).expect("the untouched body verifies");

    let error = verify_content(b"tampered evidence", &recorded)
        .expect_err("a modified body must not verify");
    assert_eq!(
        error,
        AttachmentError::HashMismatch {
            expected: recorded,
            actual: content_hash(b"tampered evidence"),
        }
    );
    assert_eq!(error.code(), "ATTACHMENT_HASH_MISMATCH");
}

#[test]
fn the_kinds_are_named_and_parsed() {
    for (text, kind) in [
        ("IMAGE", AttachmentKind::Image),
        ("VIDEO", AttachmentKind::Video),
        ("DOCUMENT", AttachmentKind::Document),
        ("OTHER", AttachmentKind::Other),
    ] {
        assert_eq!(AttachmentKind::parse(text), Some(kind));
        assert_eq!(kind.as_str(), text);
    }
    assert_eq!(AttachmentKind::parse("image"), None);
    assert_eq!(AttachmentKind::parse(""), None);
}
