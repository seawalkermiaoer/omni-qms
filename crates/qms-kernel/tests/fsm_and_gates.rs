//! Kernel tests: G0-G3 gate policy and the QualityEvent state machine.
//!
//! Product policy under test (final plan sections 5 and 6):
//!   * G0 authorized read only.
//!   * G1 an Agent may only create AI_DRAFTED records.
//!   * G2 only preauthorized deterministic bounded actions; an LLM may never
//!     stop equipment and may never claim that a hold succeeded.
//!   * G3 high-risk signing/approval is human-only; agent signing or closing is
//!     always rejected and must be security-audited.

use chrono::{TimeZone, Utc};
use qms_kernel::closure::{
    assess_closure, CapaSummary, ClosureBlocker, ClosureInput, ContainmentSummary,
    EvidenceFreshness, InspectionStatus, TestRequirement,
};
use qms_kernel::containment::ContainmentState;
use qms_kernel::fsm::{check_transition, EventState, FsmError, Guard, TransitionContext};
use qms_kernel::gate::{
    authorize, authorize_bounded, Action, Actor, BoundedRequest, Denial, Gate, IdentityKind,
    Preauthorization,
};
use uuid::Uuid;

const TENANT: Uuid = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);

fn human(max_gate: Gate) -> Actor {
    Actor {
        id: Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0001),
        tenant_id: TENANT,
        kind: IdentityKind::Human,
        display_name: "QA Reviewer".to_string(),
        roles: vec!["QA".to_string()],
        max_gate,
        allowed_source_systems: vec![],
    }
}

fn agent() -> Actor {
    Actor {
        id: Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0002),
        tenant_id: TENANT,
        kind: IdentityKind::Agent,
        display_name: "Fixed Agent Actor".to_string(),
        roles: vec!["AGENT".to_string()],
        max_gate: Gate::G2,
        allowed_source_systems: vec![],
    }
}

fn source_system() -> Actor {
    Actor {
        id: Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0003),
        tenant_id: TENANT,
        kind: IdentityKind::System,
        display_name: "Fixed Source System Actor".to_string(),
        roles: vec!["SOURCE_SYSTEM".to_string()],
        max_gate: Gate::G2,
        allowed_source_systems: vec!["LIMS".to_string(), "WMS".to_string()],
    }
}

fn clean_context() -> TransitionContext {
    TransitionContext {
        pending_containment: 0,
        acknowledged_containment: 0,
        verified_containment: 1,
        failed_containment: 0,
        has_capa: true,
        capa_effective: Some(true),
        effectiveness_reviewed: true,
        closure_blockers: vec![],
        signature_present: true,
    }
}

// ---------------------------------------------------------------- G0 .. G3

#[test]
fn g0_read_is_allowed_for_every_identity_kind() {
    for actor in [human(Gate::G0), agent(), source_system()] {
        let gate = authorize(&actor, Action::Read).expect("read must be allowed at G0");
        assert_eq!(gate, Gate::G0);
    }
}

#[test]
fn g1_agent_may_only_create_ai_drafts() {
    let gate = authorize(&agent(), Action::CreateAiDraft).expect("agent may draft at G1");
    assert_eq!(gate, Gate::G1);

    let denial = authorize(&agent(), Action::WriteRecord).expect_err("agent may not write records");
    assert!(
        matches!(denial, Denial::AgentNotPermitted { .. }),
        "{denial:?}"
    );

    let denial =
        authorize(&source_system(), Action::CreateAiDraft).expect_err("system may not draft");
    assert!(
        matches!(denial, Denial::SystemNotPermitted { .. }),
        "{denial:?}"
    );
}

#[test]
fn g2_agent_may_never_issue_a_containment_command() {
    // "never let an LLM stop equipment"
    let denial = authorize(&agent(), Action::IssueContainmentCommand)
        .expect_err("agent must not issue containment commands");
    assert!(
        matches!(denial, Denial::AgentNotPermitted { .. }),
        "{denial:?}"
    );

    // "never let an LLM claim a hold succeeded"
    let denial = authorize(&agent(), Action::AcknowledgeCommand)
        .expect_err("agent must not acknowledge source commands");
    assert!(
        matches!(denial, Denial::AgentNotPermitted { .. }),
        "{denial:?}"
    );

    // Human at G2 may.
    let gate = authorize(&human(Gate::G2), Action::IssueContainmentCommand)
        .expect("human may issue containment at G2");
    assert_eq!(gate, Gate::G2);
}

