//! Kernel tests: G1 citation applicability and versioned Trait schemas.
//!
//! Final plan section 5: an Agent may only create AI_DRAFTED records with
//! resolvable, applicable citations; citation existence is necessary but not
//! proof. Trait payloads are JSON Schema validated (section 4).

use chrono::{TimeZone, Utc};
use qms_kernel::citation::{
    validate_citations, Citation, CitationError, CitationIndex, RefType, ResolvableRef,
    CITATION_NOT_PROOF_NOTE,
};
use qms_kernel::objects::{contract, registry, WorkflowStatus, OBJECT_NAMES};
use qms_kernel::schema::{Schema, SchemaError};
use qms_kernel::traits::{trait_definition, validate_trait_payload, TraitError, TRAIT_NAMES};
use serde_json::json;
use uuid::Uuid;

const TENANT: Uuid = Uuid::from_u128(0x1111_1111_1111_1111_1111_1111_1111_1111);
const OTHER_TENANT: Uuid = Uuid::from_u128(0x2222_2222_2222_2222_2222_2222_2222_2222);

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap()
}

fn doc_ref(id: u128, version: &str, applicable: bool) -> ResolvableRef {
    ResolvableRef {
        ref_type: RefType::ControlledDocument,
        ref_id: Uuid::from_u128(id),
        version: version.to_string(),
        applicable,
        applicable_from: Some(now() - chrono::Duration::days(30)),
        applicable_until: None,
        tenant_id: TENANT,
    }
}

#[test]
fn empty_citations_are_rejected() {
    let index = CitationIndex::new(vec![doc_ref(1, "1.0", true)]);
    let err = validate_citations(TENANT, &[], &index, now()).expect_err("no citations");
    assert!(matches!(err, CitationError::NoCitations), "{err:?}");
}

#[test]
fn non_existent_citation_is_rejected() {
    let index = CitationIndex::new(vec![doc_ref(1, "1.0", true)]);
    let citation = Citation {
        ref_type: RefType::ControlledDocument,
        ref_id: Uuid::from_u128(999),
        version: "1.0".to_string(),
        quote: Some("...".to_string()),
    };
    let err = validate_citations(TENANT, &[citation], &index, now()).expect_err("unknown ref");
    assert!(matches!(err, CitationError::NotFound { .. }), "{err:?}");
}

#[test]
fn non_applicable_version_is_rejected() {
    let index = CitationIndex::new(vec![doc_ref(1, "0.9", false), doc_ref(1, "1.0", true)]);
    let stale = Citation {
        ref_type: RefType::ControlledDocument,
        ref_id: Uuid::from_u128(1),
        version: "0.9".to_string(),
        quote: None,
    };
    let err = validate_citations(TENANT, &[stale], &index, now()).expect_err("stale version");
    assert!(
        matches!(err, CitationError::VersionNotApplicable { .. }),
        "{err:?}"
    );
}

#[test]
fn citation_outside_applicability_window_is_rejected() {
    let mut reference = doc_ref(1, "1.0", true);
    reference.applicable_until = Some(now() - chrono::Duration::days(1));
    let index = CitationIndex::new(vec![reference]);
    let citation = Citation {
        ref_type: RefType::ControlledDocument,
        ref_id: Uuid::from_u128(1),
        version: "1.0".to_string(),
        quote: None,
    };
    let err = validate_citations(TENANT, &[citation], &index, now()).expect_err("expired window");
    assert!(
        matches!(err, CitationError::VersionNotApplicable { .. }),
        "{err:?}"
    );
}

#[test]
fn citation_from_another_tenant_is_not_resolvable() {
    let mut reference = doc_ref(1, "1.0", true);
    reference.tenant_id = OTHER_TENANT;
    let index = CitationIndex::new(vec![reference]);
    let citation = Citation {
        ref_type: RefType::ControlledDocument,
        ref_id: Uuid::from_u128(1),
        version: "1.0".to_string(),
        quote: None,
    };
    let err = validate_citations(TENANT, &[citation], &index, now()).expect_err("cross tenant");
    assert!(matches!(err, CitationError::NotFound { .. }), "{err:?}");
}

