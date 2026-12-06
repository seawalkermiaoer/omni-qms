//! Final plan section 3 items 3 and 8: the source data contract and the
//! readiness diagnostic that tells whether a dataset can carry a decision.

use chrono::{DateTime, Utc};
use qms_kernel::change_identification::ChangeScheme;
use qms_kernel::contract::{
    assess_contract, validate_contract, CompletenessDenominator, ContractError, ContractRecord,
    DataContract, FieldAnomalyKind, FieldKind, ReadinessGap, RequiredField,
};
use qms_kernel::responsibility::RiskLevel;
use serde_json::{json, Value};

fn at(value: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value)
        .expect("a valid timestamp")
        .with_timezone(&Utc)
}

fn contract() -> DataContract {
    DataContract {
        source_system: "LIMS".to_string(),
        dataset: "microbiological inspection results".to_string(),
        risk_level: RiskLevel::High,
        required_fields: vec![
            RequiredField {
                path: "sample_id".to_string(),
                kind: FieldKind::Text,
            },
            RequiredField {
                path: "result_value".to_string(),
                kind: FieldKind::Number,
            },
            RequiredField {
                path: "tested_at".to_string(),
                kind: FieldKind::Timestamp,
            },
        ],
        mapped_fields: [
            "sample_id",
            "result_value",
            "tested_at",
            "method",
            "analyst",
        ]
        .iter()
        .map(|field| field.to_string())
        .collect(),
        denominator: CompletenessDenominator::DeclaredRecords,
        minimum_completeness_bps: 9_000,
        max_age_seconds: Some(86_400),
        history_from: Some(at("2026-01-01T00:00:00Z")),
        history_to: None,
        version_scheme: ChangeScheme::SourceVersion,
    }
}

fn complete_payload() -> Value {
    json!({
        "sample_id": "S-1",
        "result_value": 12,
        "tested_at": "2026-12-01T08:00:00Z",
        "method": "ISO 6579",
        "analyst": "analyst@example.test",
    })
}

fn record(id: &str, payload: Value) -> ContractRecord {
    ContractRecord {
        source_record_id: id.to_string(),
        payload,
    }
}

fn assess(
    contract: &DataContract,
    records: &[ContractRecord],
    declared: Option<i64>,
) -> qms_kernel::contract::ContractAssessment {
    assess_contract(
        contract,
        records,
        declared,
        Some(at("2025-12-01T00:00:00Z")),
        Some(at("2026-12-01T00:00:00Z")),
    )
    .expect("a valid contract")
}

#[test]
fn a_contract_without_required_fields_or_a_mapped_surface_is_refused() {
    let mut no_required = contract();
    no_required.required_fields.clear();
    assert_eq!(
        validate_contract(&no_required),
        Err(ContractError::RequiredFieldsRequired)
    );

    let mut no_mapping = contract();
    no_mapping.mapped_fields.clear();
    assert_eq!(
        validate_contract(&no_mapping),
        Err(ContractError::MappedFieldsRequired)
    );

    let mut blank_path = contract();
    blank_path.required_fields[0].path = "  ".to_string();
    assert_eq!(
        validate_contract(&blank_path),
        Err(ContractError::FieldPathRequired)
    );

    let mut duplicated = contract();
    duplicated.required_fields.push(RequiredField {
        path: "sample_id".to_string(),
        kind: FieldKind::Text,
    });
    assert_eq!(
        validate_contract(&duplicated),
        Err(ContractError::FieldDuplicated {
            path: "sample_id".to_string()
        })
    );

    let mut unmapped_requirement = contract();
    unmapped_requirement.required_fields.push(RequiredField {
        path: "reviewer".to_string(),
        kind: FieldKind::Text,
    });
    assert_eq!(
        validate_contract(&unmapped_requirement),
        Err(ContractError::RequiredFieldNotMapped {
            path: "reviewer".to_string()
        })
    );

    let mut duplicated_mapping = contract();
    duplicated_mapping.mapped_fields.push("method".to_string());
    assert_eq!(
        validate_contract(&duplicated_mapping),
        Err(ContractError::MappedFieldDuplicated {
            path: "method".to_string()
        })
    );

    let mut blank_mapping = contract();
    blank_mapping.mapped_fields[0] = " ".to_string();
    assert_eq!(
        validate_contract(&blank_mapping),
        Err(ContractError::MappedFieldPathRequired)
    );

    let mut no_system = contract();
    no_system.source_system = " ".to_string();
    assert_eq!(
        validate_contract(&no_system),
        Err(ContractError::SourceSystemRequired)
    );

    let mut no_dataset = contract();
    no_dataset.dataset = String::new();
    assert_eq!(
        validate_contract(&no_dataset),
        Err(ContractError::DatasetRequired)
    );
}

