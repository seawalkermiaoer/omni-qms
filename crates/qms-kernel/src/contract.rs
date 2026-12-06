//! Final plan section 3 items 3 and 8: the source data contract and the
//! readiness diagnostic.
//!
//! A dataset may only carry a quality decision when the tenant has agreed what
//! a record must contain, what the completeness denominator is, how fresh the
//! data has to be for the risk level of the dataset and how far back history
//! has to reach. The diagnostic then measures the ingested records against that
//! contract and reports field anomalies, unmapped fields and the failure
//! samples behind them instead of quietly accepting whatever arrived.

use std::collections::BTreeSet;
use std::fmt;

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::change_identification::ChangeScheme;
use crate::responsibility::RiskLevel;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Number,
    Timestamp,
    Boolean,
}

impl FieldKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FieldKind::Text => "TEXT",
            FieldKind::Number => "NUMBER",
            FieldKind::Timestamp => "TIMESTAMP",
            FieldKind::Boolean => "BOOLEAN",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "TEXT" => Some(FieldKind::Text),
            "NUMBER" => Some(FieldKind::Number),
            "TIMESTAMP" => Some(FieldKind::Timestamp),
            "BOOLEAN" => Some(FieldKind::Boolean),
            _ => None,
        }
    }
}

/// A payload path a record must carry, with the type it must hold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RequiredField {
    pub path: String,
    pub kind: FieldKind,
}

/// What the completeness ratio is divided by. Counting only what arrived would
/// turn a lost record into a perfect score.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletenessDenominator {
    DeclaredRecords,
    IngestedRecords,
}

