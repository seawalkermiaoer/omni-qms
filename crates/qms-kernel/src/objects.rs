//! The 14 logical objects of the current model and their contracts.
//!
//! Final plan section 8: the logical model has exactly fourteen objects. This
//! module registers all fourteen and states honestly which of them have an
//! implemented workflow in this backend slice and which are registered only.

use serde_json::{json, Value};

/// Whether a registered object has a working workflow in this build.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkflowStatus {
    Implemented,
    RegisteredOnly,
}

impl WorkflowStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            WorkflowStatus::Implemented => "IMPLEMENTED",
            WorkflowStatus::RegisteredOnly => "REGISTERED_ONLY",
        }
    }
}

/// The contract of one logical object.
#[derive(Clone, Copy, Debug)]
pub struct ObjectContract {
    pub name: &'static str,
    pub version: &'static str,
    pub description: &'static str,
    pub source_systems: &'static [&'static str],
    pub states: &'static [&'static str],
    pub initial_state: &'static str,
    pub transitions: &'static [(&'static str, &'static str)],
    pub required_fields: &'static [&'static str],
    pub traits: &'static [&'static str],
    pub workflow_status: WorkflowStatus,
    pub schema: fn() -> Value,
}

/// The fourteen object names, in registry order.
pub const OBJECT_NAMES: [&str; 14] = [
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
];

const ALL_SOURCE_SYSTEMS: &[&str] = &["ERP", "MES", "LIMS", "WMS", "DMS", "HR", "LMS", "OA"];

fn build_schema(required: &[&str]) -> Value {
    let mut properties = serde_json::Map::new();
    for field in required {
        properties.insert(
            (*field).to_string(),
            json!({ "type": "string", "minLength": 1 }),
        );
    }
    json!({
        "type": "object",
        "required": required,
        "properties": properties,
        "additionalProperties": false
    })
}

macro_rules! schema_fn {
    ($fname:ident, $($field:literal),+ $(,)?) => {
        fn $fname() -> Value {
            build_schema(&[$($field),+])
        }
    };
}

schema_fn!(
    schema_quality_event,
    "title",
    "severity",
    "site_id",
    "status",
    "origin"
);
schema_fn!(
    schema_containment_action,
    "action_type",
    "hold_reason",
    "target_source_system",
    "target_ref",
    "status"
);
schema_fn!(
    schema_problem_solving,
    "title",
    "root_cause",
    "criteria",
    "metric",
    "status"
);
schema_fn!(schema_recall_case, "recall_level", "scope", "status");
schema_fn!(schema_change_control, "title", "change_type", "status");
schema_fn!(
    schema_controlled_document,
    "doc_no",
    "title",
    "version",
    "status",
    "category"
);
schema_fn!(
    schema_training_record,
    "employee_ref",
    "course_ref",
    "status"
);
schema_fn!(schema_risk_item, "title", "category", "severity", "status");
schema_fn!(
    schema_inspection_spec,
    "spec_no",
    "test_code",
    "version",
    "status"
);
schema_fn!(schema_audit_case, "title", "scope", "status");
schema_fn!(
    schema_compliance_party,
    "party_name",
    "party_type",
    "status"
);
schema_fn!(schema_product_reference, "product_ref", "name", "status");
schema_fn!(schema_lot_genealogy, "lot_ref", "product_ref", "status");
schema_fn!(
    schema_evidence_snapshot,
    "object_type",
    "object_id",
    "payload_hash"
);