#[test]
fn a_high_risk_contract_has_to_agree_a_sync_latency() {
    let mut no_latency = contract();
    no_latency.max_age_seconds = None;
    assert_eq!(
        validate_contract(&no_latency),
        Err(ContractError::LatencyRequired)
    );

    let mut zero_latency = contract();
    zero_latency.max_age_seconds = Some(0);
    assert_eq!(
        validate_contract(&zero_latency),
        Err(ContractError::LatencyInvalid { value: 0 })
    );

    // A low risk dataset may run without an agreed latency limit; it may not run
    // on a negative one.
    let mut low_risk = contract();
    low_risk.risk_level = RiskLevel::Low;
    low_risk.max_age_seconds = None;
    assert_eq!(validate_contract(&low_risk), Ok(()));

    low_risk.max_age_seconds = Some(-1);
    assert_eq!(
        validate_contract(&low_risk),
        Err(ContractError::LatencyInvalid { value: -1 })
    );
}

#[test]
fn a_completeness_threshold_outside_the_agreed_range_is_refused() {
    let mut zero = contract();
    zero.minimum_completeness_bps = 0;
    assert_eq!(
        validate_contract(&zero),
        Err(ContractError::CompletenessThresholdInvalid { value: 0 })
    );

    let mut above = contract();
    above.minimum_completeness_bps = 10_001;
    assert_eq!(
        validate_contract(&above),
        Err(ContractError::CompletenessThresholdInvalid { value: 10_001 })
    );

    let mut inverted = contract();
    inverted.history_to = Some(at("2025-12-31T00:00:00Z"));
    assert_eq!(
        validate_contract(&inverted),
        Err(ContractError::HistoryRangeInverted)
    );
}

#[test]
fn a_record_missing_a_required_field_is_an_anomaly_and_never_complete() {
    let mut payload = complete_payload();
    payload
        .as_object_mut()
        .expect("an object")
        .remove("sample_id");

    let result = assess(&contract(), &[record("REC-1", payload)], Some(1));

    assert_eq!(result.complete_records, 0);
    assert_eq!(result.field_anomalies.len(), 1);
    assert_eq!(result.field_anomalies[0].source_record_id, "REC-1");
    assert_eq!(result.field_anomalies[0].path, "sample_id");
    assert_eq!(result.field_anomalies[0].kind, FieldAnomalyKind::Missing);
    assert!(result
        .gaps
        .iter()
        .any(|gap| matches!(gap, ReadinessGap::FieldAnomalies { count: 1 })));
    assert!(!result.is_ready());
}

#[test]
fn an_empty_or_wrongly_typed_required_field_names_its_anomaly() {
    let mut empty_text = complete_payload();
    empty_text["sample_id"] = json!("   ");
    let mut wrong_number = complete_payload();
    wrong_number["result_value"] = json!("12");
    let mut wrong_timestamp = complete_payload();
    wrong_timestamp["tested_at"] = json!("last tuesday");

    let result = assess(
        &contract(),
        &[
            record("REC-EMPTY", empty_text),
            record("REC-NUMBER", wrong_number),
            record("REC-TIME", wrong_timestamp),
        ],
        Some(3),
    );

    assert_eq!(result.complete_records, 0);
    let kinds: Vec<(&str, &str, FieldAnomalyKind)> = result
        .field_anomalies
        .iter()
        .map(|anomaly| {
            (
                anomaly.source_record_id.as_str(),
                anomaly.path.as_str(),
                anomaly.kind,
            )
        })
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("REC-EMPTY", "sample_id", FieldAnomalyKind::Empty),
            ("REC-NUMBER", "result_value", FieldAnomalyKind::WrongType),
            ("REC-TIME", "tested_at", FieldAnomalyKind::WrongType),
        ]
    );
}