impl CompletenessDenominator {
    pub fn as_str(self) -> &'static str {
        match self {
            CompletenessDenominator::DeclaredRecords => "DECLARED_RECORDS",
            CompletenessDenominator::IngestedRecords => "INGESTED_RECORDS",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "DECLARED_RECORDS" => Some(CompletenessDenominator::DeclaredRecords),
            "INGESTED_RECORDS" => Some(CompletenessDenominator::IngestedRecords),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataContract {
    pub source_system: String,
    pub dataset: String,
    pub risk_level: RiskLevel,
    pub required_fields: Vec<RequiredField>,
    /// Every payload path the mapping is able to explain.
    pub mapped_fields: Vec<String>,
    pub denominator: CompletenessDenominator,
    /// The agreed minimum completeness in basis points (10_000 = 100%).
    pub minimum_completeness_bps: i64,
    /// The risk related synchronisation latency. A high risk dataset may not
    /// run on an unagreed default.
    pub max_age_seconds: Option<i64>,
    pub history_from: Option<DateTime<Utc>>,
    pub history_to: Option<DateTime<Utc>>,
    /// How the source system identifies that a record changed. A system that
    /// reports no version has to declare `PAYLOAD_DIGEST` before the platform
    /// accepts a record without a version.
    pub version_scheme: ChangeScheme,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContractError {
    SourceSystemRequired,
    DatasetRequired,
    RiskLevelInvalid(String),
    RequiredFieldsRequired,
    FieldPathRequired,
    FieldKindInvalid(String),
    FieldDuplicated { path: String },
    MappedFieldsRequired,
    MappedFieldPathRequired,
    MappedFieldDuplicated { path: String },
    RequiredFieldNotMapped { path: String },
    DenominatorInvalid(String),
    CompletenessThresholdInvalid { value: i64 },
    LatencyRequired,
    LatencyInvalid { value: i64 },
    HistoryRangeInverted,
    VersionSchemeInvalid(String),
}

impl ContractError {
    pub fn code(&self) -> &'static str {
        match self {
            ContractError::SourceSystemRequired => "CONTRACT_SOURCE_SYSTEM_REQUIRED",
            ContractError::DatasetRequired => "CONTRACT_DATASET_REQUIRED",
            ContractError::RiskLevelInvalid(_) => "CONTRACT_RISK_LEVEL_INVALID",
            ContractError::RequiredFieldsRequired => "CONTRACT_REQUIRED_FIELDS_REQUIRED",
            ContractError::FieldPathRequired => "CONTRACT_FIELD_PATH_REQUIRED",
            ContractError::FieldKindInvalid(_) => "CONTRACT_FIELD_KIND_INVALID",
            ContractError::FieldDuplicated { .. } => "CONTRACT_FIELD_DUPLICATED",
            ContractError::MappedFieldsRequired => "CONTRACT_MAPPED_FIELDS_REQUIRED",
            ContractError::MappedFieldPathRequired => "CONTRACT_MAPPED_FIELD_PATH_REQUIRED",
            ContractError::MappedFieldDuplicated { .. } => "CONTRACT_MAPPED_FIELD_DUPLICATED",
            ContractError::RequiredFieldNotMapped { .. } => "CONTRACT_REQUIRED_FIELD_NOT_MAPPED",
            ContractError::DenominatorInvalid(_) => "CONTRACT_DENOMINATOR_INVALID",
            ContractError::CompletenessThresholdInvalid { .. } => {
                "CONTRACT_COMPLETENESS_THRESHOLD_INVALID"
            }
            ContractError::LatencyRequired => "CONTRACT_LATENCY_REQUIRED",
            ContractError::LatencyInvalid { .. } => "CONTRACT_LATENCY_INVALID",
            ContractError::HistoryRangeInverted => "CONTRACT_HISTORY_RANGE_INVERTED",
            ContractError::VersionSchemeInvalid(_) => "CONTRACT_VERSION_SCHEME_INVALID",
        }
    }

    pub fn message(&self) -> String {
        match self {
            ContractError::SourceSystemRequired => {
                "the source system of a data contract is required".to_string()
            }
            ContractError::DatasetRequired => {
                "the dataset of a data contract is required".to_string()
            }
            ContractError::RiskLevelInvalid(value) => {
                format!("`{value}` is not a risk level (LOW, MEDIUM, HIGH, CRITICAL)")
            }
            ContractError::RequiredFieldsRequired => {
                "a data contract has to name at least one required field".to_string()
            }
            ContractError::FieldPathRequired => {
                "the path of a required field may not be blank".to_string()
            }
            ContractError::FieldKindInvalid(value) => {
                format!("`{value}` is not a field kind (TEXT, NUMBER, TIMESTAMP, BOOLEAN)")
            }
            ContractError::FieldDuplicated { path } => {
                format!("required field `{path}` is declared more than once")
            }
            ContractError::MappedFieldsRequired => {
                "a data contract has to name the payload fields its mapping explains".to_string()
            }
            ContractError::MappedFieldPathRequired => {
                "the path of a mapped field may not be blank".to_string()
            }
            ContractError::MappedFieldDuplicated { path } => {
                format!("mapped field `{path}` is declared more than once")
            }
            ContractError::RequiredFieldNotMapped { path } => format!(
                "required field `{path}` is not part of the mapped fields, so it could never be \
                 satisfied"
            ),
            ContractError::DenominatorInvalid(value) => format!(
                "`{value}` is not a completeness denominator (DECLARED_RECORDS, INGESTED_RECORDS)"
            ),
            ContractError::CompletenessThresholdInvalid { value } => format!(
                "the minimum completeness has to be between 1 and 10000 basis points, got {value}"
            ),
            ContractError::LatencyRequired => {
                "a high risk dataset has to agree a synchronisation latency".to_string()
            }
            ContractError::LatencyInvalid { value } => {
                format!("the synchronisation latency has to be positive, got {value}")
            }
            ContractError::HistoryRangeInverted => {
                "the historical range has to start before it ends".to_string()
            }
            ContractError::VersionSchemeInvalid(value) => {
                format!("`{value}` is not a version scheme (SOURCE_VERSION, PAYLOAD_DIGEST)")
            }
        }
    }
}

impl fmt::Display for ContractError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code(), self.message())
    }
}

impl std::error::Error for ContractError {}

pub fn validate_contract(contract: &DataContract) -> Result<(), ContractError> {
    if contract.source_system.trim().is_empty() {
        return Err(ContractError::SourceSystemRequired);
    }
    if contract.dataset.trim().is_empty() {
        return Err(ContractError::DatasetRequired);
    }
    if contract.required_fields.is_empty() {
        return Err(ContractError::RequiredFieldsRequired);
    }
    if contract.mapped_fields.is_empty() {
        return Err(ContractError::MappedFieldsRequired);
    }

    let mut mapped = BTreeSet::new();
    for path in &contract.mapped_fields {
        if path.trim().is_empty() {
            return Err(ContractError::MappedFieldPathRequired);
        }
        if !mapped.insert(path.clone()) {
            return Err(ContractError::MappedFieldDuplicated { path: path.clone() });
        }
    }

    let mut required = BTreeSet::new();
    for field in &contract.required_fields {
        if field.path.trim().is_empty() {
            return Err(ContractError::FieldPathRequired);
        }
        if !required.insert(field.path.clone()) {
            return Err(ContractError::FieldDuplicated {
                path: field.path.clone(),
            });
        }
        if !mapped.contains(&field.path) {
            return Err(ContractError::RequiredFieldNotMapped {
                path: field.path.clone(),
            });
        }
    }

    if !(1..=10_000).contains(&contract.minimum_completeness_bps) {
        return Err(ContractError::CompletenessThresholdInvalid {
            value: contract.minimum_completeness_bps,
        });
    }

    match contract.max_age_seconds {
        Some(seconds) if seconds <= 0 => {
            return Err(ContractError::LatencyInvalid { value: seconds })
        }
        Some(_) => {}
        None if contract.risk_level.is_high_risk() => return Err(ContractError::LatencyRequired),
        None => {}
    }

    if let Some(to) = contract.history_to {
        match contract.history_from {
            None => return Err(ContractError::HistoryRangeInverted),
            Some(from) if to < from => return Err(ContractError::HistoryRangeInverted),
            Some(_) => {}
        }
    }

    Ok(())
}