const REGISTRY: [ObjectContract; 14] = [
    ObjectContract {
        name: "QualityEvent",
        version: "1.0.0",
        description: "A quality event raised from a source fact, a deterministic rule or an \
agent draft.",
        source_systems: ALL_SOURCE_SYSTEMS,
        states: &[
            "AI_DRAFTED",
            "OPEN",
            "CONTAINMENT_IN_PROGRESS",
            "INVESTIGATION",
            "CAPA_IN_PROGRESS",
            "EFFECTIVENESS_REVIEW",
            "CLOSED",
            "CANCELLED",
        ],
        initial_state: "AI_DRAFTED",
        transitions: &[
            ("AI_DRAFTED", "OPEN"),
            ("OPEN", "CONTAINMENT_IN_PROGRESS"),
            ("OPEN", "INVESTIGATION"),
            ("OPEN", "CANCELLED"),
            ("CONTAINMENT_IN_PROGRESS", "INVESTIGATION"),
            ("INVESTIGATION", "CAPA_IN_PROGRESS"),
            ("CAPA_IN_PROGRESS", "EFFECTIVENESS_REVIEW"),
            ("EFFECTIVENESS_REVIEW", "CLOSED"),
            ("EFFECTIVENESS_REVIEW", "INVESTIGATION"),
        ],
        required_fields: &["title", "severity", "site_id", "status", "origin"],
        traits: &["food.temperature_excursion", "food.inspection_result"],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_quality_event,
    },
    ObjectContract {
        name: "ContainmentAction",
        version: "1.0.0",
        description: "An authorized containment command with pending / acknowledged / verified / \
failed states.",
        source_systems: &["WMS", "MES", "ERP"],
        states: &["PENDING", "ACKNOWLEDGED", "VERIFIED", "FAILED", "RELEASED"],
        initial_state: "PENDING",
        transitions: &[
            ("PENDING", "ACKNOWLEDGED"),
            ("PENDING", "FAILED"),
            ("ACKNOWLEDGED", "VERIFIED"),
            ("ACKNOWLEDGED", "FAILED"),
            ("VERIFIED", "RELEASED"),
        ],
        required_fields: &[
            "action_type",
            "hold_reason",
            "target_source_system",
            "target_ref",
            "status",
        ],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_containment_action,
    },
    ObjectContract {
        name: "ProblemSolving",
        version: "1.0.0",
        description: "Investigation and CAPA, including criteria, observation window, evidence \
and an independent reviewer.",
        source_systems: &["LIMS", "MES", "DMS"],
        states: &[
            "OPEN",
            "IN_PROGRESS",
            "EFFECTIVENESS_REVIEW",
            "EFFECTIVE",
            "INEFFECTIVE",
            "REOPENED",
            "CLOSED",
        ],
        initial_state: "OPEN",
        transitions: &[
            ("OPEN", "IN_PROGRESS"),
            ("IN_PROGRESS", "EFFECTIVENESS_REVIEW"),
            ("EFFECTIVENESS_REVIEW", "EFFECTIVE"),
            ("EFFECTIVENESS_REVIEW", "INEFFECTIVE"),
            ("INEFFECTIVE", "REOPENED"),
            ("EFFECTIVE", "CLOSED"),
        ],
        required_fields: &["title", "root_cause", "criteria", "metric", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_problem_solving,
    },
    ObjectContract {
        name: "RecallCase",
        version: "1.0.0",
        description: "Recall coordination with mutually exclusive, balancing lot quantities.",
        source_systems: &["WMS", "ERP", "DMS"],
        states: &["OPEN", "IN_PROGRESS", "CLOSED"],
        initial_state: "OPEN",
        transitions: &[("OPEN", "IN_PROGRESS"), ("IN_PROGRESS", "CLOSED")],
        required_fields: &["recall_level", "scope", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_recall_case,
    },
    ObjectContract {
        name: "ChangeControl",
        version: "1.0.0",
        description: "Change control. Registered in the model; no workflow is implemented in \
this slice.",
        source_systems: &["DMS", "MES", "ERP"],
        states: &["DRAFT", "UNDER_REVIEW", "APPROVED", "EFFECTIVE", "CLOSED"],
        initial_state: "DRAFT",
        transitions: &[
            ("DRAFT", "UNDER_REVIEW"),
            ("UNDER_REVIEW", "APPROVED"),
            ("APPROVED", "EFFECTIVE"),
            ("EFFECTIVE", "CLOSED"),
        ],
        required_fields: &["title", "change_type", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_change_control,
    },
    ObjectContract {
        name: "ControlledDocument",
        version: "1.0.0",
        description: "A controlled document version that citations resolve against.",
        source_systems: &["DMS"],
        states: &["DRAFT", "EFFECTIVE", "SUPERSEDED", "OBSOLETE"],
        initial_state: "DRAFT",
        transitions: &[
            ("DRAFT", "EFFECTIVE"),
            ("EFFECTIVE", "SUPERSEDED"),
            ("SUPERSEDED", "OBSOLETE"),
        ],
        required_fields: &["doc_no", "title", "version", "status", "category"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_controlled_document,
    },
    ObjectContract {
        name: "TrainingRecord",
        version: "1.0.0",
        description: "Employee qualification. Distinct from document effectiveness. Registered \
only in this slice.",
        source_systems: &["LMS", "HR"],
        states: &["ASSIGNED", "IN_PROGRESS", "QUALIFIED", "EXPIRED", "REVOKED"],
        initial_state: "ASSIGNED",
        transitions: &[
            ("ASSIGNED", "IN_PROGRESS"),
            ("IN_PROGRESS", "QUALIFIED"),
            ("QUALIFIED", "EXPIRED"),
            ("QUALIFIED", "REVOKED"),
        ],
        required_fields: &["employee_ref", "course_ref", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_training_record,
    },
    ObjectContract {
        name: "RiskItem",
        version: "1.0.0",
        description: "A risk item. Registered only in this slice.",
        source_systems: &["DMS", "MES"],
        states: &["IDENTIFIED", "ASSESSED", "MITIGATED", "ACCEPTED", "CLOSED"],
        initial_state: "IDENTIFIED",
        transitions: &[
            ("IDENTIFIED", "ASSESSED"),
            ("ASSESSED", "MITIGATED"),
            ("ASSESSED", "ACCEPTED"),
            ("MITIGATED", "CLOSED"),
            ("ACCEPTED", "CLOSED"),
        ],
        required_fields: &["title", "category", "severity", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_risk_item,
    },
    ObjectContract {
        name: "InspectionSpec",
        version: "1.0.0",
        description: "An inspection specification and its required tests. Registered only in \
this slice.",
        source_systems: &["LIMS", "DMS"],
        states: &["DRAFT", "EFFECTIVE", "SUPERSEDED"],
        initial_state: "DRAFT",
        transitions: &[("DRAFT", "EFFECTIVE"), ("EFFECTIVE", "SUPERSEDED")],
        required_fields: &["spec_no", "test_code", "version", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_inspection_spec,
    },
    ObjectContract {
        name: "AuditCase",
        version: "1.0.0",
        description: "An internal or supplier audit case. Registered only in this slice.",
        source_systems: &["DMS", "OA"],
        states: &["PLANNED", "IN_PROGRESS", "REPORTED", "CLOSED"],
        initial_state: "PLANNED",
        transitions: &[
            ("PLANNED", "IN_PROGRESS"),
            ("IN_PROGRESS", "REPORTED"),
            ("REPORTED", "CLOSED"),
        ],
        required_fields: &["title", "scope", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_audit_case,
    },
    ObjectContract {
        name: "ComplianceParty",
        version: "1.0.0",
        description: "A supplier, customer or regulator party. Registered only in this slice.",
        source_systems: &["ERP", "OA"],
        states: &["ACTIVE", "SUSPENDED", "RETIRED"],
        initial_state: "ACTIVE",
        transitions: &[
            ("ACTIVE", "SUSPENDED"),
            ("SUSPENDED", "ACTIVE"),
            ("ACTIVE", "RETIRED"),
        ],
        required_fields: &["party_name", "party_type", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_compliance_party,
    },
    ObjectContract {
        name: "ProductReference",
        version: "1.0.0",
        description: "A product reference owned by the source system. Registered only in this \
slice.",
        source_systems: &["ERP", "MES"],
        states: &["ACTIVE", "RETIRED"],
        initial_state: "ACTIVE",
        transitions: &[("ACTIVE", "RETIRED")],
        required_fields: &["product_ref", "name", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_product_reference,
    },
    ObjectContract {
        name: "LotGenealogy",
        version: "1.0.0",
        description: "Lot genealogy owned by the source system. Registered only in this slice.",
        source_systems: &["MES", "WMS", "ERP"],
        states: &["ACTIVE", "CONSUMED", "RETIRED"],
        initial_state: "ACTIVE",
        transitions: &[("ACTIVE", "CONSUMED"), ("CONSUMED", "RETIRED")],
        required_fields: &["lot_ref", "product_ref", "status"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_lot_genealogy,
    },
    ObjectContract {
        name: "EvidenceSnapshot",
        version: "1.0.0",
        description: "An immutable, versioned evidence snapshot captured at signing time.",
        source_systems: ALL_SOURCE_SYSTEMS,
        states: &["CAPTURED", "SUPERSEDED"],
        initial_state: "CAPTURED",
        transitions: &[("CAPTURED", "SUPERSEDED")],
        required_fields: &["object_type", "object_id", "payload_hash"],
        traits: &[],
        workflow_status: WorkflowStatus::Implemented,
        schema: schema_evidence_snapshot,
    },
];

/// The full 14-object registry.
pub fn registry() -> &'static [ObjectContract] {
    &REGISTRY
}

/// Looks up a single object contract by name.
pub fn contract(name: &str) -> Option<&'static ObjectContract> {
    REGISTRY.iter().find(|entry| entry.name == name)
}