#[test]
fn completeness_is_measured_against_the_declared_denominator() {
    let contract = contract();

    // Three complete records out of four declared: the missing record is not
    // hidden by counting only what arrived.
    let result = assess(
        &contract,
        &[
            record("REC-1", complete_payload()),
            record("REC-2", complete_payload()),
            record("REC-3", complete_payload()),
        ],
        Some(4),
    );
    assert_eq!(result.denominator, Some(4));
    assert_eq!(result.assessed_records, 3);
    assert_eq!(result.complete_records, 3);
    assert_eq!(result.completeness_bps, Some(7_500));
    assert!(result.gaps.iter().any(|gap| matches!(
        gap,
        ReadinessGap::CompletenessBelowMinimum {
            completeness_bps: 7_500,
            minimum_bps: 9_000
        }
    )));
    assert!(!result.is_ready());

    // The same records against the ingested denominator are complete: this is
    // why the denominator has to be agreed instead of assumed.
    let mut ingested = contract.clone();
    ingested.denominator = CompletenessDenominator::IngestedRecords;
    let same = assess(
        &ingested,
        &[
            record("REC-1", complete_payload()),
            record("REC-2", complete_payload()),
            record("REC-3", complete_payload()),
        ],
        Some(4),
    );
    assert_eq!(same.denominator, Some(3));
    assert_eq!(same.completeness_bps, Some(10_000));
    assert!(same.is_ready(), "{:?}", same.gaps);
}

#[test]
fn without_a_denominator_no_ratio_is_claimed() {
    let contract = contract();

    let undeclared = assess(&contract, &[record("REC-1", complete_payload())], None);
    assert_eq!(undeclared.denominator, None);
    assert_eq!(undeclared.completeness_bps, None);
    assert!(undeclared
        .gaps
        .iter()
        .any(|gap| matches!(gap, ReadinessGap::DenominatorUnknown)));
    assert!(!undeclared.is_ready());

    let zero_declared = assess(&contract, &[record("REC-1", complete_payload())], Some(0));
    assert_eq!(zero_declared.completeness_bps, None);
    assert!(zero_declared
        .gaps
        .iter()
        .any(|gap| matches!(gap, ReadinessGap::DenominatorUnknown)));

    let mut ingested = contract.clone();
    ingested.denominator = CompletenessDenominator::IngestedRecords;
    let nothing = assess(&ingested, &[], Some(4));
    assert_eq!(nothing.denominator, None);
    assert_eq!(nothing.completeness_bps, None);
    assert!(nothing
        .gaps
        .iter()
        .any(|gap| matches!(gap, ReadinessGap::DenominatorUnknown)));
}

#[test]
fn a_payload_field_the_mapping_does_not_know_is_reported_as_unmapped() {
    let mut payload = complete_payload();
    payload["instrument_serial"] = json!("SN-99");
    payload["nested"] = json!({ "raw": "x" });

    let result = assess(&contract(), &[record("REC-1", payload)], Some(1));

    assert_eq!(
        result.unmapped_fields,
        vec!["instrument_serial".to_string(), "nested.raw".to_string()]
    );
    assert!(result.gaps.iter().any(|gap| matches!(
        gap,
        ReadinessGap::UnmappedFields { fields } if fields.len() == 2
    )));
    assert!(!result.is_ready());
}