/// One ingested record as the diagnostic sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractRecord {
    pub source_record_id: String,
    pub payload: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldAnomalyKind {
    Missing,
    Empty,
    WrongType,
}

impl FieldAnomalyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FieldAnomalyKind::Missing => "MISSING",
            FieldAnomalyKind::Empty => "EMPTY",
            FieldAnomalyKind::WrongType => "WRONG_TYPE",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldAnomaly {
    pub source_record_id: String,
    pub path: String,
    pub kind: FieldAnomalyKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadinessGap {
    DenominatorUnknown,
    CompletenessBelowMinimum {
        completeness_bps: i64,
        minimum_bps: i64,
    },
    FieldAnomalies {
        count: i64,
    },
    UnmappedFields {
        fields: Vec<String>,
    },
    HistoryNotCovered {
        required_from: DateTime<Utc>,
        required_to: Option<DateTime<Utc>>,
        covered_from: Option<DateTime<Utc>>,
        covered_to: Option<DateTime<Utc>>,
    },
}

impl ReadinessGap {
    pub fn code(&self) -> &'static str {
        match self {
            ReadinessGap::DenominatorUnknown => "DENOMINATOR_UNKNOWN",
            ReadinessGap::CompletenessBelowMinimum { .. } => "COMPLETENESS_BELOW_MINIMUM",
            ReadinessGap::FieldAnomalies { .. } => "FIELD_ANOMALIES",
            ReadinessGap::UnmappedFields { .. } => "UNMAPPED_FIELDS",
            ReadinessGap::HistoryNotCovered { .. } => "HISTORY_NOT_COVERED",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContractAssessment {
    pub denominator_basis: CompletenessDenominator,
    pub denominator: Option<i64>,
    pub assessed_records: i64,
    pub complete_records: i64,
    pub completeness_bps: Option<i64>,
    pub field_anomalies: Vec<FieldAnomaly>,
    pub unmapped_fields: Vec<String>,
    pub gaps: Vec<ReadinessGap>,
}

impl ContractAssessment {
    pub fn is_ready(&self) -> bool {
        self.gaps.is_empty()
    }
}

fn resolve<'a>(value: &'a Value, segments: &[&str], out: &mut Vec<Option<&'a Value>>) {
    let Some((head, rest)) = segments.split_first() else {
        out.push(Some(value));
        return;
    };

    match head.strip_suffix("[]") {
        Some(key) => match value.get(key) {
            Some(Value::Array(items)) if !items.is_empty() => {
                for item in items {
                    resolve(item, rest, out);
                }
            }
            _ => out.push(None),
        },
        None => match value.get(head) {
            Some(next) => resolve(next, rest, out),
            None => out.push(None),
        },
    }
}

fn collect_paths(value: &Value, prefix: &str, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(map) => {
            if map.is_empty() && !prefix.is_empty() {
                out.insert(prefix.to_string());
                return;
            }
            for (key, child) in map {
                let path = if prefix.is_empty() {
                    key.clone()
                } else {
                    format!("{prefix}.{key}")
                };
                collect_paths(child, &path, out);
            }
        }
        Value::Array(items) => {
            let path = if prefix.is_empty() {
                "[]".to_string()
            } else {
                format!("{prefix}[]")
            };
            if items.is_empty() {
                out.insert(path);
                return;
            }
            for item in items {
                collect_paths(item, &path, out);
            }
        }
        _ => {
            if !prefix.is_empty() {
                out.insert(prefix.to_string());
            }
        }
    }
}

fn kind_anomaly(kind: FieldKind, value: &Value) -> Option<FieldAnomalyKind> {
    match (kind, value) {
        (FieldKind::Text, Value::String(text)) => {
            if text.trim().is_empty() {
                Some(FieldAnomalyKind::Empty)
            } else {
                None
            }
        }
        (FieldKind::Text, _) => Some(FieldAnomalyKind::WrongType),
        (FieldKind::Number, Value::Number(_)) => None,
        (FieldKind::Number, _) => Some(FieldAnomalyKind::WrongType),
        (FieldKind::Boolean, Value::Bool(_)) => None,
        (FieldKind::Boolean, _) => Some(FieldAnomalyKind::WrongType),
        (FieldKind::Timestamp, Value::String(text)) => {
            if DateTime::parse_from_rfc3339(text).is_ok() {
                None
            } else {
                Some(FieldAnomalyKind::WrongType)
            }
        }
        (FieldKind::Timestamp, _) => Some(FieldAnomalyKind::WrongType),
    }
}

/// Measures ingested records against an agreed data contract.
///
/// `declared_record_count` is the denominator when the contract divides by what
/// the run declared; `covered_from` and `covered_to` are the range the ingested
/// data actually spans.
pub fn assess_contract(
    contract: &DataContract,
    records: &[ContractRecord],
    declared_record_count: Option<i64>,
    covered_from: Option<DateTime<Utc>>,
    covered_to: Option<DateTime<Utc>>,
) -> Result<ContractAssessment, ContractError> {
    validate_contract(contract)?;

    let mut field_anomalies = Vec::new();
    let mut unmapped: BTreeSet<String> = BTreeSet::new();
    let mut complete_records = 0i64;

    for record in records {
        let mut anomalies = 0usize;

        for field in &contract.required_fields {
            let segments: Vec<&str> = field.path.split('.').collect();
            let mut resolved = Vec::new();
            resolve(&record.payload, &segments, &mut resolved);

            if resolved.is_empty() {
                field_anomalies.push(FieldAnomaly {
                    source_record_id: record.source_record_id.clone(),
                    path: field.path.clone(),
                    kind: FieldAnomalyKind::Missing,
                });
                anomalies += 1;
                continue;
            }

            for value in resolved {
                let kind = match value {
                    None | Some(Value::Null) => FieldAnomalyKind::Missing,
                    Some(value) => match kind_anomaly(field.kind, value) {
                        Some(kind) => kind,
                        None => continue,
                    },
                };
                field_anomalies.push(FieldAnomaly {
                    source_record_id: record.source_record_id.clone(),
                    path: field.path.clone(),
                    kind,
                });
                anomalies += 1;
            }
        }

        let mut paths = BTreeSet::new();
        collect_paths(&record.payload, "", &mut paths);
        for path in paths {
            if !contract.mapped_fields.iter().any(|mapped| mapped == &path) {
                unmapped.insert(path);
            }
        }

        if anomalies == 0 {
            complete_records += 1;
        }
    }

    let denominator = match contract.denominator {
        CompletenessDenominator::DeclaredRecords => {
            declared_record_count.filter(|count| *count > 0)
        }
        CompletenessDenominator::IngestedRecords => {
            let count = records.len() as i64;
            (count > 0).then_some(count)
        }
    };
    let completeness_bps =
        denominator.map(|denominator| ((complete_records * 10_000) / denominator).min(10_000));

    let mut gaps = Vec::new();
    if denominator.is_none() {
        gaps.push(ReadinessGap::DenominatorUnknown);
    }
    if let Some(completeness_bps) = completeness_bps {
        if completeness_bps < contract.minimum_completeness_bps {
            gaps.push(ReadinessGap::CompletenessBelowMinimum {
                completeness_bps,
                minimum_bps: contract.minimum_completeness_bps,
            });
        }
    }
    if !field_anomalies.is_empty() {
        gaps.push(ReadinessGap::FieldAnomalies {
            count: field_anomalies.len() as i64,
        });
    }
    if !unmapped.is_empty() {
        gaps.push(ReadinessGap::UnmappedFields {
            fields: unmapped.iter().cloned().collect(),
        });
    }
    if let Some(required_from) = contract.history_from {
        let start_covered = covered_from.is_some_and(|from| from <= required_from);
        let end_covered = match contract.history_to {
            Some(required_to) => covered_to.is_some_and(|to| to >= required_to),
            None => true,
        };
        if !(start_covered && end_covered) {
            gaps.push(ReadinessGap::HistoryNotCovered {
                required_from,
                required_to: contract.history_to,
                covered_from,
                covered_to,
            });
        }
    }

    Ok(ContractAssessment {
        denominator_basis: contract.denominator,
        denominator,
        assessed_records: records.len() as i64,
        complete_records,
        completeness_bps,
        field_anomalies,
        unmapped_fields: unmapped.into_iter().collect(),
        gaps,
    })
}
