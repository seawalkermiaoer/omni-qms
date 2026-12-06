//! The deterministic rule registry.
//!
//! Rules are deterministic: the same source fact always produces the same
//! evaluation. An LLM is never involved. A rule may only be selected by its
//! registered identifier; an unknown identifier is refused rather than being
//! treated as a free-text description.

use serde_json::Value;

/// A registered deterministic rule.
#[derive(Clone, Copy, Debug)]
pub struct Rule {
    pub id: &'static str,
    pub description: &'static str,
    pub condition: &'static str,
    pub source_systems: &'static [&'static str],
    pub evaluate: fn(&Value) -> bool,
}

fn has_status(payload: &Value, status: &str) -> bool {
    payload.get("status").and_then(Value::as_str) == Some(status)
}

fn abnormal_inspection(payload: &Value) -> bool {
    has_status(payload, "ABNORMAL")
}

fn missing_test(payload: &Value) -> bool {
    has_status(payload, "MISSING")
}

fn temperature_excursion(payload: &Value) -> bool {
    let measured = payload.get("measured_value").and_then(Value::as_f64);
    let min = payload.get("limit_min").and_then(Value::as_f64);
    let max = payload.get("limit_max").and_then(Value::as_f64);
    match (measured, min, max) {
        (Some(measured), Some(min), Some(max)) => measured < min || measured > max,
        _ => false,
    }
}

fn timestamp(payload: &Value, key: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok())
        .map(|parsed| parsed.with_timezone(&chrono::Utc))
}

fn duty_missed(payload: &Value) -> bool {
    payload.get("duty_status").and_then(Value::as_str) == Some("MISSED")
}

fn duty_late(payload: &Value) -> bool {
    if payload.get("duty_status").and_then(Value::as_str) == Some("LATE") {
        return true;
    }
    match (
        timestamp(payload, "due_at"),
        timestamp(payload, "performed_at"),
    ) {
        (Some(due), Some(performed)) => performed > due,
        _ => false,
    }
}

fn duty_proxy_signed(payload: &Value) -> bool {
    match (
        payload.get("performed_by").and_then(Value::as_str),
        payload.get("signed_by").and_then(Value::as_str),
    ) {
        (Some(performed), Some(signed)) => {
            !performed.is_empty() && !signed.is_empty() && performed != signed
        }
        _ => false,
    }
}

fn duty_issue_open(payload: &Value) -> bool {
    payload.get("issue_status").and_then(Value::as_str) == Some("OPEN")
}

fn number(payload: &Value, key: &str) -> Option<f64> {
    payload.get(key).and_then(Value::as_f64)
}

fn non_blank_text<'a>(payload: &'a Value, key: &str) -> Option<&'a str> {
    payload
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// True only when both timestamps are present and the first precedes the second.
/// A rule never infers an expiry from a missing or unparsable date.
fn precedes(payload: &Value, earlier: &str, later: &str) -> bool {
    match (timestamp(payload, earlier), timestamp(payload, later)) {
        (Some(earlier), Some(later)) => earlier < later,
        _ => false,
    }
}

fn outside_limits(payload: &Value) -> bool {
    match (
        number(payload, "measured_value"),
        number(payload, "limit_min"),
        number(payload, "limit_max"),
    ) {
        (Some(measured), Some(min), Some(max)) => measured < min || measured > max,
        _ => false,
    }
}

fn license_expired(payload: &Value) -> bool {
    precedes(payload, "expires_at", "as_of")
}

fn authority_revoked(payload: &Value) -> bool {
    payload.get("authority_status").and_then(Value::as_str) == Some("REVOKED")
}

fn position_mismatch(payload: &Value) -> bool {
    match (
        non_blank_text(payload, "required_role"),
        non_blank_text(payload, "held_role"),
    ) {
        (Some(required), Some(held)) => required != held,
        _ => false,
    }
}

fn excursion_duration(payload: &Value) -> bool {
    if !outside_limits(payload) {
        return false;
    }
    match (
        number(payload, "duration_seconds"),
        number(payload, "limit_duration_seconds"),
    ) {
        (Some(duration), Some(limit)) => duration > limit,
        _ => false,
    }
}

fn data_gap(payload: &Value) -> bool {
    match (
        number(payload, "gap_seconds"),
        number(payload, "max_gap_seconds"),
    ) {
        (Some(gap), Some(max)) => gap > max,
        _ => false,
    }
}