#[test]
fn g2_bounded_actions_require_a_matching_preauthorization() {
    let now = Utc.with_ymd_and_hms(2026, 12, 5, 0, 0, 0).unwrap();
    let preauth = Preauthorization {
        object_type: "QUALITY_EVENT".to_string(),
        action: Action::IssueContainmentCommand,
        max_quantity: Some(100),
        expires_at: now + chrono::Duration::hours(1),
        site_scope: vec!["SITE-A".to_string()],
    };

    let ok = BoundedRequest {
        object_type: "QUALITY_EVENT".to_string(),
        action: Action::IssueContainmentCommand,
        quantity: Some(50),
        site_id: "SITE-A".to_string(),
        requested_at: now,
    };
    authorize_bounded(&human(Gate::G2), &preauth, &ok).expect("inside bounds");

    let too_many = BoundedRequest {
        quantity: Some(500),
        ..ok.clone()
    };
    assert!(authorize_bounded(&human(Gate::G2), &preauth, &too_many).is_err());

    let wrong_site = BoundedRequest {
        site_id: "SITE-B".to_string(),
        ..ok.clone()
    };
    assert!(authorize_bounded(&human(Gate::G2), &preauth, &wrong_site).is_err());

    let expired = BoundedRequest {
        requested_at: now + chrono::Duration::hours(2),
        ..ok.clone()
    };
    assert!(authorize_bounded(&human(Gate::G2), &preauth, &expired).is_err());

    // An agent is rejected even when a preauthorization happens to name the action.
    let denial = authorize_bounded(&agent(), &preauth, &ok)
        .expect_err("agent is never allowed to run high-risk bounded actions");
    assert!(
        matches!(denial, Denial::AgentNotPermitted { .. }),
        "{denial:?}"
    );
}

#[test]
fn g3_signing_and_closing_is_human_only() {
    for action in [
        Action::Sign,
        Action::CloseRecord,
        Action::Release,
        Action::StartRecall,
        Action::ApproveEffectiveness,
    ] {
        let denial = authorize(&agent(), action).expect_err("agent must be rejected at G3");
        assert!(
            matches!(denial, Denial::AgentHighRiskRejected { .. }),
            "expected AgentHighRiskRejected for {action:?}, got {denial:?}"
        );
        assert!(
            denial.requires_security_audit(),
            "{action:?} must be security audited"
        );

        let denial =
            authorize(&source_system(), action).expect_err("system must be rejected at G3");
        assert!(
            matches!(denial, Denial::SystemNotPermitted { .. }),
            "{denial:?}"
        );

        authorize(&human(Gate::G3), action).expect("G3 human may sign");
    }
}

#[test]
fn human_below_g3_cannot_sign() {
    let denial = authorize(&human(Gate::G2), Action::Sign).expect_err("G2 human cannot sign");
    assert!(
        matches!(
            denial,
            Denial::InsufficientGate {
                required: Gate::G3,
                actual: Gate::G2
            }
        ),
        "{denial:?}"
    );
    assert!(!denial.requires_security_audit());
}

#[test]
fn source_system_actor_is_limited_to_its_allowed_source_systems() {
    authorize(&source_system(), Action::RecordSourceFact).expect("LIMS/WMS actor may ingest");
    let denial =
        authorize(&source_system(), Action::RecordSourceFact).expect("ingest allowed by action");
    assert!(denial == Gate::G2);

    let mut actor = source_system();
    actor.allowed_source_systems = vec!["LIMS".to_string()];
    assert!(qms_kernel::gate::assert_source_system_allowed(&actor, "LIMS").is_ok());
    assert!(qms_kernel::gate::assert_source_system_allowed(&actor, "ERP").is_err());
}

// ------------------------------------------------------------ state machine

#[test]
fn illegal_transitions_are_rejected() {
    let ctx = clean_context();
    let err = check_transition(
        &human(Gate::G3),
        EventState::AiDrafted,
        EventState::Closed,
        &ctx,
    )
    .expect_err("AI draft cannot jump to closed");
    assert!(matches!(err, FsmError::IllegalTransition { .. }), "{err:?}");

    let err = check_transition(&human(Gate::G3), EventState::Closed, EventState::Open, &ctx)
        .expect_err("closed is terminal for reopen without explicit path");
    assert!(matches!(err, FsmError::IllegalTransition { .. }), "{err:?}");
}

