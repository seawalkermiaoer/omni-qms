//! Registry-driven workflows for the base objects that are not the quality
//! event chain.
//!
//! The object registry is the single source of truth for states, transitions
//! and required fields. This module turns those declarations into an
//! enforceable workflow: it decides which identity may write which object,
//! which gate a transition needs, whether a human signature is mandatory and
//! which business guards must hold.
//!
//! Final plan section 3: QMS owns quality decisions and never takes over a
//! source system's master ledger, so QMS-owned objects are written by humans
//! and source-owned objects are only ever mirrored from their source system.

use crate::gate::{authorize, Action, Actor, Denial, IdentityKind};
use crate::objects::{contract, ObjectContract, WorkflowStatus};
use crate::signature::SigningMeaning;
use serde_json::Value;

/// Who owns the master record of an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ownership {
    /// QMS owns the record and a human writes it.
    QmsOwned,
    /// The source system owns the record; QMS only mirrors it.
    SourceOwned,
}

const SOURCE_OWNED: &[&str] = &[
    "TrainingRecord",
    "ComplianceParty",
    "ProductReference",
    "LotGenealogy",
];

/// Transitions that are high-risk decisions and therefore need a G3 human
/// signature.
const HIGH_RISK_TRANSITIONS: &[(&str, &str, &str, Action)] = &[
    ("ChangeControl", "UNDER_REVIEW", "APPROVED", Action::Sign),
    ("ChangeControl", "APPROVED", "EFFECTIVE", Action::Release),
    ("ChangeControl", "EFFECTIVE", "CLOSED", Action::CloseRecord),
    ("RiskItem", "ASSESSED", "ACCEPTED", Action::Sign),
    ("RiskItem", "MITIGATED", "CLOSED", Action::CloseRecord),
    ("RiskItem", "ACCEPTED", "CLOSED", Action::CloseRecord),
    ("AuditCase", "REPORTED", "CLOSED", Action::CloseRecord),
    ("InspectionSpec", "DRAFT", "EFFECTIVE", Action::Release),
];

/// A record of another object that a guard has to look at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkedRecord {
    pub id: String,
    pub object_type: String,
    pub status: String,
    pub business_key: String,
    pub version: String,
}

/// Everything a transition guard needs.
#[derive(Clone, Debug)]
pub struct TransitionRequest<'a> {
    pub object: &'a str,
    pub from: &'a str,
    pub to: &'a str,
    pub reason: &'a str,
    pub payload: &'a Value,
    pub linked: &'a [LinkedRecord],
    pub signature_present: bool,
}

/// Why a create or a transition was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowError {
    UnknownObject {
        name: String,
    },
    ObjectWorkflowNotImplemented {
        name: String,
    },
    IllegalTransition {
        object: String,
        from: String,
        to: String,
    },
    RequiredFieldsMissing {
        object: String,
        fields: Vec<String>,
    },
    SourceBindingRequired {
        object: String,
        message: String,
    },
    GuardFailed {
        code: &'static str,
        message: String,
    },
    Gate(Denial),
}

impl WorkflowError {
    /// Stable machine readable code used by the HTTP layer.
    pub fn code(&self) -> &'static str {
        match self {
            WorkflowError::UnknownObject { .. } => "OBJECT_UNKNOWN",
            WorkflowError::ObjectWorkflowNotImplemented { .. } => "OBJECT_WORKFLOW_NOT_IMPLEMENTED",
            WorkflowError::IllegalTransition { .. } => "ILLEGAL_TRANSITION",
            WorkflowError::RequiredFieldsMissing { .. } => "REQUIRED_FIELDS_MISSING",
            WorkflowError::SourceBindingRequired { .. } => "SOURCE_BINDING_REQUIRED",
            WorkflowError::GuardFailed { code, .. } => code,
            WorkflowError::Gate(denial) => denial.code(),
        }
    }

    pub fn message(&self) -> String {
        match self {
            WorkflowError::UnknownObject { name } => format!("`{name}` is not a known base object"),
            WorkflowError::ObjectWorkflowNotImplemented { name } => {
                format!("`{name}` has no implemented workflow")
            }
            WorkflowError::IllegalTransition { object, from, to } => {
                format!("{object} cannot move from {from} to {to}")
            }
            WorkflowError::RequiredFieldsMissing { object, fields } => {
                format!("{object} is missing required fields: {}", fields.join(", "))
            }
            WorkflowError::SourceBindingRequired { object, message } => {
                format!("{object} must name its source system and record: {message}")
            }
            WorkflowError::GuardFailed { message, .. } => message.clone(),
            WorkflowError::Gate(denial) => denial.message(),
        }
    }
}