fn calibration_expired(payload: &Value) -> bool {
    precedes(payload, "calibration_due_at", "as_of")
}

fn instrument_failure(payload: &Value) -> bool {
    payload.get("instrument_status").and_then(Value::as_str) == Some("FAILED")
}

/// Every deterministic rule this build knows.
pub const RULES: &[Rule] = &[
    Rule {
        id: "RULE_INSPECTION_ABNORMAL",
        description: "An inspection result reported as ABNORMAL.",
        condition: "payload.status == \"ABNORMAL\"",
        source_systems: &["LIMS"],
        evaluate: abnormal_inspection,
    },
    Rule {
        id: "RULE_MISSING_TEST",
        description: "A required test was reported as MISSING.",
        condition: "payload.status == \"MISSING\"",
        source_systems: &["LIMS"],
        evaluate: missing_test,
    },
    Rule {
        id: "RULE_TEMP_EXCURSION",
        description: "A measured value outside its declared limits.",
        condition: "payload.measured_value < payload.limit_min || payload.measured_value > \
payload.limit_max",
        source_systems: &["MES", "WMS"],
        evaluate: temperature_excursion,
    },
    Rule {
        id: "RULE_DUTY_MISSED",
        description: "A daily, weekly or monthly duty was not performed.",
        condition: "payload.duty_status == \"MISSED\"",
        source_systems: &["OA"],
        evaluate: duty_missed,
    },
    Rule {
        id: "RULE_DUTY_LATE",
        description: "A duty was performed after its due time.",
        condition: "payload.duty_status == \"LATE\" || payload.performed_at > payload.due_at",
        source_systems: &["OA"],
        evaluate: duty_late,
    },
    Rule {
        id: "RULE_DUTY_PROXY_SIGNED",
        description: "A duty was signed by somebody other than the performer.",
        condition: "payload.signed_by != payload.performed_by",
        source_systems: &["OA"],
        evaluate: duty_proxy_signed,
    },
    Rule {
        id: "RULE_DUTY_ISSUE_OPEN",
        description: "A rectification raised by a duty is still open.",
        condition: "payload.issue_status == \"OPEN\"",
        source_systems: &["OA"],
        evaluate: duty_issue_open,
    },
    Rule {
        id: "RULE_LICENSE_EXPIRED",
        description: "A licence or permit had expired at the time of observation.",
        condition: "payload.expires_at < payload.as_of",
        source_systems: &["ERP", "HR", "LMS"],
        evaluate: license_expired,
    },
    Rule {
        id: "RULE_AUTHORITY_REVOKED",
        description: "An authority granted to a person has been revoked.",
        condition: "payload.authority_status == \"REVOKED\"",
        source_systems: &["HR", "OA"],
        evaluate: authority_revoked,
    },
    Rule {
        id: "RULE_POSITION_MISMATCH",
        description: "The role a person holds is not the role the duty requires.",
        condition: "payload.held_role != payload.required_role",
        source_systems: &["HR", "LMS"],
        evaluate: position_mismatch,
    },
    Rule {
        id: "RULE_TEMP_EXCURSION_DURATION",
        description: "A measured value stayed outside its limits longer than allowed.",
        condition: "payload.measured_value outside [limit_min, limit_max] && \
payload.duration_seconds > payload.limit_duration_seconds",
        source_systems: &["MES", "WMS"],
        evaluate: excursion_duration,
    },
    Rule {
        id: "RULE_DATA_GAP",
        description: "A data stream was interrupted for longer than allowed.",
        condition: "payload.gap_seconds > payload.max_gap_seconds",
        source_systems: &["MES", "WMS"],
        evaluate: data_gap,
    },
    Rule {
        id: "RULE_CALIBRATION_EXPIRED",
        description: "An instrument was past its calibration due date at observation.",
        condition: "payload.calibration_due_at < payload.as_of",
        source_systems: &["MES", "WMS"],
        evaluate: calibration_expired,
    },
    Rule {
        id: "RULE_INSTRUMENT_FAILURE",
        description: "An instrument reported a failure.",
        condition: "payload.instrument_status == \"FAILED\"",
        source_systems: &["MES", "WMS"],
        evaluate: instrument_failure,
    },
];

/// Looks a rule up by identifier.
pub fn rule(id: &str) -> Option<&'static Rule> {
    RULES.iter().find(|candidate| candidate.id == id)
}
