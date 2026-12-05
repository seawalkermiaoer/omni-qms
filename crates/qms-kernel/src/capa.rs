//! CAPA plan validation and effectiveness review.
//!
//! Final plan sections 6 and 7: a CAPA requires criteria, an observation
//! window, evidence and an independent reviewer. An ineffective result reopens.

use crate::evidence::EvidenceRef;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// CAPA lifecycle states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum CapaState {
    Open,
    InProgress,
    EffectivenessReview,
    Effective,
    Ineffective,
    Reopened,
    Closed,
}

impl CapaState {
    pub fn as_str(self) -> &'static str {
        match self {
            CapaState::Open => "OPEN",
            CapaState::InProgress => "IN_PROGRESS",
            CapaState::EffectivenessReview => "EFFECTIVENESS_REVIEW",
            CapaState::Effective => "EFFECTIVE",
            CapaState::Ineffective => "INEFFECTIVE",
            CapaState::Reopened => "REOPENED",
            CapaState::Closed => "CLOSED",
        }
    }

    pub fn parse(value: &str) -> Option<CapaState> {
        match value {
            "OPEN" => Some(CapaState::Open),
            "IN_PROGRESS" => Some(CapaState::InProgress),
            "EFFECTIVENESS_REVIEW" => Some(CapaState::EffectivenessReview),
            "EFFECTIVE" => Some(CapaState::Effective),
            "INEFFECTIVE" => Some(CapaState::Ineffective),
            "REOPENED" => Some(CapaState::Reopened),
            "CLOSED" => Some(CapaState::Closed),
            _ => None,
        }
    }

    /// States from which an effectiveness review may be recorded.
    pub fn is_reviewable(self) -> bool {
        matches!(self, CapaState::InProgress | CapaState::EffectivenessReview)
    }
}

/// A CAPA plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapaPlan {
    pub root_cause: String,
    pub root_cause_evidence: Vec<EvidenceRef>,
    pub criteria: String,
    pub metric: String,
    pub observation_window_start: DateTime<Utc>,
    pub observation_window_end: DateTime<Utc>,
    pub owner_actor_id: Uuid,
    pub reviewer_actor_id: Uuid,
    pub due_date: DateTime<Utc>,
}

/// Why a CAPA plan or effectiveness review was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CapaError {
    MissingCriteria,
    MissingMetric,
    MissingRootCause,
    MissingEvidence,
    MissingReviewer,
    InvalidObservationWindow {
        start: DateTime<Utc>,
        end: DateTime<Utc>,
    },
    ReviewerEqualsOwner,
    ReviewBeforeWindowEnd {
        reviewed_at: DateTime<Utc>,
        window_end: DateTime<Utc>,
    },
    MissingEffectivenessEvidence,
    NotInReviewableState {
        state: CapaState,
    },
    InvalidTransition {
        from: CapaState,
        to: CapaState,
    },
}

impl CapaError {
    pub fn code(&self) -> &'static str {
        match self {
            CapaError::MissingCriteria
            | CapaError::MissingMetric
            | CapaError::MissingRootCause
            | CapaError::MissingEvidence
            | CapaError::MissingReviewer
            | CapaError::InvalidObservationWindow { .. }
            | CapaError::ReviewerEqualsOwner => "CAPA_PLAN_INVALID",
            CapaError::ReviewBeforeWindowEnd { .. }
            | CapaError::MissingEffectivenessEvidence
            | CapaError::NotInReviewableState { .. } => "CAPA_EFFECTIVENESS_INVALID",
            CapaError::InvalidTransition { .. } => "CAPA_INVALID_TRANSITION",
        }
    }

    pub fn message(&self) -> String {
        match self {
            CapaError::MissingCriteria => {
                "the CAPA must state its effectiveness criteria".to_string()
            }
            CapaError::MissingMetric => "the CAPA must state its effectiveness metric".to_string(),
            CapaError::MissingRootCause => "the CAPA must state a root cause".to_string(),
            CapaError::MissingEvidence => {
                "the CAPA must reference at least one root cause evidence".to_string()
            }
            CapaError::MissingReviewer => "the CAPA must name an independent reviewer".to_string(),
            CapaError::InvalidObservationWindow { start, end } => {
                format!("observation window {start} .. {end} is not ordered")
            }
            CapaError::ReviewerEqualsOwner => {
                "the CAPA reviewer must be independent of the owner".to_string()
            }
            CapaError::ReviewBeforeWindowEnd {
                reviewed_at,
                window_end,
            } => format!(
                "effectiveness may not be reviewed at {reviewed_at} before the observation window \
ends at {window_end}"
            ),
            CapaError::MissingEffectivenessEvidence => {
                "the effectiveness review must reference evidence".to_string()
            }
            CapaError::NotInReviewableState { state } => {
                format!(
                    "a CAPA in state {} cannot record effectiveness",
                    state.as_str()
                )
            }
            CapaError::InvalidTransition { from, to } => {
                format!("CAPA cannot move from {} to {}", from.as_str(), to.as_str())
            }
        }
    }
}

