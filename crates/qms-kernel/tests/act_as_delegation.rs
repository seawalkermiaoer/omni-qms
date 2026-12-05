//! Kernel tests: Act-As delegation.
//!
//! Final plan section 4, permission contract: the contract must fix HUMAN /
//! AGENT / SYSTEM identities, NHI agent identity, Act-As delegation, tenant and
//! site scope and the G0-G3 gates. A delegation is a server-side grant from a
//! human principal to an NHI agent; it may extend a bounded G2 action and may
//! never unlock G3 signing, protective actions or source-system facts.

use chrono::{Duration, Utc};
use qms_kernel::gate::{
    authorize, authorize_delegated, delegable, Action, Actor, Delegation, Denial, Gate,
    IdentityKind,
};
use uuid::Uuid;

const TENANT: Uuid = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);
const OTHER_TENANT: Uuid = Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222);
const HUMAN_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0001);
const AGENT_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0002);
const OTHER_AGENT_ID: Uuid = Uuid::from_u128(0xaaaa_0000_0000_0000_0000_0000_0000_0009);

fn human() -> Actor {
    Actor {
        id: HUMAN_ID,
        tenant_id: TENANT,
        kind: IdentityKind::Human,
        display_name: "QA Reviewer".to_string(),
        roles: vec!["QA".to_string()],
        max_gate: Gate::G3,
        allowed_source_systems: vec![],
    }
}

fn agent() -> Actor {
    Actor {
        id: AGENT_ID,
        tenant_id: TENANT,
        kind: IdentityKind::Agent,
        display_name: "NHI drafting agent".to_string(),
        roles: vec![],
        max_gate: Gate::G1,
        allowed_source_systems: vec![],
    }
}

fn delegation() -> Delegation {
    Delegation {
        id: Uuid::from_u128(0xcccc_0000_0000_0000_0000_0000_0000_0001),
        delegator: human(),
        delegate_actor_id: AGENT_ID,
        actions: vec![Action::WriteRecord],
        object_types: vec!["QUALITY_EVENT".to_string()],
        expires_at: Utc::now() + Duration::hours(1),
        revoked: false,
    }
}

#[test]
fn only_bounded_g2_record_writing_is_delegable() {
    assert!(delegable(Action::WriteRecord));
    for action in [
        Action::Read,
        Action::CreateAiDraft,
        Action::RecordSourceFact,
        Action::IssueContainmentCommand,
        Action::AcknowledgeCommand,
        Action::ApproveEffectiveness,
        Action::Sign,
        Action::CloseRecord,
        Action::Release,
        Action::StartRecall,
    ] {
        assert!(
            !delegable(action),
            "{} must never be delegable",
            action.as_str()
        );
    }
}

#[test]
fn an_agent_without_a_delegation_is_still_refused() {
    let now = Utc::now();
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            None,
            now
        ),
        Err(Denial::AgentNotPermitted {
            action: Action::WriteRecord
        })
    );
    // The plain gate is unchanged.
    assert_eq!(
        authorize(&agent(), Action::WriteRecord),
        Err(Denial::AgentNotPermitted {
            action: Action::WriteRecord
        })
    );
}

#[test]
fn an_active_delegation_extends_the_agent_to_the_delegated_action() {
    let now = Utc::now();
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            Some(&delegation()),
            now
        ),
        Ok(Gate::G2)
    );
}

#[test]
fn a_delegation_never_unlocks_g3_or_protective_actions() {
    let now = Utc::now();
    let mut wide = delegation();
    wide.actions = vec![
        Action::WriteRecord,
        Action::Sign,
        Action::CloseRecord,
        Action::StartRecall,
        Action::IssueContainmentCommand,
        Action::RecordSourceFact,
    ];

    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::Sign,
            Some("QUALITY_EVENT"),
            Some(&wide),
            now
        ),
        Err(Denial::AgentHighRiskRejected {
            action: Action::Sign,
            required: Gate::G3
        })
    );
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::IssueContainmentCommand,
            Some("CONTAINMENT_ACTION"),
            Some(&wide),
            now
        ),
        Err(Denial::AgentNotPermitted {
            action: Action::IssueContainmentCommand
        })
    );
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::RecordSourceFact,
            Some("SOURCE_RECORD"),
            Some(&wide),
            now
        ),
        Err(Denial::AgentNotPermitted {
            action: Action::RecordSourceFact
        })
    );
}

#[test]
fn a_delegation_is_bound_to_its_delegate_tenant_scope_and_expiry() {
    let now = Utc::now();

    let mut other_delegate = delegation();
    other_delegate.delegate_actor_id = OTHER_AGENT_ID;
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            Some(&other_delegate),
            now
        ),
        Err(Denial::DelegationDelegateMismatch)
    );

    let mut foreign = delegation();
    foreign.delegator.tenant_id = OTHER_TENANT;
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            Some(&foreign),
            now
        ),
        Err(Denial::DelegationTenantMismatch)
    );

    let mut expired = delegation();
    expired.expires_at = now - Duration::minutes(1);
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            Some(&expired),
            now
        ),
        Err(Denial::DelegationExpired)
    );

    let mut revoked = delegation();
    revoked.revoked = true;
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            Some(&revoked),
            now
        ),
        Err(Denial::DelegationRevoked)
    );
}

#[test]
fn a_delegation_is_limited_to_its_actions_and_object_types() {
    let now = Utc::now();

    let mut narrow = delegation();
    narrow.actions = vec![Action::Read];
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            Some(&narrow),
            now
        ),
        Err(Denial::DelegationScopeMismatch {
            action: Action::WriteRecord
        })
    );

    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("CAPA"),
            Some(&delegation()),
            now
        ),
        Err(Denial::DelegationObjectOutOfScope {
            object_type: "CAPA".to_string()
        })
    );
}

#[test]
fn a_delegation_cannot_exceed_the_delegator_gate_or_come_from_a_non_human() {
    let now = Utc::now();

    let mut weak = delegation();
    weak.delegator.max_gate = Gate::G1;
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            Some(&weak),
            now
        ),
        Err(Denial::InsufficientGate {
            required: Gate::G2,
            actual: Gate::G1
        })
    );

    let mut machine = delegation();
    machine.delegator.kind = IdentityKind::Agent;
    assert_eq!(
        authorize_delegated(
            &agent(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            Some(&machine),
            now
        ),
        Err(Denial::DelegationPrincipalNotHuman)
    );
}

#[test]
fn a_human_identity_is_never_affected_by_a_delegation() {
    let now = Utc::now();
    assert_eq!(
        authorize_delegated(
            &human(),
            Action::WriteRecord,
            Some("QUALITY_EVENT"),
            Some(&delegation()),
            now
        ),
        Ok(Gate::G2)
    );
}

#[test]
fn every_delegation_denial_is_security_auditable() {
    for denial in [
        Denial::DelegationDelegateMismatch,
        Denial::DelegationTenantMismatch,
        Denial::DelegationExpired,
        Denial::DelegationRevoked,
        Denial::DelegationPrincipalNotHuman,
        Denial::DelegationScopeMismatch {
            action: Action::WriteRecord,
        },
        Denial::DelegationObjectOutOfScope {
            object_type: "CAPA".to_string(),
        },
    ] {
        assert!(
            denial.requires_security_audit(),
            "{} must be security audited",
            denial.code()
        );
    }
}
