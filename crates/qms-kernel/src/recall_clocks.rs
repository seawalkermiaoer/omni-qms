//! Statutory recall clocks (final plan sections 7.7 and 8).
//!
//! The system reminds and collects evidence; it never decides on its own that a
//! recall may skip a statutory step. Every rule here is a pure function of the
//! recorded milestones and the moment of assessment.

use chrono::{DateTime, Duration, Utc};

/// The three statutory recall levels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecallLevel {
    Level1,
    Level2,
    Level3,
}

impl RecallLevel {
    pub const ALL: [RecallLevel; 3] = [
        RecallLevel::Level1,
        RecallLevel::Level2,
        RecallLevel::Level3,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            RecallLevel::Level1 => "LEVEL_1",
            RecallLevel::Level2 => "LEVEL_2",
            RecallLevel::Level3 => "LEVEL_3",
        }
    }

    pub fn parse(value: &str) -> Option<RecallLevel> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.as_str() == value)
    }

    /// Hours from knowing the risk to completing the prescribed start steps.
    pub fn start_hours(self) -> i64 {
        match self {
            RecallLevel::Level1 => 24,
            RecallLevel::Level2 => 36,
            RecallLevel::Level3 => 48,
        }
    }

    /// Days from reporting the recall plan to completing the recall.
    pub fn completion_days(self) -> i64 {
        match self {
            RecallLevel::Level1 => 10,
            RecallLevel::Level2 => 20,
            RecallLevel::Level3 => 30,
        }
    }

    /// Progress report cadence in days.
    pub fn progress_report_days(self) -> i64 {
        match self {
            RecallLevel::Level1 => 1,
            RecallLevel::Level2 => 5,
            RecallLevel::Level3 => 10,
        }
    }

    /// Only a voluntary level 2 or 3 recall may be exempt from progress reports.
    pub fn may_exempt_progress_reports(self) -> bool {
        !matches!(self, RecallLevel::Level1)
    }
}

/// Days allowed between completing the recall and submitting the summary report.
pub const SUMMARY_REPORT_DAYS: i64 = 5;

