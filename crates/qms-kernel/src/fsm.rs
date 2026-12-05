//! The QualityEvent state machine and its guards.

use crate::closure::ClosureBlocker;
use crate::gate::{authorize, Action, Actor, Denial};
use serde::{Deserialize, Serialize};

/// QualityEvent lifecycle states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EventState {
    AiDrafted,
    Open,
    ContainmentInProgress,
    Investigation,
    CapaInProgress,
    EffectivenessReview,
    Closed,
    Cancelled,
}

impl EventState {
    pub fn as_str(self) -> &'static str {
        match self {
            EventState::AiDrafted => "AI_DRAFTED",
            EventState::Open => "OPEN",
            EventState::ContainmentInProgress => "CONTAINMENT_IN_PROGRESS",
            EventState::Investigation => "INVESTIGATION",
            EventState::CapaInProgress => "CAPA_IN_PROGRESS",
            EventState::EffectivenessReview => "EFFECTIVENESS_REVIEW",
            EventState::Closed => "CLOSED",
            EventState::Cancelled => "CANCELLED",
        }
    }

    pub fn parse(value: &str) -> Option<EventState> {
        match value {
            "AI_DRAFTED" => Some(EventState::AiDrafted),
            "OPEN" => Some(EventState::Open),
            "CONTAINMENT_IN_PROGRESS" => Some(EventState::ContainmentInProgress),
            "INVESTIGATION" => Some(EventState::Investigation),
            "CAPA_IN_PROGRESS" => Some(EventState::CapaInProgress),
            "EFFECTIVENESS_REVIEW" => Some(EventState::EffectivenessReview),
            "CLOSED" => Some(EventState::Closed),
            "CANCELLED" => Some(EventState::Cancelled),
            _ => None,
        }
    }
}

/// Guards that must hold before a transition is allowed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Guard {
    None,
    NoPendingContainment,
    CapaEffectivenessRecorded,
    ClosureReady,
    DraftAcceptance,
}

/// Everything the state machine needs to evaluate its guards.
#[derive(Clone, Debug, Default)]
pub struct TransitionContext {
    pub pending_containment: i64,
    pub acknowledged_containment: i64,
    pub verified_containment: i64,
    pub failed_containment: i64,
    pub has_capa: bool,
    pub capa_effective: Option<bool>,
    pub effectiveness_reviewed: bool,
    pub closure_blockers: Vec<ClosureBlocker>,
    pub signature_present: bool,
}

/// Why a transition was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FsmError {
    IllegalTransition { from: EventState, to: EventState },
    GuardFailed { guard: Guard, reason: String },
    Gate(Denial),
}

impl FsmError {
    pub fn message(&self) -> String {
        match self {
            FsmError::IllegalTransition { from, to } => {
                format!("{} cannot move to {}", from.as_str(), to.as_str())
            }
            FsmError::GuardFailed { guard, reason } => format!("guard {guard:?} failed: {reason}"),
            FsmError::Gate(denial) => denial.message(),
        }
    }
}

struct Rule {
    from: EventState,
    to: EventState,
    guard: Guard,
    action: Action,
}

const RULES: &[Rule] = &[
    Rule {
        from: EventState::AiDrafted,
        to: EventState::Open,
        guard: Guard::DraftAcceptance,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::AiDrafted,
        to: EventState::Cancelled,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::Open,
        to: EventState::ContainmentInProgress,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::Open,
        to: EventState::Investigation,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::Open,
        to: EventState::Cancelled,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::ContainmentInProgress,
        to: EventState::Investigation,
        guard: Guard::NoPendingContainment,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::ContainmentInProgress,
        to: EventState::Cancelled,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::Investigation,
        to: EventState::CapaInProgress,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::Investigation,
        to: EventState::Cancelled,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::CapaInProgress,
        to: EventState::EffectivenessReview,
        guard: Guard::CapaEffectivenessRecorded,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::CapaInProgress,
        to: EventState::Investigation,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::EffectivenessReview,
        to: EventState::Closed,
        guard: Guard::ClosureReady,
        action: Action::CloseRecord,
    },
    Rule {
        from: EventState::EffectivenessReview,
        to: EventState::Investigation,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
    Rule {
        from: EventState::EffectivenessReview,
        to: EventState::Cancelled,
        guard: Guard::None,
        action: Action::WriteRecord,
    },
];

fn find_rule(from: EventState, to: EventState) -> Option<&'static Rule> {
    RULES.iter().find(|rule| rule.from == from && rule.to == to)
}

/// Evaluates a transition. Gate authorization is checked first so that an
/// agent can never reach a high-risk transition even when every guard would
/// otherwise be satisfied.
pub fn check_transition(
    actor: &Actor,
    from: EventState,
    to: EventState,
    context: &TransitionContext,
) -> Result<(), FsmError> {
    let rule = find_rule(from, to).ok_or(FsmError::IllegalTransition { from, to })?;

    authorize(actor, rule.action).map_err(FsmError::Gate)?;

    // Reopening from the effectiveness review is only meaningful when the CAPA
    // was actually found ineffective.
    if from == EventState::EffectivenessReview
        && to == EventState::Investigation
        && context.capa_effective != Some(false)
    {
        return Err(FsmError::IllegalTransition { from, to });
    }

    match rule.guard {
        Guard::None | Guard::DraftAcceptance => Ok(()),
        Guard::NoPendingContainment => {
            if context.pending_containment > 0 {
                return Err(FsmError::GuardFailed {
                    guard: Guard::NoPendingContainment,
                    reason: format!(
                        "{} containment action(s) are still pending",
                        context.pending_containment
                    ),
                });
            }
            Ok(())
        }
        Guard::CapaEffectivenessRecorded => {
            if !context.has_capa {
                return Err(FsmError::GuardFailed {
                    guard: Guard::CapaEffectivenessRecorded,
                    reason: "no CAPA is linked to this event".to_string(),
                });
            }
            if context.capa_effective.is_none() {
                return Err(FsmError::GuardFailed {
                    guard: Guard::CapaEffectivenessRecorded,
                    reason: "the CAPA effectiveness review has not been recorded".to_string(),
                });
            }
            Ok(())
        }
        Guard::ClosureReady => {
            if !context.closure_blockers.is_empty() {
                return Err(FsmError::GuardFailed {
                    guard: Guard::ClosureReady,
                    reason: format!(
                        "closure is blocked by {}",
                        context
                            .closure_blockers
                            .iter()
                            .map(|blocker| blocker.code())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                });
            }
            if !context.signature_present {
                return Err(FsmError::GuardFailed {
                    guard: Guard::ClosureReady,
                    reason: "closure requires a human signature".to_string(),
                });
            }
            if !context.has_capa || context.capa_effective != Some(true) {
                return Err(FsmError::GuardFailed {
                    guard: Guard::ClosureReady,
                    reason: "closure requires an effective CAPA".to_string(),
                });
            }
            if !context.effectiveness_reviewed {
                return Err(FsmError::GuardFailed {
                    guard: Guard::ClosureReady,
                    reason: "closure requires a recorded effectiveness review".to_string(),
                });
            }
            Ok(())
        }
    }
}
