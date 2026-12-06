//! Final plan section 3 item 11 and section 6: a source system may only be
//! promised to block shipments when it intercepts a concurrent shipment
//! atomically. Where it does not, the platform may never state that shipments
//! were blocked automatically; a named remediation or a named on-site fallback
//! has to stand behind the hold instead.

use std::fmt;

use chrono::{DateTime, Utc};

/// What a source system can do when a hold races with a shipment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterceptionCapability {
    /// A hold and a shipment cannot both win; the promise may be made.
    Atomic,
    /// A shipment may still leave while a hold is in flight.
    NotAtomic,
    /// Nobody has established what the source system does.
    Unknown,
}

impl InterceptionCapability {
    pub fn as_str(self) -> &'static str {
        match self {
            InterceptionCapability::Atomic => "ATOMIC",
            InterceptionCapability::NotAtomic => "NOT_ATOMIC",
            InterceptionCapability::Unknown => "UNKNOWN",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ATOMIC" => Some(InterceptionCapability::Atomic),
            "NOT_ATOMIC" => Some(InterceptionCapability::NotAtomic),
            "UNKNOWN" => Some(InterceptionCapability::Unknown),
            _ => None,
        }
    }
}

/// The on-site fallback that stands behind a hold when the source system
/// cannot intercept a concurrent shipment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OnsiteFallback {
    pub owner_name: String,
    pub instruction: String,
}

/// What a tenant has established about one source system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceInterception {
    pub source_system: String,
    pub capability: InterceptionCapability,
    /// The freeze-against-shipment race test that proves an atomic capability.
    pub concurrency_test_ref: Option<String>,
    /// The rectification that has to happen before the promise may be made.
    pub remediation: Option<String>,
    pub onsite_fallback: Option<OnsiteFallback>,
    pub established_at: Option<DateTime<Utc>>,
}

impl SourceInterception {
    pub fn new(source_system: impl Into<String>, capability: InterceptionCapability) -> Self {
        Self {
            source_system: source_system.into(),
            capability,
            concurrency_test_ref: None,
            remediation: None,
            onsite_fallback: None,
            established_at: None,
        }
    }

    pub fn with_concurrency_test(mut self, reference: impl Into<String>) -> Self {
        self.concurrency_test_ref = Some(reference.into());
        self
    }

    pub fn with_remediation(mut self, remediation: impl Into<String>) -> Self {
        self.remediation = Some(remediation.into());
        self
    }

    pub fn with_onsite_fallback(
        mut self,
        owner_name: impl Into<String>,
        instruction: impl Into<String>,
    ) -> Self {
        self.onsite_fallback = Some(OnsiteFallback {
            owner_name: owner_name.into(),
            instruction: instruction.into(),
        });
        self
    }
}

/// Why an entry may not be registered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InterceptionError {
    SourceSystemRequired,
    CapabilityInvalid(String),
    FallbackOwnerRequired,
    FallbackInstructionRequired,
}

impl InterceptionError {
    pub fn code(&self) -> &'static str {
        match self {
            InterceptionError::SourceSystemRequired => "INTERCEPTION_SOURCE_SYSTEM_REQUIRED",
            InterceptionError::CapabilityInvalid(_) => "INTERCEPTION_CAPABILITY_INVALID",
            InterceptionError::FallbackOwnerRequired => "INTERCEPTION_FALLBACK_OWNER_REQUIRED",
            InterceptionError::FallbackInstructionRequired => {
                "INTERCEPTION_FALLBACK_INSTRUCTION_REQUIRED"
            }
        }
    }

    pub fn message(&self) -> String {
        match self {
            InterceptionError::SourceSystemRequired => {
                "an interception entry has to name the source system".to_string()
            }
            InterceptionError::CapabilityInvalid(value) => {
                format!("`{value}` is not an interception capability (ATOMIC, NOT_ATOMIC, UNKNOWN)")
            }
            InterceptionError::FallbackOwnerRequired => {
                "an on-site fallback has to name the person who performs it".to_string()
            }
            InterceptionError::FallbackInstructionRequired => {
                "an on-site fallback has to state what the person on site has to do".to_string()
            }
        }
    }
}

impl fmt::Display for InterceptionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for InterceptionError {}

/// Why a shipment block may not be promised for a source system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InterceptionBlocker {
    CapabilityUndeclared { source_system: String },
    CapabilityUnknown { source_system: String },
    NotAtomic { source_system: String },
    ConcurrencyTestMissing { source_system: String },
    FallbackMissing { source_system: String },
}

