//! Identity kinds, the G0..G3 gate model and deterministic authorization.
//!
//! Final plan section 5:
//!   * G0 authorized read.
//!   * G1 an Agent may only create AI_DRAFTED records.
//!   * G2 only preauthorized deterministic bounded actions; an LLM may never
//!     stop equipment and may never claim that a hold succeeded.
//!   * G3 high-risk signing / approval is human only. Agent signing or closing
//!     is always rejected and must be security audited.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Identity kinds recognised by the platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum IdentityKind {
    Human,
    Agent,
    System,
}

impl IdentityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            IdentityKind::Human => "HUMAN",
            IdentityKind::Agent => "AGENT",
            IdentityKind::System => "SYSTEM",
        }
    }
}

/// The four authorization gates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Gate {
    G0,
    G1,
    G2,
    G3,
}

impl Gate {
    pub fn as_str(self) -> &'static str {
        match self {
            Gate::G0 => "G0",
            Gate::G1 => "G1",
            Gate::G2 => "G2",
            Gate::G3 => "G3",
        }
    }

    pub fn parse(value: &str) -> Option<Gate> {
        match value {
            "G0" => Some(Gate::G0),
            "G1" => Some(Gate::G1),
            "G2" => Some(Gate::G2),
            "G3" => Some(Gate::G3),
            _ => None,
        }
    }
}

/// Every action the platform can authorize.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Action {
    Read,
    CreateAiDraft,
    WriteRecord,
    IssueContainmentCommand,
    RecordSourceFact,
    AcknowledgeCommand,
    ApproveEffectiveness,
    Sign,
    CloseRecord,
    Release,
    StartRecall,
    ConfigureRetention,
    ApproveDisposal,
    SubmitRegulatoryReport,
    ManagePartyBinding,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Read => "READ",
            Action::CreateAiDraft => "CREATE_AI_DRAFT",
            Action::WriteRecord => "WRITE_RECORD",
            Action::IssueContainmentCommand => "ISSUE_CONTAINMENT_COMMAND",
            Action::RecordSourceFact => "RECORD_SOURCE_FACT",
            Action::AcknowledgeCommand => "ACKNOWLEDGE_COMMAND",
            Action::ApproveEffectiveness => "APPROVE_EFFECTIVENESS",
            Action::Sign => "SIGN",
            Action::CloseRecord => "CLOSE_RECORD",
            Action::Release => "RELEASE",
            Action::StartRecall => "START_RECALL",
            Action::ConfigureRetention => "CONFIGURE_RETENTION",
            Action::ApproveDisposal => "APPROVE_DISPOSAL",
            Action::SubmitRegulatoryReport => "SUBMIT_REGULATORY_REPORT",
            Action::ManagePartyBinding => "MANAGE_PARTY_BINDING",
        }
    }
}

/// A server-side actor. Never derived from caller-controlled headers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Actor {
    pub id: Uuid,
    pub tenant_id: Uuid,
    pub kind: IdentityKind,
    pub display_name: String,
    pub roles: Vec<String>,
    pub max_gate: Gate,
    pub allowed_source_systems: Vec<String>,
}

/// A bounded, preauthorized deterministic action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preauthorization {
    pub object_type: String,
    pub action: Action,
    pub max_quantity: Option<i64>,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    pub site_scope: Vec<String>,
}

/// A concrete bounded request to be checked against a [`Preauthorization`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundedRequest {
    pub object_type: String,
    pub action: Action,
    pub quantity: Option<i64>,
    pub site_id: String,
    pub requested_at: chrono::DateTime<chrono::Utc>,
}

/// An Act-As delegation: a server-side grant from a human principal to an NHI
/// agent. It is a reference to a stored grant, never an identity assertion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delegation {
    pub id: Uuid,
    pub delegator: Actor,
    pub delegate_actor_id: Uuid,
    pub actions: Vec<Action>,
    pub object_types: Vec<String>,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    pub revoked: bool,
}

