//! Final plan section 3 item 9: what a control command must carry.
//!
//! A command that asks a source system to hold stock, stop a line or freeze a
//! lot is only safe when it carries a unique id, names the target it acts on
//! together with the version of that target the decision was taken against, the
//! authorization basis it was issued under and a deadline. It is written back
//! through the source system's business API; a channel that would touch the
//! source database directly is refused, because the platform never owns the
//! source master data.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// The kinds of authorization a command may be issued under.
pub const AUTHORIZATION_KINDS: [&str; 4] =
    ["G3_SIGNATURE", "POLICY", "DELEGATION", "HUMAN_DECISION"];

/// Why a command was issued, and under whose authority.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizationBasis {
    /// One of [`AUTHORIZATION_KINDS`].
    pub kind: String,
    /// The signature, policy, delegation or decision record the command rests on.
    pub reference: String,
}

impl AuthorizationBasis {
    pub fn new(kind: impl Into<String>, reference: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            reference: reference.into(),
        }
    }
}

/// A control command as it is issued and written back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlCommand {
    pub command_id: String,
    pub target_source_system: String,
    pub target_ref: String,
    /// The version of the target the decision was taken against. A source that
    /// has moved on must refuse the command instead of acting on a stale target.
    pub target_version: String,
    pub authorization: AuthorizationBasis,
    pub deadline_at: DateTime<Utc>,
}

/// Why a command may not be issued, delivered or acknowledged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandError {
    EmptyCommandId,
    DuplicateCommandId {
        command_id: String,
    },
    MissingTarget,
    MissingTargetVersion,
    MissingAuthorizationBasis,
    UnknownAuthorizationKind {
        kind: String,
    },
    DeadlineInPast {
        deadline_at: DateTime<Utc>,
        now: DateTime<Utc>,
    },
    Expired {
        deadline_at: DateTime<Utc>,
        now: DateTime<Utc>,
    },
    TargetVersionMismatch {
        expected: String,
        actual: String,
    },
    DirectSourceDatabaseWrite {
        channel: String,
    },
}

impl CommandError {
    pub fn code(&self) -> &'static str {
        match self {
            CommandError::EmptyCommandId => "COMMAND_ID_REQUIRED",
            CommandError::DuplicateCommandId { .. } => "COMMAND_ID_NOT_UNIQUE",
            CommandError::MissingTarget => "COMMAND_TARGET_REQUIRED",
            CommandError::MissingTargetVersion => "COMMAND_TARGET_VERSION_REQUIRED",
            CommandError::MissingAuthorizationBasis => "COMMAND_AUTHORIZATION_BASIS_REQUIRED",
            CommandError::UnknownAuthorizationKind { .. } => "COMMAND_AUTHORIZATION_KIND_UNKNOWN",
            CommandError::DeadlineInPast { .. } => "COMMAND_DEADLINE_IN_PAST",
            CommandError::Expired { .. } => "COMMAND_EXPIRED",
            CommandError::TargetVersionMismatch { .. } => "COMMAND_TARGET_VERSION_MISMATCH",
            CommandError::DirectSourceDatabaseWrite { .. } => {
                "COMMAND_SOURCE_DATABASE_WRITE_REFUSED"
            }
        }
    }

    pub fn message(&self) -> String {
        match self {
            CommandError::EmptyCommandId => "a control command must carry a unique id".to_string(),
            CommandError::DuplicateCommandId { command_id } => {
                format!("command id {command_id} was already issued")
            }
            CommandError::MissingTarget => {
                "a control command must name the target system and the target it acts on"
                    .to_string()
            }
            CommandError::MissingTargetVersion => {
                "a control command must carry the version of the target it was decided against"
                    .to_string()
            }
            CommandError::MissingAuthorizationBasis => {
                "a control command must record the authorization basis it was issued under"
                    .to_string()
            }
            CommandError::UnknownAuthorizationKind { kind } => {
                format!("authorization kind {kind} is not one the platform knows")
            }
            CommandError::DeadlineInPast { deadline_at, now } => format!(
                "the deadline {deadline_at} is already past at {now}; a command may not be issued expired"
            ),
            CommandError::Expired { deadline_at, now } => {
                format!("the command passed its deadline {deadline_at} at {now} and may no longer be delivered")
            }
            CommandError::TargetVersionMismatch { expected, actual } => format!(
                "the target is at version {actual} but the command was decided against version {expected}"
            ),
            CommandError::DirectSourceDatabaseWrite { channel } => format!(
                "{channel} is not a source business API; the platform never writes to a source database"
            ),
        }
    }
}

