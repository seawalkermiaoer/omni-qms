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
];

/// Looks a rule up by identifier.
pub fn rule(id: &str) -> Option<&'static Rule> {
    RULES.iter().find(|candidate| candidate.id == id)
}