/// Why an action was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Denial {
    Unauthenticated,
    ActorInactive,
    InsufficientGate {
        required: Gate,
        actual: Gate,
    },
    AgentNotPermitted {
        action: Action,
    },
    AgentHighRiskRejected {
        action: Action,
        required: Gate,
    },
    SystemNotPermitted {
        action: Action,
    },
    HumanNotPermitted {
        action: Action,
    },
    SourceSystemNotAllowed {
        actor_id: Uuid,
        source_system: String,
    },
    PreauthorizationMismatch {
        reason: String,
    },
    QuantityOutOfBounds {
        requested: i64,
        maximum: i64,
    },
    SiteOutOfScope {
        site_id: String,
    },
    PreauthorizationExpired,
    DelegationDelegateMismatch,
    DelegationTenantMismatch,
    DelegationExpired,
    DelegationRevoked,
    DelegationPrincipalNotHuman,
    DelegationScopeMismatch {
        action: Action,
    },
    DelegationObjectOutOfScope {
        object_type: String,
    },
}

impl Denial {
    /// High-risk agent rejections and every delegation refusal must always be
    /// security audited.
    pub fn requires_security_audit(&self) -> bool {
        matches!(
            self,
            Denial::AgentHighRiskRejected { .. }
                | Denial::DelegationDelegateMismatch
                | Denial::DelegationTenantMismatch
                | Denial::DelegationExpired
                | Denial::DelegationRevoked
                | Denial::DelegationPrincipalNotHuman
                | Denial::DelegationScopeMismatch { .. }
                | Denial::DelegationObjectOutOfScope { .. }
        )
    }

    /// Stable machine readable code used by the HTTP layer.
    pub fn code(&self) -> &'static str {
        match self {
            Denial::Unauthenticated => "UNAUTHENTICATED",
            Denial::ActorInactive => "ACTOR_INACTIVE",
            Denial::InsufficientGate { .. } => "INSUFFICIENT_GATE",
            Denial::AgentNotPermitted { .. } => "AGENT_NOT_PERMITTED",
            Denial::AgentHighRiskRejected { .. } => "AGENT_G3_REJECTED",
            Denial::SystemNotPermitted { .. } => "SYSTEM_NOT_PERMITTED",
            Denial::HumanNotPermitted { .. } => "HUMAN_NOT_PERMITTED",
            Denial::SourceSystemNotAllowed { .. } => "SOURCE_SYSTEM_NOT_ALLOWED",
            Denial::PreauthorizationMismatch { .. } => "PREAUTHORIZATION_MISMATCH",
            Denial::QuantityOutOfBounds { .. } => "PREAUTHORIZATION_QUANTITY_OUT_OF_BOUNDS",
            Denial::SiteOutOfScope { .. } => "PREAUTHORIZATION_SITE_OUT_OF_SCOPE",
            Denial::PreauthorizationExpired => "PREAUTHORIZATION_EXPIRED",
            Denial::DelegationDelegateMismatch => "DELEGATION_DELEGATE_MISMATCH",
            Denial::DelegationTenantMismatch => "DELEGATION_TENANT_MISMATCH",
            Denial::DelegationExpired => "DELEGATION_EXPIRED",
            Denial::DelegationRevoked => "DELEGATION_REVOKED",
            Denial::DelegationPrincipalNotHuman => "DELEGATION_PRINCIPAL_NOT_HUMAN",
            Denial::DelegationScopeMismatch { .. } => "DELEGATION_SCOPE_MISMATCH",
            Denial::DelegationObjectOutOfScope { .. } => "DELEGATION_OBJECT_OUT_OF_SCOPE",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Denial::Unauthenticated => "authentication is required".to_string(),
            Denial::ActorInactive => "actor is not active".to_string(),
            Denial::InsufficientGate { required, actual } => format!(
                "action requires gate {} but the actor only holds {}",
                required.as_str(),
                actual.as_str()
            ),
            Denial::AgentNotPermitted { action } => {
                format!("an agent identity may never perform {}", action.as_str())
            }
            Denial::AgentHighRiskRejected { action, required } => format!(
                "an agent identity may never perform the high-risk action {} (gate {})",
                action.as_str(),
                required.as_str()
            ),
            Denial::SystemNotPermitted { action } => {
                format!(
                    "a source-system identity may never perform {}",
                    action.as_str()
                )
            }
            Denial::HumanNotPermitted { action } => {
                format!("a human identity may never perform {}", action.as_str())
            }
            Denial::SourceSystemNotAllowed {
                actor_id,
                source_system,
            } => {
                format!("actor {actor_id} is not allowed to act for source system {source_system}")
            }
            Denial::PreauthorizationMismatch { reason } => {
                format!("preauthorization does not match the request: {reason}")
            }
            Denial::QuantityOutOfBounds { requested, maximum } => {
                format!(
                    "requested quantity {requested} exceeds the preauthorized maximum {maximum}"
                )
            }
            Denial::SiteOutOfScope { site_id } => {
                format!("site {site_id} is outside the preauthorized scope")
            }
            Denial::PreauthorizationExpired => "the preauthorization has expired".to_string(),
            Denial::DelegationDelegateMismatch => {
                "the delegation is not granted to this actor".to_string()
            }
            Denial::DelegationTenantMismatch => {
                "the delegation belongs to another tenant".to_string()
            }
            Denial::DelegationExpired => "the delegation has expired".to_string(),
            Denial::DelegationRevoked => "the delegation has been revoked".to_string(),
            Denial::DelegationPrincipalNotHuman => {
                "only a human principal may grant a delegation".to_string()
            }
            Denial::DelegationScopeMismatch { action } => format!(
                "the delegation does not cover the action {}",
                action.as_str()
            ),
            Denial::DelegationObjectOutOfScope { object_type } => {
                format!("the delegation does not cover the object type {object_type}")
            }
        }
    }
}

