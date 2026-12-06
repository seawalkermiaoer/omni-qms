//! Final plan section 8: versioned retention rules, legal hold and disposal.
//!
//! Retention is never a single system-wide period. A rule is scoped by record
//! category, product and entity and carries the regulation version it was
//! written for; a record may only be disposed of when *every* applicable rule
//! is satisfied, and a legal hold or an open investigation blocks disposal even
//! after the longest retention has elapsed. Anything that cannot be resolved
//! (an unknown category, an unknown shelf life, a rule that states no
//! requirement, no applicable rule at all) fails closed.

use chrono::{DateTime, Datelike, Duration, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

/// One versioned retention requirement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetentionRule {
    pub record_category: String,
    pub product_ref: Option<String>,
    pub entity_ref: Option<String>,
    pub regulation_ref: String,
    pub version: i32,
    pub months_after_shelf_life: Option<i64>,
    pub minimum_years: Option<i64>,
}

impl RetentionRule {
    fn applies_to(&self, facts: &RecordFacts, category: &str) -> bool {
        if self.record_category != category {
            return false;
        }
        if let Some(product_ref) = &self.product_ref {
            if facts.product_ref.as_ref() != Some(product_ref) {
                return false;
            }
        }
        if let Some(entity_ref) = &self.entity_ref {
            if facts.entity_ref.as_ref() != Some(entity_ref) {
                return false;
            }
        }
        true
    }

    fn scope_key(&self) -> (String, Option<String>, Option<String>, String) {
        (
            self.record_category.clone(),
            self.product_ref.clone(),
            self.entity_ref.clone(),
            self.regulation_ref.clone(),
        )
    }

    fn declares_a_requirement(&self) -> bool {
        self.months_after_shelf_life
            .map(|m| m >= 0)
            .unwrap_or(false)
            || self.minimum_years.map(|y| y >= 0).unwrap_or(false)
    }
}

/// The facts about one record that retention is evaluated against.
///
/// The category and the shelf life are loaded from the record itself by the
/// API, never supplied by the caller, so a caller cannot pick a shorter rule.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecordFacts {
    pub record_category: Option<String>,
    pub product_ref: Option<String>,
    pub entity_ref: Option<String>,
    pub recorded_at: DateTime<Utc>,
    pub shelf_life_end: Option<DateTime<Utc>>,
    pub legal_hold: bool,
    pub investigation_open: bool,
}

/// Why a record may not be disposed of.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RetentionBlocker {
    NoApplicableRule,
    RecordCategoryUnknown,
    RuleInvalid { regulation_ref: String },
    ShelfLifeUnknown { regulation_ref: String },
    LegalHold,
    InvestigationOpen,
    RetentionNotElapsed { retain_until: DateTime<Utc> },
}

impl RetentionBlocker {
    pub fn code(&self) -> &'static str {
        match self {
            RetentionBlocker::NoApplicableRule => "RETENTION_NO_APPLICABLE_RULE",
            RetentionBlocker::RecordCategoryUnknown => "RETENTION_RECORD_CATEGORY_UNKNOWN",
            RetentionBlocker::RuleInvalid { .. } => "RETENTION_RULE_INVALID",
            RetentionBlocker::ShelfLifeUnknown { .. } => "RETENTION_SHELF_LIFE_UNKNOWN",
            RetentionBlocker::LegalHold => "RETENTION_LEGAL_HOLD",
            RetentionBlocker::InvestigationOpen => "RETENTION_INVESTIGATION_OPEN",
            RetentionBlocker::RetentionNotElapsed { .. } => "RETENTION_NOT_ELAPSED",
        }
    }

    pub fn message(&self) -> String {
        match self {
            RetentionBlocker::NoApplicableRule => {
                "no retention rule applies to this record, so it may never be disposed of"
                    .to_string()
            }
            RetentionBlocker::RecordCategoryUnknown => {
                "the record category is unknown, so no retention rule can be applied".to_string()
            }
            RetentionBlocker::RuleInvalid { regulation_ref } => format!(
                "retention rule {regulation_ref} states no requirement, so it cannot be satisfied"
            ),
            RetentionBlocker::ShelfLifeUnknown { regulation_ref } => format!(
                "retention rule {regulation_ref} counts from the shelf life end, which is unknown"
            ),
            RetentionBlocker::LegalHold => {
                "the record is under a legal hold and may not be disposed of".to_string()
            }
            RetentionBlocker::InvestigationOpen => {
                "an investigation is still open, so the record may not be disposed of".to_string()
            }
            RetentionBlocker::RetentionNotElapsed { retain_until } => format!(
                "retention has not elapsed; the record must be kept until {}",
                retain_until.to_rfc3339()
            ),
        }
    }
}