#[test]
fn a_required_field_inside_an_array_must_be_present_in_every_element() {
    let mut array_contract = contract();
    array_contract.required_fields = vec![RequiredField {
        path: "results[].value".to_string(),
        kind: FieldKind::Number,
    }];
    array_contract.mapped_fields = vec!["results[].value".to_string()];

    let mut payload = json!({
        "results": [
            { "value": 12 },
            { "value": null },
            { "unit": "cfu_per_25g" }
        ]
    });
    assert!(payload.is_object());

    let result = assess(
        &array_contract,
        &[record("REC-1", payload.clone())],
        Some(1),
    );
    assert_eq!(result.field_anomalies.len(), 2);
    assert!(result
        .field_anomalies
        .iter()
        .all(|anomaly| anomaly.path == "results[].value"));
    assert_eq!(result.complete_records, 0);

    // An empty array does not satisfy a required field either.
    payload["results"] = json!([]);
    let empty = assess(&array_contract, &[record("REC-2", payload)], Some(1));
    assert_eq!(empty.field_anomalies.len(), 1);
    assert_eq!(empty.field_anomalies[0].kind, FieldAnomalyKind::Missing);
}

#[test]
fn history_the_data_does_not_cover_is_a_gap() {
    let contract = contract();

    let covered = assess_contract(
        &contract,
        &[record("REC-1", complete_payload())],
        Some(1),
        Some(at("2025-12-01T00:00:00Z")),
        Some(at("2026-12-01T00:00:00Z")),
    )
    .expect("a valid contract");
    assert!(covered.is_ready(), "{:?}", covered.gaps);

    let too_late = assess_contract(
        &contract,
        &[record("REC-1", complete_payload())],
        Some(1),
        Some(at("2026-06-01T00:00:00Z")),
        Some(at("2026-12-01T00:00:00Z")),
    )
    .expect("a valid contract");
    assert!(too_late.gaps.iter().any(|gap| matches!(
        gap,
        ReadinessGap::HistoryNotCovered {
            required_from,
            covered_from: Some(_),
            ..
        } if *required_from == at("2026-01-01T00:00:00Z")
    )));
    assert!(!too_late.is_ready());

    let never = assess_contract(
        &contract,
        &[record("REC-1", complete_payload())],
        Some(1),
        None,
        None,
    )
    .expect("a valid contract");
    assert!(never.gaps.iter().any(|gap| matches!(
        gap,
        ReadinessGap::HistoryNotCovered {
            covered_from: None,
            ..
        }
    )));
}

#[test]
fn a_history_range_with_an_end_must_be_covered_on_both_sides() {
    let mut contract = contract();
    contract.history_to = Some(at("2026-11-01T00:00:00Z"));

    let short = assess_contract(
        &contract,
        &[record("REC-1", complete_payload())],
        Some(1),
        Some(at("2025-12-01T00:00:00Z")),
        Some(at("2026-10-01T00:00:00Z")),
    )
    .expect("a valid contract");
    assert!(!short.is_ready());

    let full = assess_contract(
        &contract,
        &[record("REC-1", complete_payload())],
        Some(1),
        Some(at("2025-12-01T00:00:00Z")),
        Some(at("2026-12-01T00:00:00Z")),
    )
    .expect("a valid contract");
    assert!(full.is_ready(), "{:?}", full.gaps);
}

#[test]
fn an_invalid_contract_is_never_assessed() {
    let mut broken = contract();
    broken.required_fields.clear();
    assert_eq!(
        assess_contract(&broken, &[], Some(0), None, None),
        Err(ContractError::RequiredFieldsRequired)
    );
}

#[test]
fn field_kinds_and_denominators_have_to_be_ones_the_platform_knows() {
    assert_eq!(FieldKind::parse("TEXT"), Some(FieldKind::Text));
    assert_eq!(FieldKind::parse("NUMBER"), Some(FieldKind::Number));
    assert_eq!(FieldKind::parse("TIMESTAMP"), Some(FieldKind::Timestamp));
    assert_eq!(FieldKind::parse("BOOLEAN"), Some(FieldKind::Boolean));
    assert_eq!(FieldKind::parse("DATE"), None);

    assert_eq!(
        CompletenessDenominator::parse("DECLARED_RECORDS"),
        Some(CompletenessDenominator::DeclaredRecords)
    );
    assert_eq!(
        CompletenessDenominator::parse("INGESTED_RECORDS"),
        Some(CompletenessDenominator::IngestedRecords)
    );
    assert_eq!(CompletenessDenominator::parse("WHATEVER"), None);
}
