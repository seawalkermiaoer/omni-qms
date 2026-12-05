//! Versioned Trait payload schemas.
//!
//! Final plan section 4: Trait payloads are JSON Schema validated and every
//! Trait declares its version, semantics, audit obligations, index budget and
//! scope. Food is the first-year scope; drug and device profiles stay separate
//! and are not part of this slice.

use crate::schema::{Schema, ValidationIssue};
use serde_json::{json, Value};

/// Every Trait this build can validate.
pub const TRAIT_NAMES: &[&str] = &["food.temperature_excursion", "food.inspection_result"];

/// A declared Trait.
#[derive(Clone, Copy, Debug)]
pub struct TraitDefinition {
    pub name: &'static str,
    pub version: &'static str,
    pub semantics: &'static str,
    pub audit: &'static str,
    pub index_budget: &'static str,
    pub scope: &'static str,
    pub schema: fn() -> Value,
}

/// Why a Trait payload was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TraitError {
    Invalid {
        trait_name: String,
        issues: Vec<ValidationIssue>,
    },
    UnknownTrait {
        trait_name: String,
    },
}

impl TraitError {
    pub fn code(&self) -> &'static str {
        match self {
            TraitError::Invalid { .. } => "TRAIT_PAYLOAD_INVALID",
            TraitError::UnknownTrait { .. } => "TRAIT_NOT_FOUND",
        }
    }

    pub fn message(&self) -> String {
        match self {
            TraitError::Invalid { trait_name, issues } => format!(
                "trait payload for {trait_name} failed schema validation: {}",
                issues
                    .iter()
                    .map(|issue| issue.to_string())
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            TraitError::UnknownTrait { trait_name } => {
                format!("trait {trait_name} is not registered")
            }
        }
    }
}

fn temperature_excursion_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": [
            "product_ref",
            "lot_ref",
            "measured_value",
            "limit_min",
            "limit_max",
            "unit",
            "duration_seconds",
            "instrument_ref"
        ],
        "properties": {
            "product_ref": { "type": "string", "minLength": 1 },
            "lot_ref": { "type": "string", "minLength": 1 },
            "measured_value": { "type": "number" },
            "limit_min": { "type": "number" },
            "limit_max": { "type": "number" },
            "unit": { "type": "string", "minLength": 1 },
            "duration_seconds": { "type": "integer", "minimum": 0 },
            "instrument_ref": { "type": "string", "minLength": 1 }
        }
    })
}

fn inspection_result_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": [
            "sample_ref",
            "test_code",
            "method_version",
            "spec_version",
            "status"
        ],
        "properties": {
            "sample_ref": { "type": "string", "minLength": 1 },
            "test_code": { "type": "string", "minLength": 1 },
            "method_version": { "type": "string", "minLength": 1 },
            "spec_version": { "type": "string", "minLength": 1 },
            "status": {
                "type": "string",
                "enum": ["NORMAL", "ABNORMAL", "MISSING", "UNREVIEWED", "EXPIRED"]
            }
        }
    })
}

const DEFINITIONS: &[TraitDefinition] = &[
    TraitDefinition {
        name: "food.temperature_excursion",
        version: "1.0.0",
        semantics: "A measured cold-chain excursion for a food lot, with the limits it breached \
and the duration of the breach.",
        audit: "Every instance records the instrument reference, the limits and the duration; the \
payload is part of the immutable evidence snapshot taken at signing time.",
        index_budget: "Indexed on (tenant_id, lot_ref) and (tenant_id, product_ref); no free-text \
indexing of the measured value.",
        scope: "food",
        schema: temperature_excursion_schema,
    },
    TraitDefinition {
        name: "food.inspection_result",
        version: "1.0.0",
        semantics: "A single laboratory inspection result against a method and specification \
version.",
        audit: "The method version and specification version are mandatory so a later \
specification change cannot silently reinterpret an old result.",
        index_budget: "Indexed on (tenant_id, test_code, status) and (tenant_id, sample_ref).",
        scope: "food",
        schema: inspection_result_schema,
    },
];

/// Looks a Trait up by name.
pub fn trait_definition(name: &str) -> Option<&'static TraitDefinition> {
    DEFINITIONS
        .iter()
        .find(|definition| definition.name == name)
}

/// Validates a payload against the registered Trait schema.
pub fn validate_trait_payload(name: &str, payload: &Value) -> Result<(), TraitError> {
    let definition = trait_definition(name).ok_or_else(|| TraitError::UnknownTrait {
        trait_name: name.to_string(),
    })?;
    let schema = Schema::compile(&(definition.schema)()).map_err(|error| TraitError::Invalid {
        trait_name: name.to_string(),
        issues: vec![ValidationIssue {
            path: error.path,
            message: error.message,
        }],
    })?;
    schema
        .validate(payload)
        .map_err(|issues| TraitError::Invalid {
            trait_name: name.to_string(),
            issues,
        })
}