fn lookup(object: &str) -> Result<&'static ObjectContract, WorkflowError> {
    let contract = contract(object).ok_or_else(|| WorkflowError::UnknownObject {
        name: object.to_string(),
    })?;
    if contract.workflow_status != WorkflowStatus::Implemented {
        return Err(WorkflowError::ObjectWorkflowNotImplemented {
            name: object.to_string(),
        });
    }
    Ok(contract)
}

/// Who owns the master record of an object.
pub fn ownership(object: &str) -> Ownership {
    if SOURCE_OWNED.contains(&object) {
        Ownership::SourceOwned
    } else {
        Ownership::QmsOwned
    }
}

/// The action a create needs.
pub fn create_action(object: &str) -> Action {
    match ownership(object) {
        Ownership::QmsOwned => Action::WriteRecord,
        Ownership::SourceOwned => Action::RecordSourceFact,
    }
}

/// The action a transition needs.
pub fn transition_action(object: &str, from: &str, to: &str) -> Action {
    HIGH_RISK_TRANSITIONS
        .iter()
        .find(|(name, f, t, _)| *name == object && *f == from && *t == to)
        .map(|(_, _, _, action)| *action)
        .unwrap_or_else(|| create_action(object))
}

/// The signing meaning a transition requires, if it is a high-risk decision.
pub fn signing_meaning(object: &str, from: &str, to: &str) -> Option<SigningMeaning> {
    match transition_action(object, from, to) {
        Action::Sign => Some(SigningMeaning::Approval),
        Action::Release => Some(SigningMeaning::Release),
        Action::CloseRecord => Some(SigningMeaning::Close),
        _ => None,
    }
}

fn identity_guard(actor: &Actor, object: &str, action: Action) -> Result<(), WorkflowError> {
    match (ownership(object), actor.kind) {
        (Ownership::SourceOwned, IdentityKind::Human) => {
            Err(WorkflowError::Gate(Denial::HumanNotPermitted { action }))
        }
        (Ownership::QmsOwned, IdentityKind::System) => {
            Err(WorkflowError::Gate(Denial::SystemNotPermitted { action }))
        }
        _ => authorize(actor, action)
            .map(|_| ())
            .map_err(WorkflowError::Gate),
    }
}

fn text<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn guard(code: &'static str, message: impl Into<String>) -> WorkflowError {
    WorkflowError::GuardFailed {
        code,
        message: message.into(),
    }
}

/// Validates a create request against the contract and the ownership rules.
pub fn check_create(actor: &Actor, object: &str, payload: &Value) -> Result<(), WorkflowError> {
    let contract = lookup(object)?;
    let action = create_action(object);
    identity_guard(actor, object, action)?;

    let missing: Vec<String> = contract
        .required_fields
        .iter()
        .filter(|field| **field != "status")
        .filter(|field| match payload.get(*field) {
            None | Some(Value::Null) => true,
            Some(Value::String(value)) => value.trim().is_empty(),
            Some(_) => false,
        })
        .map(|field| field.to_string())
        .collect();
    if !missing.is_empty() {
        return Err(WorkflowError::RequiredFieldsMissing {
            object: object.to_string(),
            fields: missing,
        });
    }

    if ownership(object) == Ownership::SourceOwned {
        let source_system =
            text(payload, "source_system").ok_or_else(|| WorkflowError::SourceBindingRequired {
                object: object.to_string(),
                message: "`source_system` is required".to_string(),
            })?;
        if !contract.source_systems.contains(&source_system) {
            return Err(WorkflowError::SourceBindingRequired {
                object: object.to_string(),
                message: format!("`{source_system}` is not a declared source system of {object}"),
            });
        }
        if text(payload, "source_record_ref").is_none() {
            return Err(WorkflowError::SourceBindingRequired {
                object: object.to_string(),
                message: "`source_record_ref` is required".to_string(),
            });
        }
        if !actor
            .allowed_source_systems
            .iter()
            .any(|allowed| allowed == source_system)
        {
            return Err(WorkflowError::Gate(Denial::SourceSystemNotAllowed {
                actor_id: actor.id,
                source_system: source_system.to_string(),
            }));
        }
    }

    Ok(())
}