#[test]
fn resolvable_applicable_citations_pass_and_carry_the_not_proof_note() {
    let index = CitationIndex::new(vec![doc_ref(1, "1.0", true)]);
    let citation = Citation {
        ref_type: RefType::ControlledDocument,
        ref_id: Uuid::from_u128(1),
        version: "1.0".to_string(),
        quote: Some("clause 4.2".to_string()),
    };
    let check = validate_citations(TENANT, &[citation], &index, now()).expect("valid citations");
    assert_eq!(check.count, 1);
    assert_eq!(check.note, CITATION_NOT_PROOF_NOTE);
    assert!(CITATION_NOT_PROOF_NOTE.to_lowercase().contains("not proof"));
}

// --------------------------------------------------------------- Trait schemas

#[test]
fn trait_registry_is_non_empty_and_versioned() {
    assert!(!TRAIT_NAMES.is_empty());
    for name in TRAIT_NAMES {
        let def = trait_definition(name).unwrap_or_else(|| panic!("missing trait {name}"));
        assert!(!def.version.is_empty());
        assert!(!def.semantics.is_empty());
        assert!(!def.audit.is_empty());
        assert!(!def.index_budget.is_empty());
        assert!(!def.scope.is_empty());
    }
}

#[test]
fn valid_trait_payload_is_accepted() {
    let payload = json!({
        "product_ref": "PROD-001",
        "lot_ref": "LOT-2026-0001",
        "measured_value": 92,
        "limit_min": 80,
        "limit_max": 95,
        "unit": "celsius",
        "duration_seconds": 180,
        "instrument_ref": "TEMP-01"
    });
    validate_trait_payload("food.temperature_excursion", &payload).expect("valid payload");
}

#[test]
fn trait_payload_missing_required_field_is_rejected() {
    let payload = json!({
        "product_ref": "PROD-001",
        "lot_ref": "LOT-2026-0001",
        "measured_value": 92,
        "limit_min": 80,
        "limit_max": 95,
        "duration_seconds": 180,
        "instrument_ref": "TEMP-01"
    });
    let err = validate_trait_payload("food.temperature_excursion", &payload)
        .expect_err("unit is required");
    assert!(matches!(err, TraitError::Invalid { .. }), "{err:?}");
}

#[test]
fn trait_payload_with_wrong_type_or_enum_is_rejected() {
    let payload = json!({
        "product_ref": "PROD-001",
        "lot_ref": "LOT-2026-0001",
        "measured_value": "hot",
        "limit_min": 80,
        "limit_max": 95,
        "unit": "celsius",
        "duration_seconds": 180,
        "instrument_ref": "TEMP-01"
    });
    assert!(validate_trait_payload("food.temperature_excursion", &payload).is_err());

    let inspection = json!({
        "sample_ref": "S-1",
        "test_code": "MICRO-01",
        "method_version": "M-1",
        "spec_version": "SPEC-1",
        "status": "NOT_A_STATUS"
    });
    assert!(validate_trait_payload("food.inspection_result", &inspection).is_err());
}

#[test]
fn unknown_trait_is_rejected() {
    let err = validate_trait_payload("food.does_not_exist", &json!({})).expect_err("unknown trait");
    assert!(matches!(err, TraitError::UnknownTrait { .. }), "{err:?}");
}

// ---------------------------------------------------------- schema validator

#[test]
fn schema_compiler_fails_closed_on_unsupported_keywords() {
    let schema = json!({
        "type": "object",
        "properties": { "a": { "type": "string", "pattern": "^x" } }
    });
    let err = Schema::compile(&schema).expect_err("pattern is not supported by this subset");
    assert!(matches!(err, SchemaError { .. }), "{err:?}");
}