impl InterceptionBlocker {
    pub fn code(&self) -> &'static str {
        match self {
            InterceptionBlocker::CapabilityUndeclared { .. } => {
                "INTERCEPTION_CAPABILITY_UNDECLARED"
            }
            InterceptionBlocker::CapabilityUnknown { .. } => "INTERCEPTION_CAPABILITY_UNKNOWN",
            InterceptionBlocker::NotAtomic { .. } => "INTERCEPTION_NOT_ATOMIC",
            InterceptionBlocker::ConcurrencyTestMissing { .. } => {
                "INTERCEPTION_CONCURRENCY_TEST_MISSING"
            }
            InterceptionBlocker::FallbackMissing { .. } => "INTERCEPTION_FALLBACK_MISSING",
        }
    }

    pub fn message(&self) -> String {
        match self {
            InterceptionBlocker::CapabilityUndeclared { source_system } => format!(
                "nothing has been established about how {source_system} behaves when a hold \
                 races with a shipment"
            ),
            InterceptionBlocker::CapabilityUnknown { source_system } => format!(
                "it has not been established whether {source_system} intercepts a concurrent \
                 shipment atomically"
            ),
            InterceptionBlocker::NotAtomic { source_system } => format!(
                "{source_system} does not intercept a concurrent shipment atomically, so the \
                 platform may not promise that shipments are blocked"
            ),
            InterceptionBlocker::ConcurrencyTestMissing { source_system } => format!(
                "an atomic capability for {source_system} is claimed without the freeze against \
                 shipment race test that proves it"
            ),
            InterceptionBlocker::FallbackMissing { source_system } => format!(
                "{source_system} may not be promised to block shipments and neither a \
                 rectification nor a named on-site fallback stands behind the hold"
            ),
        }
    }
}

/// Whether a shipment block may be promised for a source system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InterceptionAssessment {
    pub source_system: String,
    pub may_promise_blocked: bool,
    pub blockers: Vec<InterceptionBlocker>,
}

fn blank(value: &str) -> bool {
    value.trim().is_empty()
}

/// Checks an entry at the moment it is registered.
pub fn validate_interception(entry: &SourceInterception) -> Result<(), InterceptionError> {
    if blank(&entry.source_system) {
        return Err(InterceptionError::SourceSystemRequired);
    }
    if let Some(fallback) = &entry.onsite_fallback {
        if blank(&fallback.owner_name) {
            return Err(InterceptionError::FallbackOwnerRequired);
        }
        if blank(&fallback.instruction) {
            return Err(InterceptionError::FallbackInstructionRequired);
        }
    }
    Ok(())
}

/// Decides whether the platform may promise that shipments are blocked.
///
/// An absent entry is an undeclared capability, never an atomic one: the
/// promise is refused until somebody establishes what the source system does.
pub fn assess_interception(
    source_system: &str,
    entry: Option<&SourceInterception>,
) -> InterceptionAssessment {
    let mut blockers = Vec::new();

    let Some(entry) = entry else {
        blockers.push(InterceptionBlocker::CapabilityUndeclared {
            source_system: source_system.to_string(),
        });
        return InterceptionAssessment {
            source_system: source_system.to_string(),
            may_promise_blocked: false,
            blockers,
        };
    };

    match entry.capability {
        InterceptionCapability::Atomic => {
            let tested = entry
                .concurrency_test_ref
                .as_deref()
                .is_some_and(|reference| !blank(reference));
            if !tested {
                blockers.push(InterceptionBlocker::ConcurrencyTestMissing {
                    source_system: source_system.to_string(),
                });
            }
        }
        InterceptionCapability::Unknown => {
            blockers.push(InterceptionBlocker::CapabilityUnknown {
                source_system: source_system.to_string(),
            });
        }
        InterceptionCapability::NotAtomic => {
            blockers.push(InterceptionBlocker::NotAtomic {
                source_system: source_system.to_string(),
            });
            let remediated = entry
                .remediation
                .as_deref()
                .is_some_and(|remediation| !blank(remediation));
            if !remediated && entry.onsite_fallback.is_none() {
                blockers.push(InterceptionBlocker::FallbackMissing {
                    source_system: source_system.to_string(),
                });
            }
        }
    }

    InterceptionAssessment {
        source_system: source_system.to_string(),
        may_promise_blocked: blockers.is_empty(),
        blockers,
    }
}
