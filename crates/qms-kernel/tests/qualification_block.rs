//! Final plan section 7.1: an expired licence, a revoked authority or a position
//! mismatch must not only raise an alarm, it must block that person's approvals.

use qms_kernel::gate::Action;
use qms_kernel::qualification::{
    blocks_approval, evaluate, is_blocking_rule, may_resolve, Finding, Qualification,
};
use uuid::Uuid;

fn finding(rule_id: &str, status: &str) -> Finding {
    Finding {
        rule_id: rule_id.to_string(),
        event_id: Uuid::new_v4(),
        status: status.to_string(),
    }
}

#[test]
fn only_the_three_qualification_rules_block_approvals() {
    assert!(is_blocking_rule("RULE_LICENSE_EXPIRED"));
    assert!(is_blocking_rule("RULE_AUTHORITY_REVOKED"));
    assert!(is_blocking_rule("RULE_POSITION_MISMATCH"));

    assert!(!is_blocking_rule("RULE_INSPECTION_ABNORMAL"));
    assert!(!is_blocking_rule("RULE_DATA_GAP"));
    assert!(!is_blocking_rule("RULE_TEMP_EXCURSION_DURATION"));
    assert!(!is_blocking_rule("RULE_MADE_UP"));
    assert!(!is_blocking_rule(""));
}

#[test]
fn an_open_qualification_finding_blocks() {
    let open = finding("RULE_LICENSE_EXPIRED", "OPEN");
    match evaluate(std::slice::from_ref(&open)) {
        Qualification::Blocked(findings) => {
            assert_eq!(findings.len(), 1);
            assert_eq!(findings[0].rule_id, "RULE_LICENSE_EXPIRED");
            assert_eq!(findings[0].event_id, open.event_id);
        }
        Qualification::Clear => panic!("an open expired licence must block"),
    }
}

#[test]
fn every_open_qualification_finding_is_reported() {
    let findings = vec![
        finding("RULE_LICENSE_EXPIRED", "OPEN"),
        finding("RULE_AUTHORITY_REVOKED", "INVESTIGATION"),
        finding("RULE_POSITION_MISMATCH", "CONTAINMENT_IN_PROGRESS"),
    ];
    match evaluate(&findings) {
        Qualification::Blocked(blocked) => assert_eq!(blocked.len(), 3),
        Qualification::Clear => panic!("three open findings must block"),
    }
}

#[test]
fn a_resolved_finding_no_longer_blocks() {
    for status in ["CLOSED", "CANCELLED"] {
        let resolved = finding("RULE_AUTHORITY_REVOKED", status);
        assert!(
            matches!(evaluate(&[resolved]), Qualification::Clear),
            "a {status} finding must no longer block"
        );
    }
}

#[test]
fn findings_that_are_not_about_qualification_never_block() {
    let findings = vec![
        finding("RULE_INSPECTION_ABNORMAL", "OPEN"),
        finding("RULE_DATA_GAP", "OPEN"),
        finding("RULE_MADE_UP", "OPEN"),
    ];
    assert!(matches!(evaluate(&findings), Qualification::Clear));
}

#[test]
fn no_findings_is_clear() {
    assert!(matches!(evaluate(&[]), Qualification::Clear));
}

#[test]
fn the_subject_may_never_resolve_their_own_finding() {
    let subject = Uuid::new_v4();
    assert!(!may_resolve(Some(subject), subject));
    assert!(may_resolve(Some(subject), Uuid::new_v4()));
    assert!(may_resolve(None, subject));
}

#[test]
fn only_the_high_risk_approvals_are_gated() {
    for action in [
        Action::Sign,
        Action::CloseRecord,
        Action::Release,
        Action::StartRecall,
        Action::ApproveEffectiveness,
    ] {
        assert!(blocks_approval(action), "{} must be gated", action.as_str());
    }

    for action in [
        Action::Read,
        Action::CreateAiDraft,
        Action::WriteRecord,
        Action::RecordSourceFact,
        Action::IssueContainmentCommand,
        Action::AcknowledgeCommand,
    ] {
        assert!(
            !blocks_approval(action),
            "{} must never be gated by a qualification finding",
            action.as_str()
        );
    }
}
