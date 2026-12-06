//! Final plan section 7.8: contract manufacturing.
//!
//! The two parties keep separate duties and separate records, a statutory report
//! to each party's own county regulator is due within ten working days of a
//! contract or related change, the statutory recall responsibility can never be
//! moved by contract, and the label duty of order 113 is already binding and may
//! not be deferred to the food label order 100.

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};

/// The two sides of a contract manufacturing agreement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PartyRole {
    /// 委托方: the party that places the order and carries the recall duty.
    Principal,
    /// 受托方: the party that manufactures and performs the release inspection.
    Contractor,
}

impl PartyRole {
    pub fn as_str(self) -> &'static str {
        match self {
            PartyRole::Principal => "PRINCIPAL",
            PartyRole::Contractor => "CONTRACTOR",
        }
    }

    pub fn parse(value: &str) -> Option<PartyRole> {
        match value {
            "PRINCIPAL" => Some(PartyRole::Principal),
            "CONTRACTOR" => Some(PartyRole::Contractor),
            _ => None,
        }
    }
}

/// Monday to Friday, unless the tenant configured the date as a holiday.
pub fn is_working_day(date: NaiveDate, holidays: &[NaiveDate]) -> bool {
    date.weekday().number_from_monday() <= 5 && !holidays.contains(&date)
}

/// The end of the tenth working day after a change.
///
/// The regulator's own timezone and holiday calendar must be confirmed per
/// site; a tenant may pass its holidays in, and an unconfirmed calendar is a
/// reason to escalate rather than to shorten the deadline.
pub fn working_day_deadline(
    start: DateTime<Utc>,
    working_days: i64,
    holidays: &[NaiveDate],
) -> DateTime<Utc> {
    let mut counted = 0i64;
    let mut date = start.date_naive();
    for _ in 0..4000 {
        if counted >= working_days {
            break;
        }
        date += Duration::days(1);
        if is_working_day(date, holidays) {
            counted += 1;
        }
    }
    let end_of_day = NaiveTime::from_hms_opt(23, 59, 59).expect("a valid time of day");
    Utc.from_utc_datetime(&date.and_time(end_of_day))
}

/// Where a statutory report obligation stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReportStatus {
    Pending,
    Reported,
    Overdue,
}

impl ReportStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ReportStatus::Pending => "PENDING",
            ReportStatus::Reported => "REPORTED",
            ReportStatus::Overdue => "OVERDUE",
        }
    }
}

/// One party's obligation to report a contract or related change to its own
/// county regulator.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportObligation {
    pub party_role: PartyRole,
    pub regulator_ref: String,
    pub change_at: DateTime<Utc>,
    pub due_at: DateTime<Utc>,
    pub reported_at: Option<DateTime<Utc>>,
    pub report_ref: Option<String>,
}

/// A report that was filed is never overdue, however late it was filed.
pub fn report_status(obligation: &ReportObligation, now: DateTime<Utc>) -> ReportStatus {
    if obligation.reported_at.is_some() {
        ReportStatus::Reported
    } else if now > obligation.due_at {
        ReportStatus::Overdue
    } else {
        ReportStatus::Pending
    }
}

/// An agreement only counts as confirmed when both parties confirmed in their
/// own role; a repeated role never stands in for the other party.
pub fn both_parties_confirmed(confirmations: &[(PartyRole, bool)]) -> bool {
    let principal = confirmations
        .iter()
        .any(|(role, confirmed)| *role == PartyRole::Principal && *confirmed);
    let contractor = confirmations
        .iter()
        .any(|(role, confirmed)| *role == PartyRole::Contractor && *confirmed);
    principal && contractor
}

/// The statutory recall responsibility always stays with the principal party.
///
/// A contract clause may record who cooperates, but it can never move the
/// statutory duty, so the claim is deliberately ignored here.
pub fn recall_party(_contractual_claim: Option<PartyRole>) -> PartyRole {
    PartyRole::Principal
}

/// Which label duty applies at a point in time.
///
/// Order 113 has been in force since 2026-12-01 and the food label order 100
/// only applies from 2027-03-16, so the current duty can never be deferred to
/// the later order.
pub fn label_duty_basis(at: DateTime<Utc>) -> Option<&'static str> {
    let duty_113 = Utc
        .with_ymd_and_hms(2026, 12, 1, 0, 0, 0)
        .single()
        .expect("a valid timestamp");
    let duty_100 = Utc
        .with_ymd_and_hms(2027, 3, 16, 0, 0, 0)
        .single()
        .expect("a valid timestamp");

    if at >= duty_100 {
        Some("113号令+100号令")
    } else if at >= duty_113 {
        Some("113号令")
    } else {
        None
    }
}
