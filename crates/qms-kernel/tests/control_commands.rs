//! Kernel tests: what a control command must carry.
//!
//! Final plan section 3 item 9: a control command needs a unique id, its target
//! and the version precondition it was decided against, the authorization basis
//! it was issued under and a deadline; it is written back through the source
//! system's business API and never by touching the source database.

use chrono::{Duration, TimeZone, Utc};
use qms_kernel::command::{
    assert_business_api_channel, assert_deliverable, check_target_version, validate_command,
    AuthorizationBasis, CommandError, ControlCommand,
};
use qms_kernel::outbox::{record_attempt, DeliveryError, DeliveryOutcome, DeliveryState};

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 6, 9, 0, 0).unwrap()
}

fn command() -> ControlCommand {
    ControlCommand {
        command_id: "CMD-2026-0001".to_string(),
        target_source_system: "WMS".to_string(),
        target_ref: "LOT-2026-0001".to_string(),
        target_version: "7".to_string(),
        authorization: AuthorizationBasis::new("G3_SIGNATURE", "SIG-2026-0042"),
        deadline_at: now() + Duration::hours(4),
    }
}

#[test]
fn a_complete_command_is_accepted() {
    validate_command(&command(), &[], now()).expect("a complete command is valid");
}

#[test]
fn a_command_id_must_be_present_and_unique() {
    let mut blank = command();
    blank.command_id = "   ".to_string();
    assert!(matches!(
        validate_command(&blank, &[], now()),
        Err(CommandError::EmptyCommandId)
    ));

    let issued = vec!["CMD-2026-0001".to_string()];
    assert!(matches!(
        validate_command(&command(), &issued, now()),
        Err(CommandError::DuplicateCommandId { .. })
    ));
}

#[test]
fn a_command_must_name_its_target_and_the_version_it_was_decided_against() {
    let mut no_system = command();
    no_system.target_source_system = " ".to_string();
    assert!(matches!(
        validate_command(&no_system, &[], now()),
        Err(CommandError::MissingTarget)
    ));

    let mut no_ref = command();
    no_ref.target_ref = String::new();
    assert!(matches!(
        validate_command(&no_ref, &[], now()),
        Err(CommandError::MissingTarget)
    ));

    let mut no_version = command();
    no_version.target_version = String::new();
    assert!(matches!(
        validate_command(&no_version, &[], now()),
        Err(CommandError::MissingTargetVersion)
    ));
}

#[test]
fn a_command_must_record_the_authorization_basis_it_was_issued_under() {
    let mut no_reference = command();
    no_reference.authorization.reference = "  ".to_string();
    assert!(matches!(
        validate_command(&no_reference, &[], now()),
        Err(CommandError::MissingAuthorizationBasis)
    ));

    let mut unknown_kind = command();
    unknown_kind.authorization.kind = "BECAUSE_I_SAID_SO".to_string();
    assert!(matches!(
        validate_command(&unknown_kind, &[], now()),
        Err(CommandError::UnknownAuthorizationKind { .. })
    ));
}

#[test]
fn a_command_may_not_be_issued_already_expired() {
    let mut expired = command();
    expired.deadline_at = now() - Duration::minutes(1);
    assert!(matches!(
        validate_command(&expired, &[], now()),
        Err(CommandError::DeadlineInPast { .. })
    ));
}

#[test]
fn an_expired_command_is_never_delivered() {
    let command = command();
    assert!(assert_deliverable(&command, now()).is_ok());
    assert!(assert_deliverable(&command, command.deadline_at).is_ok());

    let late = command.deadline_at + Duration::seconds(1);
    let error = assert_deliverable(&command, late).expect_err("an expired command is refused");
    assert!(matches!(error, CommandError::Expired { .. }), "{error:?}");
    assert_eq!(error.code(), "COMMAND_EXPIRED");
}

#[test]
fn a_receipt_for_a_target_that_moved_on_is_refused() {
    let command = command();
    check_target_version(&command, "7").expect("the version the command was decided against");

    let error = check_target_version(&command, "8").expect_err("a moved target is refused");
    assert!(
        matches!(
            error,
            CommandError::TargetVersionMismatch {
                ref expected,
                ref actual
            } if expected == "7" && actual == "8"
        ),
        "{error:?}"
    );

    let error = check_target_version(&command, "  ").expect_err("a receipt must state the version");
    assert!(matches!(error, CommandError::TargetVersionMismatch { .. }));
}

#[test]
fn only_a_source_business_api_may_be_written_back_to() {
    assert_business_api_channel("http://127.0.0.1:9001/api/v1/commands")
        .expect("an http business API is allowed");
    assert_business_api_channel("https://wms.example.test/api/v1/commands")
        .expect("an https business API is allowed");

    for channel in [
        "postgres://wms@127.0.0.1:5432/wms",
        "postgresql://wms@127.0.0.1:5432/wms",
        "mysql://wms@127.0.0.1:3306/wms",
        "mssql://wms@127.0.0.1:1433/wms",
        "mongodb://127.0.0.1:27017/wms",
        "jdbc:postgresql://127.0.0.1:5432/wms",
        "file:///var/lib/wms/stock.db",
        "not-a-url",
    ] {
        let error = assert_business_api_channel(channel)
            .expect_err("a source database is never written to");
        assert!(
            matches!(error, CommandError::DirectSourceDatabaseWrite { .. }),
            "{channel}: {error:?}"
        );
        assert_eq!(error.code(), "COMMAND_SOURCE_DATABASE_WRITE_REFUSED");
    }
}

#[test]
fn an_expired_delivery_is_terminal_and_never_retried() {
    let decision = record_attempt(DeliveryState::Pending, 0, 5, DeliveryOutcome::Expired)
        .expect("the expiry is recorded");
    assert_eq!(decision.state, DeliveryState::Expired);
    assert_eq!(decision.attempts, 1);

    let again = record_attempt(
        decision.state,
        decision.attempts,
        5,
        DeliveryOutcome::Failed,
    );
    assert!(matches!(again, Err(DeliveryError::Expired)), "{again:?}");

    let delivered = record_attempt(
        decision.state,
        decision.attempts,
        5,
        DeliveryOutcome::Delivered,
    );
    assert!(
        matches!(delivered, Err(DeliveryError::Expired)),
        "{delivered:?}"
    );
}

#[test]
fn the_persisted_names_of_the_new_states_round_trip() {
    assert_eq!(DeliveryState::Expired.as_str(), "EXPIRED");
    assert_eq!(
        DeliveryState::parse("EXPIRED"),
        Some(DeliveryState::Expired)
    );
    assert_eq!(DeliveryOutcome::Expired.as_str(), "EXPIRED");
    assert_eq!(
        DeliveryOutcome::parse("EXPIRED"),
        Some(DeliveryOutcome::Expired)
    );
}
