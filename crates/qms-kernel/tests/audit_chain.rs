//! Kernel tests: per-tenant SM3 audit chain and tamper detection.
//!
//! Final plan section 5: each tenant has an independent continuous audit chain
//! where normalized records are linked to the previous digest with SM3. SM3
//! detects unsynchronized changes; it does not prove source truth and does not
//! resist a privileged whole-chain rewrite without external anchoring.

use chrono::{TimeZone, Utc};
use qms_kernel::audit::{
    genesis_hash, verify_chain, AuditRecord, ChainVerification, AUDIT_LIMITATION_NOTE,
};
use serde_json::json;
use uuid::Uuid;

const TENANT_A: Uuid = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);
const TENANT_B: Uuid = Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222);
const ACTOR: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0001);

fn at(seq: i64) -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap() + chrono::Duration::seconds(seq)
}

fn build_chain(tenant: Uuid, n: i64) -> Vec<AuditRecord> {
    let mut records = Vec::new();
    let mut prev = genesis_hash(tenant);
    for seq in 1..=n {
        let record = AuditRecord::new(
            tenant,
            seq,
            at(seq),
            "HUMAN".to_string(),
            ACTOR,
            format!("ACTION_{seq}"),
            "BUSINESS".to_string(),
            Some("QUALITY_EVENT".to_string()),
            Some(Uuid::from_u128(seq as u128)),
            None,
            None,
            json!({ "seq": seq, "note": "synthetic" }),
            prev.clone(),
        )
        .expect("record");
        prev = record.record_hash.clone();
        records.push(record);
    }
    records
}

#[test]
fn genesis_hash_is_tenant_specific() {
    assert_ne!(genesis_hash(TENANT_A), genesis_hash(TENANT_B));
    assert_eq!(genesis_hash(TENANT_A).len(), 64);
}

#[test]
fn intact_chain_verifies() {
    let chain = build_chain(TENANT_A, 5);
    let verification = verify_chain(TENANT_A, &chain);
    assert!(verification.valid, "{verification:?}");
    assert_eq!(verification.checked, 5);
    assert!(verification.broken_at_seq.is_none());
}

#[test]
fn chain_of_another_tenant_does_not_verify() {
    let chain = build_chain(TENANT_B, 3);
    let verification = verify_chain(TENANT_A, &chain);
    assert!(!verification.valid);
    assert_eq!(verification.broken_at_seq, Some(1));
}

#[test]
fn modifying_a_payload_is_detected() {
    let mut chain = build_chain(TENANT_A, 5);
    chain[2].payload = json!({ "seq": 3, "note": "tampered" });
    let verification = verify_chain(TENANT_A, &chain);
    assert!(!verification.valid);
    assert_eq!(verification.broken_at_seq, Some(3));
}

#[test]
fn modifying_an_action_is_detected() {
    let mut chain = build_chain(TENANT_A, 4);
    chain[1].action = "ACTION_FORGED".to_string();
    let verification = verify_chain(TENANT_A, &chain);
    assert!(!verification.valid);
    assert_eq!(verification.broken_at_seq, Some(2));
}

#[test]
fn deleting_a_record_is_detected() {
    let mut chain = build_chain(TENANT_A, 5);
    chain.remove(2);
    let verification = verify_chain(TENANT_A, &chain);
    assert!(!verification.valid);
    assert!(verification.broken_at_seq.is_some());
}

#[test]
fn reordering_records_is_detected() {
    let mut chain = build_chain(TENANT_A, 4);
    chain.swap(1, 2);
    let verification = verify_chain(TENANT_A, &chain);
    assert!(!verification.valid);
}

#[test]
fn recomputing_a_single_record_hash_without_relinking_is_detected() {
    let mut chain = build_chain(TENANT_A, 4);
    // An attacker edits the payload and recomputes only that record's own hash.
    chain[1].payload = json!({ "seq": 2, "note": "tampered" });
    chain[1].record_hash = chain[1].recompute_hash().expect("recompute");
    let verification = verify_chain(TENANT_A, &chain);
    assert!(!verification.valid, "downstream link must break");
    assert_eq!(verification.broken_at_seq, Some(3));
}

#[test]
fn empty_chain_is_valid() {
    let verification: ChainVerification = verify_chain(TENANT_A, &[]);
    assert!(verification.valid);
    assert_eq!(verification.checked, 0);
}

#[test]
fn limitation_note_is_explicit_about_what_sm3_does_not_prove() {
    let note = AUDIT_LIMITATION_NOTE.to_lowercase();
    assert!(note.contains("source truth") || note.contains("source fact"));
    assert!(note.contains("anchor"));
    assert!(note.contains("rewrite") || note.contains("recompute"));
}
