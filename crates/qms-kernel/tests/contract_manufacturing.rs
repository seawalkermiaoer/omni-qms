//! Final plan section 7.8: contract manufacturing keeps both parties' duties
//! separate, a statutory report is due within ten working days of a contract or
//! related change, the statutory recall responsibility can never be moved by
//! contract, and the current label duty of order 113 cannot be deferred to the
//! food label order 100.

use chrono::{DateTime, Datelike, NaiveDate, Utc};
use qms_kernel::contract_manufacturing::{
    both_parties_confirmed, is_working_day, label_duty_basis, recall_party, report_status,
    working_day_deadline, PartyRole, ReportObligation, ReportStatus,
};

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("a valid timestamp")
        .with_timezone(&Utc)
}

fn day(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("a valid date")
}

#[test]
fn ten_working_days_after_a_change_skip_the_weekend() {
    // 2026-12-01 is a Tuesday, so the tenth working day after it is Tuesday
    // 2026-12-15.
    let deadline = working_day_deadline(at("2026-12-01T09:00:00Z"), 10, &[]);
    assert_eq!(deadline, at("2026-12-15T23:59:59Z"));
}

#[test]
fn a_configured_holiday_extends_the_deadline() {
    let holidays = [day(2026, 12, 8)];
    let deadline = working_day_deadline(at("2026-12-01T09:00:00Z"), 10, &holidays);
    assert_eq!(deadline, at("2026-12-16T23:59:59Z"));
}

#[test]
fn a_deadline_never_lands_on_a_non_working_day() {
    for holidays in [vec![], vec![day(2026, 12, 8)]] {
        let deadline = working_day_deadline(at("2026-12-01T09:00:00Z"), 10, &holidays);
        let date = deadline.date_naive();
        assert!(
            is_working_day(date, &holidays),
            "{date} must be a working day"
        );
        assert!(
            date.weekday().number_from_monday() <= 5,
            "{date} is a weekend"
        );
    }
}

#[test]
fn a_report_is_overdue_only_after_the_deadline_and_never_once_reported() {
    let obligation = ReportObligation {
        party_role: PartyRole::Principal,
        regulator_ref: "县市场监管局-A".to_string(),
        change_at: at("2026-12-01T09:00:00Z"),
        due_at: at("2026-12-15T23:59:59Z"),
        reported_at: None,
        report_ref: None,
    };

    assert_eq!(
        report_status(&obligation, at("2026-12-15T23:59:59Z")),
        ReportStatus::Pending
    );
    assert_eq!(
        report_status(&obligation, at("2026-12-16T00:00:00Z")),
        ReportStatus::Overdue
    );

    let reported = ReportObligation {
        reported_at: Some(at("2026-12-16T10:00:00Z")),
        report_ref: Some("REPORT-1".to_string()),
        ..obligation
    };
    assert_eq!(
        report_status(&reported, at("2026-12-20T00:00:00Z")),
        ReportStatus::Reported
    );
}

#[test]
fn both_parties_must_confirm_and_a_repeated_role_never_counts() {
    assert!(both_parties_confirmed(&[
        (PartyRole::Principal, true),
        (PartyRole::Contractor, true)
    ]));
    assert!(!both_parties_confirmed(&[(PartyRole::Principal, true)]));
    assert!(!both_parties_confirmed(&[
        (PartyRole::Principal, true),
        (PartyRole::Contractor, false)
    ]));
    assert!(!both_parties_confirmed(&[
        (PartyRole::Principal, true),
        (PartyRole::Principal, true)
    ]));
    assert!(!both_parties_confirmed(&[]));
}

#[test]
fn a_contract_can_never_transfer_the_statutory_recall_responsibility() {
    assert_eq!(recall_party(None), PartyRole::Principal);
    assert_eq!(
        recall_party(Some(PartyRole::Contractor)),
        PartyRole::Principal
    );
    assert_eq!(
        recall_party(Some(PartyRole::Principal)),
        PartyRole::Principal
    );
}

#[test]
fn the_113_label_duty_is_in_force_now_and_cannot_wait_for_the_100_order() {
    assert_eq!(label_duty_basis(at("2026-11-30T23:59:59Z")), None);
    assert_eq!(
        label_duty_basis(at("2026-12-01T00:00:00Z")),
        Some("113号令")
    );
    // The food label order only applies from 2027-03-16; the current duty of
    // order 113 is already binding before that date.
    assert_eq!(
        label_duty_basis(at("2027-03-15T23:59:59Z")),
        Some("113号令")
    );
    assert_eq!(
        label_duty_basis(at("2027-03-16T00:00:00Z")),
        Some("113号令+100号令")
    );
}