/// The statutory facts a recall has collected so far.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatutoryMilestones {
    pub risk_known_at: Option<DateTime<Utc>>,
    pub started_at: Option<DateTime<Utc>>,
    pub plan_reported_at: Option<DateTime<Utc>>,
    pub completed_at: Option<DateTime<Utc>>,
    pub summary_reported_at: Option<DateTime<Utc>>,
    pub last_progress_report_at: Option<DateTime<Utc>>,
    pub progress_report_exempt: bool,
    pub extension_regulator_ref: Option<String>,
    pub extension_until: Option<DateTime<Utc>>,
    pub sold_to_consumers: Option<bool>,
    pub notification_sufficient: Option<bool>,
    pub notification_failed_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockFinding {
    pub code: String,
    pub message: String,
    pub deadline: Option<DateTime<Utc>>,
    pub overdue: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClockAssessment {
    pub findings: Vec<ClockFinding>,
    pub public_notice_required: bool,
}

impl ClockAssessment {
    pub fn codes(&self) -> Vec<&str> {
        self.findings.iter().map(|f| f.code.as_str()).collect()
    }

    pub fn has(&self, code: &str) -> bool {
        self.findings.iter().any(|f| f.code == code)
    }

    pub fn is_overdue(&self) -> bool {
        self.findings.iter().any(|f| f.overdue)
    }
}

fn finding(
    code: &str,
    message: &str,
    deadline: Option<DateTime<Utc>>,
    overdue: bool,
) -> ClockFinding {
    ClockFinding {
        code: code.to_string(),
        message: message.to_string(),
        deadline,
        overdue,
    }
}

/// The public notice exception needs both facts and no failed notification;
/// nothing is exempt by default.
pub fn may_claim_no_public_notice(milestones: &StatutoryMilestones) -> bool {
    milestones.sold_to_consumers == Some(false)
        && milestones.notification_sufficient == Some(true)
        && milestones.notification_failed_at.is_none()
}

pub fn assess(
    level: RecallLevel,
    milestones: &StatutoryMilestones,
    now: DateTime<Utc>,
) -> ClockAssessment {
    let mut findings = Vec::new();

    if let Some(known) = milestones.risk_known_at {
        let deadline = known + Duration::hours(level.start_hours());
        match milestones.started_at {
            Some(started) if started > deadline => findings.push(finding(
                "START_OVERDUE",
                "the prescribed start steps were completed after the statutory window",
                Some(deadline),
                true,
            )),
            Some(_) => {}
            None if now > deadline => findings.push(finding(
                "START_OVERDUE",
                "the prescribed start steps have not been completed within the statutory window",
                Some(deadline),
                true,
            )),
            None => findings.push(finding(
                "START_PENDING",
                "the prescribed start steps are still open",
                Some(deadline),
                false,
            )),
        }
    }

    if let Some(reported) = milestones.plan_reported_at {
        let deadline = reported + Duration::days(level.completion_days());
        let extension_approved = milestones
            .extension_regulator_ref
            .as_deref()
            .map(str::trim)
            .is_some_and(|reference| !reference.is_empty());

        if milestones.extension_until.is_some() && !extension_approved {
            findings.push(finding(
                "EXTENSION_NOT_APPROVED",
                "an extension may only be claimed with the regulator's approval on record",
                None,
                true,
            ));
        }

        let effective = match (extension_approved, milestones.extension_until) {
            (true, Some(until)) if until > deadline => until,
            _ => deadline,
        };

        match milestones.completed_at {
            Some(completed) if completed > effective => findings.push(finding(
                "COMPLETION_OVERDUE",
                "the recall was completed after the statutory deadline",
                Some(effective),
                true,
            )),
            Some(_) => {}
            None if now > effective => findings.push(finding(
                "COMPLETION_OVERDUE",
                "the recall has not been completed within the statutory deadline",
                Some(effective),
                true,
            )),
            None => findings.push(finding(
                "COMPLETION_PENDING",
                "the recall is still within its completion window",
                Some(effective),
                false,
            )),
        }
    }

    if let Some(completed) = milestones.completed_at {
        let deadline = completed + Duration::days(SUMMARY_REPORT_DAYS);
        match milestones.summary_reported_at {
            Some(reported) if reported > deadline => findings.push(finding(
                "SUMMARY_REPORT_OVERDUE",
                "the summary report was submitted after the statutory deadline",
                Some(deadline),
                true,
            )),
            Some(_) => {}
            None if now > deadline => findings.push(finding(
                "SUMMARY_REPORT_OVERDUE",
                "the summary report has not been submitted within the statutory deadline",
                Some(deadline),
                true,
            )),
            None => findings.push(finding(
                "SUMMARY_REPORT_PENDING",
                "the summary report is still open",
                Some(deadline),
                false,
            )),
        }
    } else if milestones.progress_report_exempt {
        if level.may_exempt_progress_reports() {
            // A voluntary level 2 or 3 recall may be exempt from progress reports.
        } else {
            findings.push(finding(
                "PROGRESS_EXEMPTION_NOT_ALLOWED",
                "a level 1 recall may never be exempt from progress reports",
                None,
                true,
            ));
        }
    } else {
        match milestones.last_progress_report_at {
            None => findings.push(finding(
                "PROGRESS_REPORT_MISSING",
                "no progress report has been recorded yet",
                None,
                false,
            )),
            Some(last) => {
                let deadline = last + Duration::days(level.progress_report_days());
                if now > deadline {
                    findings.push(finding(
                        "PROGRESS_REPORT_OVERDUE",
                        "the next progress report is overdue",
                        Some(deadline),
                        true,
                    ));
                }
            }
        }
    }

    if milestones.notification_failed_at.is_some() {
        findings.push(finding(
            "NOTIFICATION_FAILED",
            "a notification attempt failed; notification cannot be treated as sufficient",
            None,
            false,
        ));
    }

    let public_notice_required = !may_claim_no_public_notice(milestones);
    if public_notice_required {
        findings.push(finding(
            "PUBLIC_NOTICE_REQUIRED",
            "a public notice is required unless it is on record that nothing was sold to consumers and notification was sufficient",
            None,
            false,
        ));
    }

    ClockAssessment {
        findings,
        public_notice_required,
    }
}