/// A rule that was applied to the record and the deadline it produced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedRule {
    pub regulation_ref: String,
    pub version: i32,
    pub retain_until: DateTime<Utc>,
}

/// The outcome of a retention evaluation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RetentionDecision {
    pub retain_until: Option<DateTime<Utc>>,
    pub disposable: bool,
    pub blockers: Vec<RetentionBlocker>,
    pub applied_rules: Vec<AppliedRule>,
}

fn days_in_month(year: i64, month0: i64) -> u32 {
    let (next_year, next_month0) = if month0 == 11 {
        (year + 1, 0)
    } else {
        (year, month0 + 1)
    };
    let first_of_next = NaiveDate::from_ymd_opt(next_year as i32, next_month0 as u32 + 1, 1)
        .expect("a valid first day of month");
    (first_of_next - Duration::days(1)).day()
}

fn shift(base: DateTime<Utc>, total_months: i64) -> DateTime<Utc> {
    let date = base.date_naive();
    let total = date.year() as i64 * 12 + date.month0() as i64 + total_months;
    let year = total.div_euclid(12);
    let month0 = total.rem_euclid(12);
    let day = date.day().min(days_in_month(year, month0));
    let shifted =
        NaiveDate::from_ymd_opt(year as i32, month0 as u32 + 1, day).expect("a valid shifted date");
    Utc.from_utc_datetime(&shifted.and_time(base.time()))
}

/// Evaluates whether a record may be disposed of at `now`.
///
/// Only the latest version of each regulation within a scope applies, and the
/// longest applicable deadline wins because every rule must be satisfied.
pub fn evaluate(
    rules: &[RetentionRule],
    facts: &RecordFacts,
    now: DateTime<Utc>,
) -> RetentionDecision {
    let mut blockers = Vec::new();
    let mut applied_rules = Vec::new();

    let Some(category) = facts.record_category.as_deref() else {
        return RetentionDecision {
            retain_until: None,
            disposable: false,
            blockers: vec![RetentionBlocker::RecordCategoryUnknown],
            applied_rules,
        };
    };

    // Keep only the latest version per scope so a superseded regulation never
    // lengthens or shortens the current requirement.
    let mut latest: Vec<RetentionRule> = Vec::new();
    for rule in rules.iter().filter(|rule| rule.applies_to(facts, category)) {
        match latest
            .iter_mut()
            .find(|kept| kept.scope_key() == rule.scope_key())
        {
            Some(kept) if kept.version >= rule.version => {}
            Some(kept) => *kept = rule.clone(),
            None => latest.push(rule.clone()),
        }
    }

    if latest.is_empty() {
        blockers.push(RetentionBlocker::NoApplicableRule);
    }

    let mut retain_until: Option<DateTime<Utc>> = None;
    for rule in latest {
        if !rule.declares_a_requirement() {
            blockers.push(RetentionBlocker::RuleInvalid {
                regulation_ref: rule.regulation_ref.clone(),
            });
            continue;
        }

        let mut deadline: Option<DateTime<Utc>> = None;
        if let Some(months) = rule.months_after_shelf_life {
            match facts.shelf_life_end {
                Some(shelf_life_end) => {
                    deadline = Some(shift(shelf_life_end, months));
                }
                None => blockers.push(RetentionBlocker::ShelfLifeUnknown {
                    regulation_ref: rule.regulation_ref.clone(),
                }),
            }
        }
        if let Some(years) = rule.minimum_years {
            let by_years = shift(facts.recorded_at, years * 12);
            deadline = Some(match deadline {
                Some(current) if current >= by_years => current,
                _ => by_years,
            });
        }

        if let Some(deadline) = deadline {
            retain_until = Some(match retain_until {
                Some(current) if current >= deadline => current,
                _ => deadline,
            });
            applied_rules.push(AppliedRule {
                regulation_ref: rule.regulation_ref.clone(),
                version: rule.version,
                retain_until: deadline,
            });
        }
    }

    if facts.legal_hold {
        blockers.push(RetentionBlocker::LegalHold);
    }
    if facts.investigation_open {
        blockers.push(RetentionBlocker::InvestigationOpen);
    }

    if blockers.is_empty() {
        if let Some(retain_until) = retain_until {
            if now < retain_until {
                blockers.push(RetentionBlocker::RetentionNotElapsed { retain_until });
            }
        }
    }

    RetentionDecision {
        retain_until,
        disposable: blockers.is_empty(),
        blockers,
        applied_rules,
    }
}