/// Validates a transition against the contract, the gate and the guards.
pub fn check_transition(
    actor: &Actor,
    request: &TransitionRequest<'_>,
) -> Result<(), WorkflowError> {
    let contract = lookup(request.object)?;
    let action = transition_action(request.object, request.from, request.to);

    if !contract.states.contains(&request.from)
        || !contract.states.contains(&request.to)
        || !contract
            .transitions
            .iter()
            .any(|(from, to)| *from == request.from && *to == request.to)
    {
        return Err(WorkflowError::IllegalTransition {
            object: request.object.to_string(),
            from: request.from.to_string(),
            to: request.to.to_string(),
        });
    }

    identity_guard(actor, request.object, action)?;

    if signing_meaning(request.object, request.from, request.to).is_some()
        && !request.signature_present
    {
        return Err(guard(
            "SIGNATURE_REQUIRED",
            format!(
                "{} {} to {} requires a human signature",
                request.object, request.from, request.to
            ),
        ));
    }

    match (request.object, request.from, request.to) {
        ("ChangeControl", "APPROVED", "EFFECTIVE") => change_effectiveness(request)?,
        ("InspectionSpec", "EFFECTIVE", "SUPERSEDED") => spec_supersede(request)?,
        ("RiskItem", "ASSESSED", "ACCEPTED") => {
            if text(request.payload, "acceptance_reason").is_none() {
                return Err(guard(
                    "RISK_ACCEPTANCE_REASON_REQUIRED",
                    "accepting a risk requires a recorded reason",
                ));
            }
        }
        ("AuditCase", "REPORTED", "CLOSED") => audit_closure(request)?,
        ("TrainingRecord", "IN_PROGRESS", "QUALIFIED") => {
            if text(request.payload, "assessment_ref").is_none() {
                return Err(guard(
                    "TRAINING_ASSESSMENT_REQUIRED",
                    "a qualification requires the assessment evidence reference",
                ));
            }
        }
        _ => {}
    }

    Ok(())
}

/// A change may only become effective once every affected position is
/// qualified, unless the change explicitly records that no training applies.
fn change_effectiveness(request: &TransitionRequest<'_>) -> Result<(), WorkflowError> {
    if request.payload.get("training_not_required") == Some(&Value::Bool(true)) {
        if text(request.payload, "training_not_required_reason").is_none() {
            return Err(guard(
                "TRAINING_JUSTIFICATION_REQUIRED",
                "declaring that no training is affected requires a recorded reason",
            ));
        }
        return Ok(());
    }

    let training: Vec<&LinkedRecord> = request
        .linked
        .iter()
        .filter(|record| record.object_type == "TrainingRecord")
        .collect();
    if training.is_empty() {
        return Err(guard(
            "TRAINING_INCOMPLETE",
            "no training record is linked, so the change cannot be marked effective",
        ));
    }

    let unqualified: Vec<&str> = training
        .iter()
        .filter(|record| record.status != "QUALIFIED")
        .map(|record| record.business_key.as_str())
        .collect();
    if !unqualified.is_empty() {
        return Err(guard(
            "TRAINING_INCOMPLETE",
            format!("training is not complete for: {}", unqualified.join(", ")),
        ));
    }

    Ok(())
}

/// A specification version may only be superseded by an effective successor of
/// the same specification, so the applicable history stays intact.
fn spec_supersede(request: &TransitionRequest<'_>) -> Result<(), WorkflowError> {
    let successor_id = text(request.payload, "superseded_by").ok_or_else(|| {
        guard(
            "SPEC_SUCCESSOR_REQUIRED",
            "superseding a specification requires the successor record",
        )
    })?;

    let spec_no = text(request.payload, "spec_no");
    let current_version = text(request.payload, "version");

    let invalid = |reason: &str| {
        guard(
            "SPEC_SUCCESSOR_INVALID",
            format!("the successor specification is not usable: {reason}"),
        )
    };

    let successor = request
        .linked
        .iter()
        .find(|record| record.object_type == "InspectionSpec" && record.id == successor_id)
        .ok_or_else(|| invalid("it does not exist in this tenant"))?;

    if successor.status != "EFFECTIVE" {
        return Err(invalid("it is not effective"));
    }
    if Some(successor.business_key.as_str()) != spec_no {
        return Err(invalid("it belongs to another specification"));
    }
    if Some(successor.version.as_str()) == current_version {
        return Err(invalid("it is not a new version"));
    }

    Ok(())
}

/// An audit case may only close once every finding is closed.
fn audit_closure(request: &TransitionRequest<'_>) -> Result<(), WorkflowError> {
    let findings = match request.payload.get("findings") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err(guard("AUDIT_FINDINGS_OPEN", "`findings` must be an array")),
    };

    let open: Vec<&str> = findings
        .iter()
        .filter(|finding| finding.get("status").and_then(Value::as_str) != Some("CLOSED"))
        .map(|finding| {
            finding
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("<unnamed>")
        })
        .collect();
    if !open.is_empty() {
        return Err(guard(
            "AUDIT_FINDINGS_OPEN",
            format!("findings are still open: {}", open.join(", ")),
        ));
    }

    Ok(())
}
