//! Final plan section 8: retention rules are versioned per record category,
//! product and entity, every applicable rule must be satisfied, and a legal hold
//! or an open investigation never lets a record be disposed of.

use chrono::{DateTime, Utc};
use qms_kernel::retention::{evaluate, RecordFacts, RetentionBlocker, RetentionRule};

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("a valid timestamp")
        .with_timezone(&Utc)
}

fn rule(
    regulation_ref: &str,
    version: i32,
    months: Option<i64>,
    years: Option<i64>,
) -> RetentionRule {
    RetentionRule {
        record_category: "INCOMING_INSPECTION".to_string(),
        product_ref: None,
        entity_ref: None,
        regulation_ref: regulation_ref.to_string(),
        version,
        months_after_shelf_life: months,
        minimum_years: years,
    }
}

fn facts() -> RecordFacts {
    RecordFacts {
        record_category: Some("INCOMING_INSPECTION".to_string()),
        product_ref: Some("PROD-001".to_string()),
        entity_ref: Some("ENTITY-A".to_string()),
        recorded_at: at("2026-01-15T00:00:00Z"),
        shelf_life_end: Some(at("2026-06-15T00:00:00Z")),
        legal_hold: false,
        investigation_open: false,
    }
}

#[test]
fn every_applicable_rule_must_be_satisfied_so_the_longest_wins() {
    let rules = [
        rule("S3-50-51", 1, Some(6), Some(2)),
        rule("S4-23", 1, Some(6), Some(3)),
    ];

    let decision = evaluate(&rules, &facts(), at("2030-01-01T00:00:00Z"));

    assert_eq!(decision.retain_until, Some(at("2029-01-15T00:00:00Z")));
    assert_eq!(decision.applied_rules.len(), 2);
    assert!(decision.blockers.is_empty());
    assert!(decision.disposable);
}

#[test]
fn an_unknown_shelf_life_never_shortens_retention() {
    let rules = [rule("S3-50-51", 1, Some(6), None)];
    let mut facts = facts();
    facts.shelf_life_end = None;

    let decision = evaluate(&rules, &facts, at("2030-01-01T00:00:00Z"));

    assert_eq!(
        decision.blockers,
        vec![RetentionBlocker::ShelfLifeUnknown {
            regulation_ref: "S3-50-51".to_string()
        }]
    );
    assert!(!decision.disposable);
}

#[test]
fn a_record_without_a_category_is_never_disposable() {
    let rules = [rule("S3-50-51", 1, Some(6), Some(2))];
    let mut facts = facts();
    facts.record_category = None;

    let decision = evaluate(&rules, &facts, at("2030-01-01T00:00:00Z"));

    assert_eq!(
        decision.blockers,
        vec![RetentionBlocker::RecordCategoryUnknown]
    );
    assert!(!decision.disposable);
}

#[test]
fn no_applicable_rule_is_never_disposable() {
    let mut other = rule("S3-50-51", 1, Some(6), Some(2));
    other.record_category = "RECALL".to_string();

    let decision = evaluate(&[other], &facts(), at("2030-01-01T00:00:00Z"));

    assert_eq!(decision.blockers, vec![RetentionBlocker::NoApplicableRule]);
    assert!(!decision.disposable);
}

#[test]
fn a_legal_hold_blocks_disposal_even_when_retention_has_elapsed() {
    let rules = [rule("S3-50-51", 1, Some(6), Some(2))];
    let mut facts = facts();
    facts.legal_hold = true;

    let decision = evaluate(&rules, &facts, at("2030-01-01T00:00:00Z"));

    assert_eq!(decision.blockers, vec![RetentionBlocker::LegalHold]);
    assert!(!decision.disposable);
}

#[test]
fn an_open_investigation_blocks_disposal() {
    let rules = [rule("S3-50-51", 1, Some(6), Some(2))];
    let mut facts = facts();
    facts.investigation_open = true;

    let decision = evaluate(&rules, &facts, at("2030-01-01T00:00:00Z"));

    assert_eq!(decision.blockers, vec![RetentionBlocker::InvestigationOpen]);
    assert!(!decision.disposable);
}

#[test]
fn retention_that_has_not_elapsed_blocks_disposal() {
    let rules = [rule("S3-50-51", 1, Some(6), Some(2))];

    let decision = evaluate(&rules, &facts(), at("2027-01-01T00:00:00Z"));

    assert_eq!(
        decision.blockers,
        vec![RetentionBlocker::RetentionNotElapsed {
            retain_until: at("2028-01-15T00:00:00Z")
        }]
    );
    assert!(!decision.disposable);
}

#[test]
fn only_the_latest_version_of_a_regulation_applies() {
    let rules = [
        rule("S3-50-51", 1, None, Some(5)),
        rule("S3-50-51", 2, None, Some(2)),
    ];

    let decision = evaluate(&rules, &facts(), at("2030-01-01T00:00:00Z"));

    assert_eq!(decision.retain_until, Some(at("2028-01-15T00:00:00Z")));
    assert_eq!(decision.applied_rules.len(), 1);
    assert_eq!(decision.applied_rules[0].version, 2);
}

#[test]
fn a_product_specific_rule_applies_only_to_that_product() {
    let mut other_product = rule("S3-50-51", 1, None, Some(10));
    other_product.product_ref = Some("PROD-002".to_string());

    let refused = evaluate(
        &[other_product.clone()],
        &facts(),
        at("2030-01-01T00:00:00Z"),
    );
    assert_eq!(refused.blockers, vec![RetentionBlocker::NoApplicableRule]);

    other_product.product_ref = Some("PROD-001".to_string());
    let applied = evaluate(&[other_product], &facts(), at("2040-01-01T00:00:00Z"));
    assert_eq!(applied.retain_until, Some(at("2036-01-15T00:00:00Z")));
    assert!(applied.disposable);
}

#[test]
fn an_invalid_rule_that_claims_to_apply_blocks_disposal() {
    let rules = [rule("S3-50-51", 1, None, None)];

    let decision = evaluate(&rules, &facts(), at("2030-01-01T00:00:00Z"));

    assert_eq!(
        decision.blockers,
        vec![RetentionBlocker::RuleInvalid {
            regulation_ref: "S3-50-51".to_string()
        }]
    );
    assert!(!decision.disposable);
}