fn blank(value: &str) -> bool {
    value.trim().is_empty()
}

/// Checks a command at the moment it is issued.
pub fn validate_command(
    command: &ControlCommand,
    issued_command_ids: &[String],
    now: DateTime<Utc>,
) -> Result<(), CommandError> {
    if blank(&command.command_id) {
        return Err(CommandError::EmptyCommandId);
    }
    if issued_command_ids
        .iter()
        .any(|issued| issued == &command.command_id)
    {
        return Err(CommandError::DuplicateCommandId {
            command_id: command.command_id.clone(),
        });
    }
    if blank(&command.target_source_system) || blank(&command.target_ref) {
        return Err(CommandError::MissingTarget);
    }
    if blank(&command.target_version) {
        return Err(CommandError::MissingTargetVersion);
    }
    if blank(&command.authorization.kind) || blank(&command.authorization.reference) {
        return Err(CommandError::MissingAuthorizationBasis);
    }
    if !AUTHORIZATION_KINDS.contains(&command.authorization.kind.as_str()) {
        return Err(CommandError::UnknownAuthorizationKind {
            kind: command.authorization.kind.clone(),
        });
    }
    if command.deadline_at <= now {
        return Err(CommandError::DeadlineInPast {
            deadline_at: command.deadline_at,
            now,
        });
    }
    Ok(())
}

/// Checks a command at the moment it would be delivered to the source system.
pub fn assert_deliverable(
    command: &ControlCommand,
    now: DateTime<Utc>,
) -> Result<(), CommandError> {
    deadline_allows_delivery(command.deadline_at, now)
}

/// Whether a command whose deadline is persisted may still be delivered.
pub fn deadline_allows_delivery(
    deadline_at: DateTime<Utc>,
    now: DateTime<Utc>,
) -> Result<(), CommandError> {
    if now > deadline_at {
        return Err(CommandError::Expired { deadline_at, now });
    }
    Ok(())
}

/// Checks a receipt against the version precondition the command carries.
pub fn check_target_version(
    command: &ControlCommand,
    actual_version: &str,
) -> Result<(), CommandError> {
    assert_target_version(&command.target_version, actual_version)
}

/// Checks a receipt against a version precondition that was persisted earlier.
pub fn assert_target_version(expected: &str, actual_version: &str) -> Result<(), CommandError> {
    if blank(actual_version) || actual_version.trim() != expected.trim() {
        return Err(CommandError::TargetVersionMismatch {
            expected: expected.to_string(),
            actual: actual_version.trim().to_string(),
        });
    }
    Ok(())
}

/// Channels that would write to a source master database instead of calling its
/// business API.
const SOURCE_DATABASE_SCHEMES: [&str; 12] = [
    "postgres",
    "postgresql",
    "mysql",
    "mariadb",
    "mssql",
    "sqlserver",
    "oracle",
    "mongodb",
    "redis",
    "jdbc",
    "odbc",
    "file",
];

/// A command may only be written back through an HTTP business API.
pub fn assert_business_api_channel(channel: &str) -> Result<(), CommandError> {
    let trimmed = channel.trim();
    let scheme = trimmed
        .split_once("://")
        .map(|(scheme, _)| scheme.to_ascii_lowercase())
        .unwrap_or_default();
    if scheme.is_empty() || SOURCE_DATABASE_SCHEMES.contains(&scheme.as_str()) {
        return Err(CommandError::DirectSourceDatabaseWrite {
            channel: trimmed.to_string(),
        });
    }
    if scheme != "http" && scheme != "https" {
        return Err(CommandError::DirectSourceDatabaseWrite {
            channel: trimmed.to_string(),
        });
    }
    Ok(())
}
