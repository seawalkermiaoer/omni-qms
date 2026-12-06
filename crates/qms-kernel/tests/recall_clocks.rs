use chrono::{DateTime, TimeZone, Utc};
use qms_kernel::recall_clocks::{
    assess, may_claim_no_public_notice, RecallLevel, StatutoryMilestones, SUMMARY_REPORT_DAYS,
};

fn at(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .expect("timestamp")
        .with_timezone(&Utc)
}

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap()
}

fn clear() -> StatutoryMilestones {
    StatutoryMilestones {
        risk_known_at: Some(at("2026-12-01T00:00:00Z")),
        started_at: Some(at("2026-12-01T06:00:00Z")),
        plan_reported_at: Some(at("2026-12-01T12:00:00Z")),
        completed_at: Some(at("2026-12-03T00:00:00Z")),
        summary_reported_at: Some(at("2026-12-04T00:00:00Z")),
        last_progress_report_at: Some(at("2026-12-04T00:00:00Z")),
        progress_report_exempt: false,
        extension_regulator_ref: None,
        extension_until: None,
        sold_to_consumers: Some(false),
        notification_sufficient: Some(true),
        notification_failed_at: None,
    }
}

#[test]
fn every_level_has_its_own_statutory_windows() {
    assert_eq!(RecallLevel::Level1.start_hours(), 24);
    assert_eq!(RecallLevel::Level2.start_hours(), 36);
    assert_eq!(RecallLevel::Level3.start_hours(), 48);
    assert_eq!(RecallLevel::Level1.completion_days(), 10);
    assert_eq!(RecallLevel::Level2.completion_days(), 20);
    assert_eq!(RecallLevel::Level3.completion_days(), 30);
    assert_eq!(RecallLevel::Level1.progress_report_days(), 1);
    assert_eq!(RecallLevel::Level2.progress_report_days(), 5);
    assert_eq!(RecallLevel::Level3.progress_report_days(), 10);
    assert_eq!(SUMMARY_REPORT_DAYS, 5);
    assert_eq!(RecallLevel::parse("LEVEL_2"), Some(RecallLevel::Level2));
    assert_eq!(RecallLevel::parse("LEVEL_9"), None);
}

#[test]
fn a_recall_that_met_every_deadline_reports_no_overdue_finding() {
    let assessment = assess(RecallLevel::Level2, &clear(), now());
    assert!(!assessment.is_overdue(), "{:?}", assessment.codes());
    assert!(!assessment.public_notice_required);
}

#[test]
fn starting_late_is_overdue_for_the_level_window() {
    let mut milestones = clear();
    milestones.risk_known_at = Some(at("2026-12-01T00:00:00Z"));
    milestones.started_at = Some(at("2026-12-02T12:00:00Z"));
    let assessment = assess(RecallLevel::Level1, &milestones, now());
    assert!(assessment.has("START_OVERDUE"));
    assert!(assessment.is_overdue());
}

#[test]
fn an_unstarted_recall_is_only_a_reminder_inside_the_window() {
    let mut milestones = clear();
    milestones.started_at = None;
    milestones.risk_known_at = Some(at("2026-12-05T06:00:00Z"));
    let assessment = assess(RecallLevel::Level1, &milestones, now());
    assert!(assessment.has("START_PENDING"));
    assert!(!assessment.has("START_OVERDUE"));
}

#[test]
fn completing_after_the_deadline_is_overdue() {
    let mut milestones = clear();
    milestones.plan_reported_at = Some(at("2026-11-01T00:00:00Z"));
    milestones.completed_at = Some(at("2026-12-03T00:00:00Z"));
    let assessment = assess(RecallLevel::Level1, &milestones, now());
    assert!(assessment.has("COMPLETION_OVERDUE"));
}

#[test]
fn an_extension_only_counts_with_the_regulator_approval_on_record() {
    let mut milestones = clear();
    milestones.plan_reported_at = Some(at("2026-11-01T00:00:00Z"));
    milestones.completed_at = Some(at("2026-12-03T00:00:00Z"));
    milestones.extension_until = Some(at("2026-12-31T00:00:00Z"));

    let unapproved = assess(RecallLevel::Level1, &milestones, now());
    assert!(unapproved.has("EXTENSION_NOT_APPROVED"));
    assert!(unapproved.has("COMPLETION_OVERDUE"));

    milestones.extension_regulator_ref = Some("REG-2026-0001".to_string());
    let approved = assess(RecallLevel::Level1, &milestones, now());
    assert!(!approved.has("EXTENSION_NOT_APPROVED"));
    assert!(!approved.has("COMPLETION_OVERDUE"));
}

#[test]
fn the_summary_report_is_due_five_days_after_completion() {
    let mut milestones = clear();
    milestones.completed_at = Some(at("2026-11-20T00:00:00Z"));
    milestones.summary_reported_at = None;
    let overdue = assess(RecallLevel::Level2, &milestones, now());
    assert!(overdue.has("SUMMARY_REPORT_OVERDUE"));

    milestones.summary_reported_at = Some(at("2026-11-24T00:00:00Z"));
    let on_time = assess(RecallLevel::Level2, &milestones, now());
    assert!(!on_time.has("SUMMARY_REPORT_OVERDUE"));
}

#[test]
fn a_level_one_recall_may_never_be_exempt_from_progress_reports() {
    let mut milestones = clear();
    milestones.completed_at = None;
    milestones.progress_report_exempt = true;

    let level1 = assess(RecallLevel::Level1, &milestones, now());
    assert!(level1.has("PROGRESS_EXEMPTION_NOT_ALLOWED"));
    assert!(level1.is_overdue());

    let level2 = assess(RecallLevel::Level2, &milestones, now());
    assert!(!level2.has("PROGRESS_EXEMPTION_NOT_ALLOWED"));
}

#[test]
fn progress_reports_follow_the_level_cadence() {
    let mut milestones = clear();
    milestones.completed_at = None;
    milestones.last_progress_report_at = Some(at("2026-12-01T00:00:00Z"));

    assert!(assess(RecallLevel::Level1, &milestones, now()).has("PROGRESS_REPORT_OVERDUE"));
    assert!(!assess(RecallLevel::Level3, &milestones, now()).has("PROGRESS_REPORT_OVERDUE"));
}

#[test]
fn no_public_notice_is_never_the_default() {
    let mut milestones = clear();
    milestones.sold_to_consumers = None;
    milestones.notification_sufficient = None;
    assert!(assess(RecallLevel::Level2, &milestones, now()).public_notice_required);
    assert!(!may_claim_no_public_notice(&milestones));

    milestones.sold_to_consumers = Some(true);
    milestones.notification_sufficient = Some(true);
    assert!(assess(RecallLevel::Level2, &milestones, now()).public_notice_required);

    milestones.sold_to_consumers = Some(false);
    milestones.notification_sufficient = Some(false);
    assert!(assess(RecallLevel::Level2, &milestones, now()).public_notice_required);

    milestones.notification_sufficient = Some(true);
    assert!(!assess(RecallLevel::Level2, &milestones, now()).public_notice_required);
}

#[test]
fn a_failed_notification_denies_the_public_notice_exception() {
    let mut milestones = clear();
    milestones.notification_failed_at = Some(at("2026-12-02T00:00:00Z"));

    let assessment = assess(RecallLevel::Level2, &milestones, now());
    assert!(assessment.has("NOTIFICATION_FAILED"));
    assert!(assessment.public_notice_required);
    assert!(!may_claim_no_public_notice(&milestones));
}