fn require(actor: &Actor, gate: Gate) -> Result<Gate, Denial> {
    if actor.max_gate >= gate {
        Ok(gate)
    } else {
        Err(Denial::InsufficientGate {
            required: gate,
            actual: actor.max_gate,
        })
    }
}

/// The gate an action requires, independent of the identity kind.
pub fn required_gate(action: Action) -> Gate {
    match action {
        Action::Read => Gate::G0,
        Action::CreateAiDraft => Gate::G1,
        Action::WriteRecord
        | Action::RecordSourceFact
        | Action::IssueContainmentCommand
        | Action::AcknowledgeCommand => Gate::G2,
        Action::ApproveEffectiveness
        | Action::Sign
        | Action::CloseRecord
        | Action::Release
        | Action::StartRecall
        | Action::ConfigureRetention
        | Action::ApproveDisposal
        | Action::SubmitRegulatoryReport
        | Action::ManagePartyBinding => Gate::G3,
    }
}

/// Deterministic authorization for a single action.
pub fn authorize(actor: &Actor, action: Action) -> Result<Gate, Denial> {
    match action {
        Action::Read => Ok(Gate::G0),
        Action::CreateAiDraft => match actor.kind {
            IdentityKind::Agent => require(actor, Gate::G1),
            IdentityKind::System => Err(Denial::SystemNotPermitted { action }),
            IdentityKind::Human => Err(Denial::HumanNotPermitted { action }),
        },
        Action::WriteRecord | Action::RecordSourceFact | Action::AcknowledgeCommand => {
            match actor.kind {
                IdentityKind::Agent => Err(Denial::AgentNotPermitted { action }),
                IdentityKind::Human | IdentityKind::System => require(actor, Gate::G2),
            }
        }
        Action::IssueContainmentCommand => match actor.kind {
            IdentityKind::Agent => Err(Denial::AgentNotPermitted { action }),
            IdentityKind::System => Err(Denial::SystemNotPermitted { action }),
            IdentityKind::Human => require(actor, Gate::G2),
        },
        Action::ApproveEffectiveness
        | Action::Sign
        | Action::CloseRecord
        | Action::Release
        | Action::StartRecall
        | Action::ConfigureRetention
        | Action::ApproveDisposal
        | Action::SubmitRegulatoryReport
        | Action::ManagePartyBinding => match actor.kind {
            IdentityKind::Agent => Err(Denial::AgentHighRiskRejected {
                action,
                required: Gate::G3,
            }),
            IdentityKind::System => Err(Denial::SystemNotPermitted { action }),
            IdentityKind::Human => require(actor, Gate::G3),
        },
    }
}