/// The outcome an independent reviewer records.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EffectivenessOutcome {
    Effective,
    Ineffective,
}

impl EffectivenessOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            EffectivenessOutcome::Effective => "EFFECTIVE",
            EffectivenessOutcome::Ineffective => "INEFFECTIVE",
        }
    }

    pub fn parse(value: &str) -> Option<EffectivenessOutcome> {
        match value {
            "EFFECTIVE" => Some(EffectivenessOutcome::Effective),
            "INEFFECTIVE" => Some(EffectivenessOutcome::Ineffective),
            _ => None,
        }
    }
}

/// An effectiveness review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectivenessInput {
    pub outcome: EffectivenessOutcome,
    pub evidence: Vec<EvidenceRef>,
    pub reviewer_actor_id: Uuid,
    pub reviewed_at: DateTime<Utc>,
    pub metric_result: String,
}

/// The result of applying an effectiveness review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectivenessResult {
    pub resulting_state: CapaState,
    pub reopen: bool,
    pub escalate: bool,
}

/// Validates a CAPA plan.
pub fn validate_plan(plan: &CapaPlan) -> Result<(), CapaError> {
    if plan.criteria.trim().is_empty() {
        return Err(CapaError::MissingCriteria);
    }
    if plan.metric.trim().is_empty() {
        return Err(CapaError::MissingMetric);
    }
    if plan.root_cause.trim().is_empty() {
        return Err(CapaError::MissingRootCause);
    }
    if plan.root_cause_evidence.is_empty() {
        return Err(CapaError::MissingEvidence);
    }
    if plan.reviewer_actor_id.is_nil() {
        return Err(CapaError::MissingReviewer);
    }
    if plan.observation_window_end <= plan.observation_window_start {
        return Err(CapaError::InvalidObservationWindow {
            start: plan.observation_window_start,
            end: plan.observation_window_end,
        });
    }
    if plan.reviewer_actor_id == plan.owner_actor_id {
        return Err(CapaError::ReviewerEqualsOwner);
    }
    Ok(())
}

/// Applies an effectiveness review.
pub fn apply_effectiveness(
    state: CapaState,
    plan: &CapaPlan,
    input: &EffectivenessInput,
) -> Result<EffectivenessResult, CapaError> {
    if !state.is_reviewable() {
        return Err(CapaError::NotInReviewableState { state });
    }
    if input.evidence.is_empty() {
        return Err(CapaError::MissingEffectivenessEvidence);
    }
    if input.reviewed_at < plan.observation_window_end {
        return Err(CapaError::ReviewBeforeWindowEnd {
            reviewed_at: input.reviewed_at,
            window_end: plan.observation_window_end,
        });
    }

    match input.outcome {
        EffectivenessOutcome::Effective => Ok(EffectivenessResult {
            resulting_state: CapaState::Effective,
            reopen: false,
            escalate: false,
        }),
        EffectivenessOutcome::Ineffective => Ok(EffectivenessResult {
            resulting_state: CapaState::Reopened,
            reopen: true,
            escalate: true,
        }),
    }
}

/// Only an effective CAPA may be closed.
pub fn can_close(state: CapaState) -> Result<(), CapaError> {
    if state == CapaState::Effective {
        Ok(())
    } else {
        Err(CapaError::InvalidTransition {
            from: state,
            to: CapaState::Closed,
        })
    }
}