#[test]
fn schema_validates_required_type_enum_and_bounds() {
    let schema = Schema::compile(&json!({
        "type": "object",
        "required": ["code", "qty"],
        "additionalProperties": false,
        "properties": {
            "code": { "type": "string", "minLength": 2, "maxLength": 8 },
            "qty": { "type": "integer", "minimum": 0, "maximum": 10 },
            "kind": { "type": "string", "enum": ["A", "B"] },
            "when": { "type": "string", "format": "date-time" },
            "id": { "type": "string", "format": "uuid" },
            "tags": { "type": "array", "items": { "type": "string" }, "maxItems": 2 }
        }
    }))
    .expect("compiles");

    schema
        .validate(&json!({"code": "AB", "qty": 5, "kind": "A",
                           "when": "2026-12-05T12:00:00Z",
                           "id": "11111111-1111-1111-1111-111111111111",
                           "tags": ["x"]}))
        .expect("valid");

    assert!(
        schema.validate(&json!({"code": "AB"})).is_err(),
        "missing required"
    );
    assert!(
        schema.validate(&json!({"code": "A", "qty": 1})).is_err(),
        "minLength"
    );
    assert!(
        schema.validate(&json!({"code": "AB", "qty": 99})).is_err(),
        "maximum"
    );
    assert!(
        schema
            .validate(&json!({"code": "AB", "qty": 1, "kind": "C"}))
            .is_err(),
        "enum"
    );
    assert!(
        schema
            .validate(&json!({"code": "AB", "qty": 1, "when": "yesterday"}))
            .is_err(),
        "format"
    );
    assert!(
        schema
            .validate(&json!({"code": "AB", "qty": 1, "extra": true}))
            .is_err(),
        "additionalProperties"
    );
    assert!(
        schema
            .validate(&json!({"code": "AB", "qty": 1, "tags": ["a","b","c"]}))
            .is_err(),
        "maxItems"
    );
}

#[test]
fn schema_supports_local_refs_and_combinators() {
    let schema = Schema::compile(&json!({
        "type": "object",
        "$defs": {
            "amount": { "type": "integer", "minimum": 0 }
        },
        "required": ["a"],
        "properties": {
            "a": { "$ref": "#/$defs/amount" },
            "b": { "anyOf": [ { "type": "string" }, { "type": "null" } ] }
        }
    }))
    .expect("compiles");

    schema.validate(&json!({"a": 1, "b": null})).expect("valid");
    schema.validate(&json!({"a": 1, "b": "x"})).expect("valid");
    assert!(schema.validate(&json!({"a": -1})).is_err());
    assert!(schema.validate(&json!({"a": 1, "b": 5})).is_err());
}

// ------------------------------------------------------------ object registry

#[test]
fn registry_contains_exactly_the_fourteen_logical_objects() {
    assert_eq!(OBJECT_NAMES.len(), 14);
    let names: Vec<&str> = registry().iter().map(|c| c.name).collect();
    for expected in [
        "QualityEvent",
        "ContainmentAction",
        "ProblemSolving",
        "RecallCase",
        "ChangeControl",
        "ControlledDocument",
        "TrainingRecord",
        "RiskItem",
        "InspectionSpec",
        "AuditCase",
        "ComplianceParty",
        "ProductReference",
        "LotGenealogy",
        "EvidenceSnapshot",
    ] {
        assert!(names.contains(&expected), "registry missing {expected}");
    }
    assert_eq!(names.len(), 14);
}

#[test]
fn every_contract_declares_states_transitions_and_a_schema() {
    for c in registry() {
        assert!(!c.states.is_empty(), "{} has no states", c.name);
        assert!(
            c.states.contains(&c.initial_state),
            "{} initial state",
            c.name
        );
        assert!(!c.required_fields.is_empty(), "{} required fields", c.name);
        let schema = (c.schema)();
        Schema::compile(&schema).unwrap_or_else(|e| panic!("{} schema: {e}", c.name));
    }
}

#[test]
fn workflow_status_distinguishes_implemented_from_registered_only() {
    let event = contract("QualityEvent").expect("QualityEvent");
    assert_eq!(event.workflow_status, WorkflowStatus::Implemented);

    let change = contract("ChangeControl").expect("ChangeControl");
    assert_eq!(change.workflow_status, WorkflowStatus::RegisteredOnly);

    let implemented: Vec<&str> = registry()
        .iter()
        .filter(|c| c.workflow_status == WorkflowStatus::Implemented)
        .map(|c| c.name)
        .collect();
    assert!(implemented.contains(&"QualityEvent"));
    assert!(implemented.contains(&"ContainmentAction"));
    assert!(implemented.contains(&"ProblemSolving"));
    assert!(implemented.contains(&"RecallCase"));
    assert!(!implemented.contains(&"ChangeControl"));
}

#[test]
fn unknown_object_contract_is_none() {
    assert!(contract("NotAnObject").is_none());
}