#[test]
fn draft_acceptance_requires_a_human() {
    let ctx = clean_context();
    let err = check_transition(&agent(), EventState::AiDrafted, EventState::Open, &ctx)
        .expect_err("agent cannot accept its own draft");
    assert!(matches!(err, FsmError::Gate(_)), "{err:?}");

    check_transition(
        &human(Gate::G2),
        EventState::AiDrafted,
        EventState::Open,
        &ctx,
    )
    .expect("human accepts draft");
}

#[test]
fn investigation_cannot_start_while_containment_is_pending() {
    let mut ctx = clean_context();
    ctx.pending_containment = 1;
    let err = check_transition(
        &human(Gate::G2),
        EventState::ContainmentInProgress,
        EventState::Investigation,
        &ctx,
    )
    .expect_err("pending containment blocks investigation");
    assert!(
        matches!(
            err,
            FsmError::GuardFailed {
                guard: Guard::NoPendingContainment,
                ..
            }
        ),
        "{err:?}"
    );

    ctx.pending_containment = 0;
    check_transition(
        &human(Gate::G2),
        EventState::ContainmentInProgress,
        EventState::Investigation,
        &ctx,
    )
    .expect("no pending containment allows investigation");
}

#[test]
fn closure_is_blocked_by_any_closure_blocker() {
    let mut ctx = clean_context();
    ctx.closure_blockers = vec![ClosureBlocker::MissingTest {
        code: "MICRO-01".to_string(),
    }];
    let err = check_transition(
        &human(Gate::G3),
        EventState::EffectivenessReview,
        EventState::Closed,
        &ctx,
    )
    .expect_err("missing test blocks closure");
    assert!(
        matches!(
            err,
            FsmError::GuardFailed {
                guard: Guard::ClosureReady,
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn closure_requires_g3_human_and_a_signature() {
    let mut ctx = clean_context();
    ctx.signature_present = false;
    let err = check_transition(
        &human(Gate::G3),
        EventState::EffectivenessReview,
        EventState::Closed,
        &ctx,
    )
    .expect_err("closure without signature is rejected");
    assert!(matches!(err, FsmError::GuardFailed { .. }), "{err:?}");

    ctx.signature_present = true;
    let err = check_transition(
        &agent(),
        EventState::EffectivenessReview,
        EventState::Closed,
        &ctx,
    )
    .expect_err("agent can never close");
    assert!(matches!(err, FsmError::Gate(_)), "{err:?}");

    check_transition(
        &human(Gate::G3),
        EventState::EffectivenessReview,
        EventState::Closed,
        &ctx,
    )
    .expect("G3 human closes");
}

#[test]
fn ineffective_capa_reopens_the_event_to_investigation() {
    let mut ctx = clean_context();
    ctx.capa_effective = Some(false);
    check_transition(
        &human(Gate::G3),
        EventState::EffectivenessReview,
        EventState::Investigation,
        &ctx,
    )
    .expect("ineffective CAPA reopens investigation");
}

// ------------------------------------------------------- closure assessment

#[test]
fn missing_unreviewed_expired_and_abnormal_tests_all_block_closure() {
    let as_of = Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap();
    let input = ClosureInput {
        tests: vec![
            TestRequirement {
                test_code: "MICRO-01".to_string(),
                status: InspectionStatus::Missing,
                spec_version: "SPEC-1".to_string(),
                sample_ref: None,
                reviewed_by: None,
            },
            TestRequirement {
                test_code: "MICRO-02".to_string(),
                status: InspectionStatus::Unreviewed,
                spec_version: "SPEC-1".to_string(),
                sample_ref: Some("S-1".to_string()),
                reviewed_by: None,
            },
            TestRequirement {
                test_code: "MICRO-03".to_string(),
                status: InspectionStatus::Expired,
                spec_version: "SPEC-1".to_string(),
                sample_ref: Some("S-2".to_string()),
                reviewed_by: None,
            },
            TestRequirement {
                test_code: "MICRO-04".to_string(),
                status: InspectionStatus::Abnormal,
                spec_version: "SPEC-1".to_string(),
                sample_ref: Some("S-3".to_string()),
                reviewed_by: Some(Uuid::nil()),
            },
        ],
        evidence: vec![],
        containment: vec![],
        capa: Some(CapaSummary {
            capa_id: Uuid::nil(),
            status: qms_kernel::capa::CapaState::Effective,
        }),
        effectiveness_reviewed: true,
        source_sync: vec![],
        as_of,
    };

    let assessment = assess_closure(&input);
    assert!(!assessment.is_clear());
    let codes: Vec<String> = assessment
        .blockers
        .iter()
        .map(|b| match b {
            ClosureBlocker::MissingTest { code } => format!("missing:{code}"),
            ClosureBlocker::UnreviewedTest { code } => format!("unreviewed:{code}"),
            ClosureBlocker::ExpiredTest { code } => format!("expired:{code}"),
            ClosureBlocker::AbnormalTest { code } => format!("abnormal:{code}"),
            other => format!("other:{other:?}"),
        })
        .collect();
    assert!(codes.contains(&"missing:MICRO-01".to_string()), "{codes:?}");
    assert!(
        codes.contains(&"unreviewed:MICRO-02".to_string()),
        "{codes:?}"
    );
    assert!(codes.contains(&"expired:MICRO-03".to_string()), "{codes:?}");
    assert!(
        codes.contains(&"abnormal:MICRO-04".to_string()),
        "{codes:?}"
    );
}

#[test]
fn stale_evidence_and_unverified_containment_block_closure() {
    let as_of = Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap();
    let input = ClosureInput {
        tests: vec![TestRequirement {
            test_code: "MICRO-01".to_string(),
            status: InspectionStatus::Normal,
            spec_version: "SPEC-1".to_string(),
            sample_ref: Some("S-1".to_string()),
            reviewed_by: Some(Uuid::nil()),
        }],
        evidence: vec![EvidenceFreshness {
            evidence_id: Uuid::from_u128(7),
            captured_at: as_of - chrono::Duration::days(40),
            max_age_seconds: 86_400,
            required: true,
        }],
        containment: vec![
            ContainmentSummary {
                action_id: Uuid::from_u128(1),
                state: ContainmentState::Pending,
                hold_reason: "LOT_HOLD".to_string(),
            },
            ContainmentSummary {
                action_id: Uuid::from_u128(2),
                state: ContainmentState::Failed,
                hold_reason: "SHIPMENT_BLOCK".to_string(),
            },
        ],
        capa: Some(CapaSummary {
            capa_id: Uuid::nil(),
            status: qms_kernel::capa::CapaState::Effective,
        }),
        effectiveness_reviewed: true,
        source_sync: vec![],
        as_of,
    };

    let assessment = assess_closure(&input);
    assert!(assessment
        .blockers
        .iter()
        .any(|b| matches!(b, ClosureBlocker::StaleEvidence { .. })));
    assert!(assessment
        .blockers
        .iter()
        .any(|b| matches!(b, ClosureBlocker::ContainmentPending { .. })));
    assert!(assessment
        .blockers
        .iter()
        .any(|b| matches!(b, ClosureBlocker::ContainmentFailed { .. })));
}

#[test]
fn clean_closure_input_has_no_blockers() {
    let as_of = Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap();
    let input = ClosureInput {
        tests: vec![TestRequirement {
            test_code: "MICRO-01".to_string(),
            status: InspectionStatus::Normal,
            spec_version: "SPEC-1".to_string(),
            sample_ref: Some("S-1".to_string()),
            reviewed_by: Some(Uuid::nil()),
        }],
        evidence: vec![EvidenceFreshness {
            evidence_id: Uuid::from_u128(7),
            captured_at: as_of - chrono::Duration::hours(2),
            max_age_seconds: 86_400,
            required: true,
        }],
        containment: vec![ContainmentSummary {
            action_id: Uuid::from_u128(1),
            state: ContainmentState::Verified,
            hold_reason: "LOT_HOLD".to_string(),
        }],
        capa: Some(CapaSummary {
            capa_id: Uuid::nil(),
            status: qms_kernel::capa::CapaState::Effective,
        }),
        effectiveness_reviewed: true,
        source_sync: vec![],
        as_of,
    };
    assert!(assess_closure(&input).is_clear());
}