/// Whether an action may ever be exercised through an Act-As delegation.
///
/// Only bounded G2 record writing is delegable. G3 signing, closing, release,
/// recall and effectiveness approval stay human only; protective actions and
/// source-system facts are carried by deterministic rules and source systems,
/// never by an agent acting for a human.
pub fn delegable(action: Action) -> bool {
    matches!(action, Action::WriteRecord)
}

/// Deterministic authorization that additionally honours an Act-As delegation.
///
/// A delegation may only extend an agent to a delegable action; every other
/// case falls back to the plain gate so that the existing denial codes are
/// preserved. The delegation itself is never trusted: delegate, tenant,
/// principal kind, revocation, expiry, action scope, object scope and the
/// delegator's own gate are all re-checked here.
pub fn authorize_delegated(
    actor: &Actor,
    action: Action,
    object_type: Option<&str>,
    delegation: Option<&Delegation>,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Gate, Denial> {
    let Some(delegation) = delegation else {
        return authorize(actor, action);
    };
    if actor.kind != IdentityKind::Agent || !delegable(action) {
        return authorize(actor, action);
    }

    if delegation.delegate_actor_id != actor.id {
        return Err(Denial::DelegationDelegateMismatch);
    }
    if delegation.delegator.tenant_id != actor.tenant_id {
        return Err(Denial::DelegationTenantMismatch);
    }
    if delegation.delegator.kind != IdentityKind::Human {
        return Err(Denial::DelegationPrincipalNotHuman);
    }
    if delegation.revoked {
        return Err(Denial::DelegationRevoked);
    }
    if now > delegation.expires_at {
        return Err(Denial::DelegationExpired);
    }
    if !delegation.actions.contains(&action) {
        return Err(Denial::DelegationScopeMismatch { action });
    }
    match object_type {
        Some(object_type) if delegation.object_types.iter().any(|t| t == object_type) => {}
        Some(object_type) => {
            return Err(Denial::DelegationObjectOutOfScope {
                object_type: object_type.to_string(),
            })
        }
        None => {
            return Err(Denial::DelegationObjectOutOfScope {
                object_type: "<unspecified>".to_string(),
            })
        }
    }

    let gate = require(&delegation.delegator, required_gate(action))?;
    Ok(gate)
}

/// Authorization for a bounded deterministic action.
///
/// The identity rules are applied first: an agent is rejected even when a
/// preauthorization happens to name the action.
pub fn authorize_bounded(
    actor: &Actor,
    preauthorization: &Preauthorization,
    request: &BoundedRequest,
) -> Result<Gate, Denial> {
    let gate = authorize(actor, request.action)?;

    if preauthorization.object_type != request.object_type {
        return Err(Denial::PreauthorizationMismatch {
            reason: format!(
                "object type {} is not preauthorized (expected {})",
                request.object_type, preauthorization.object_type
            ),
        });
    }
    if preauthorization.action != request.action {
        return Err(Denial::PreauthorizationMismatch {
            reason: format!(
                "action {} is not preauthorized (expected {})",
                request.action.as_str(),
                preauthorization.action.as_str()
            ),
        });
    }
    if let Some(maximum) = preauthorization.max_quantity {
        match request.quantity {
            Some(requested) if requested <= maximum => {}
            Some(requested) => return Err(Denial::QuantityOutOfBounds { requested, maximum }),
            None => {
                return Err(Denial::PreauthorizationMismatch {
                    reason: "a bounded quantity is required".to_string(),
                })
            }
        }
    }
    if !preauthorization
        .site_scope
        .iter()
        .any(|site| site == &request.site_id)
    {
        return Err(Denial::SiteOutOfScope {
            site_id: request.site_id.clone(),
        });
    }
    if request.requested_at > preauthorization.expires_at {
        return Err(Denial::PreauthorizationExpired);
    }

    Ok(gate)
}

/// A source-system actor may only act for the source systems it is bound to.
pub fn assert_source_system_allowed(actor: &Actor, source_system: &str) -> Result<(), Denial> {
    if actor
        .allowed_source_systems
        .iter()
        .any(|allowed| allowed == source_system)
    {
        Ok(())
    } else {
        Err(Denial::SourceSystemNotAllowed {
            actor_id: actor.id,
            source_system: source_system.to_string(),
        })
    }
}
