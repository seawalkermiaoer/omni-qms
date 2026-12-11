//! The published contract document.
//!
//! Final plan section 4: the object contract must fix a versioned JSON Schema,
//! an OpenAPI document, the state machine and the traits. The document is
//! generated from the same kernel registry that the service enforces, so it
//! cannot drift from the running behaviour.

use serde_json::{json, Map, Value};

use qms_kernel::objects;

/// One documented operation of the HTTP surface.
struct RouteDoc {
    path: &'static str,
    method: &'static str,
    tag: &'static str,
    summary: &'static str,
    path_params: &'static [&'static str],
    request_body: bool,
}

const ROUTES: &[RouteDoc] = &[
    RouteDoc {
        path: "/auth/login",
        method: "post",
        tag: "identity",
        summary: "Human login that returns an opaque session token",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/auth/me",
        method: "get",
        tag: "identity",
        summary: "The authenticated server-side actor and tenant",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/actors/{id}/site-scope",
        method: "post",
        tag: "identity",
        summary: "Sets the sites an actor may touch; audited and refused for a scoped caller",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/contracts/objects/{name}",
        method: "get",
        tag: "contracts",
        summary: "One of the fourteen registered object contracts",
        path_params: &["name"],
        request_body: false,
    },
    RouteDoc {
        path: "/documents",
        method: "get",
        tag: "documents",
        summary: "Controlled documents visible to the tenant",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/documents/{id}",
        method: "get",
        tag: "documents",
        summary: "One controlled document version",
        path_params: &["id"],
        request_body: false,
    },
    RouteDoc {
        path: "/source-records",
        method: "post",
        tag: "source",
        summary: "Records a source-system fact",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/source-records",
        method: "get",
        tag: "source",
        summary: "Lists source-system facts",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/source-records/{id}",
        method: "get",
        tag: "source",
        summary: "One source-system fact with its version history",
        path_params: &["id"],
        request_body: false,
    },
    RouteDoc {
        path: "/source-records/{id}/corrections",
        method: "post",
        tag: "source",
        summary: "Appends a correction version without overwriting signed evidence",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/source-records/{id}/deletions",
        method: "post",
        tag: "source",
        summary: "Appends a deletion marker version and reports what depends on the record",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/source-ingest-failures",
        method: "get",
        tag: "source",
        summary: "Lists refused ingests, including the ones that are dead-lettered",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/source-ingest-failures/{id}/replay",
        method: "post",
        tag: "source",
        summary: "Replays a dead-lettered ingest; only a human identity may do this",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/sync-runs",
        method: "post",
        tag: "sync",
        summary: "Declares what a source-system sync run was supposed to deliver",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/sync-runs",
        method: "get",
        tag: "sync",
        summary: "Declared sync runs with their reconciliation",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/sync-runs/{id}",
        method: "get",
        tag: "sync",
        summary: "One sync run with its reconciliation and named explanations",
        path_params: &["id"],
        request_body: false,
    },
    RouteDoc {
        path: "/sync-runs/{id}/explanations",
        method: "post",
        tag: "sync",
        summary: "Human-only explanation for a reconciliation difference",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/source-freshness",
        method: "get",
        tag: "sync",
        summary: "Freshness of every source system against its agreed maximum age",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/source-freshness/{source_system}",
        method: "put",
        tag: "sync",
        summary: "Human-only maximum age for one source system",
        path_params: &["source_system"],
        request_body: true,
    },
    RouteDoc {
        path: "/source-responsibilities",
        method: "get",
        tag: "sync",
        summary: "The data source responsibility matrix of the tenant",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/source-responsibilities/{source_system}",
        method: "put",
        tag: "sync",
        summary: "Human-only responsibility entry: dataset, owners, scope, purpose, retention, risk",
        path_params: &["source_system"],
        request_body: true,
    },
    RouteDoc {
        path: "/source-contracts",
        method: "get",
        tag: "sync",
        summary: "The agreed source data contracts of the tenant",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/source-contracts/{source_system}",
        method: "put",
        tag: "sync",
        summary: "Human-only data contract: required fields, completeness denominator, latency, history",
        path_params: &["source_system"],
        request_body: true,
    },
    RouteDoc {
        path: "/source-contracts/{source_system}/readiness",
        method: "get",
        tag: "sync",
        summary: "Measures the ingested records against the contract: anomalies, unmapped fields, failure samples",
        path_params: &["source_system"],
        request_body: false,
    },
    RouteDoc {
        path: "/events",
        method: "get",
        tag: "events",
        summary: "Lists quality events",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/events/drafts",
        method: "post",
        tag: "events",
        summary: "Agent draft that requires citations and its generation evidence",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/events/{id}/ai-generation",
        method: "get",
        tag: "events",
        summary: "The stored model, prompt version, input and retrieved slices of an agent generation",
        path_params: &["id"],
        request_body: false,
    },
    RouteDoc {
        path: "/events/from-source",
        method: "post",
        tag: "events",
        summary: "Creates an event from a source fact through a deterministic rule",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/events/{id}",
        method: "get",
        tag: "events",
        summary: "One quality event with citations, source references and closure assessment",
        path_params: &["id"],
        request_body: false,
    },
    RouteDoc {
        path: "/events/{id}",
        method: "patch",
        tag: "events",
        summary: "Revises an event; requires If-Match and a reason for change",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/events/{id}/transition",
        method: "post",
        tag: "events",
        summary: "Moves an event along its state machine",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/events/{id}/esign",
        method: "post",
        tag: "events",
        summary: "Human signature; the kernel refuses agent signing",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/containment-actions",
        method: "post",
        tag: "containment",
        summary: "Issues an authorized containment command",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/containment-actions",
        method: "get",
        tag: "containment",
        summary: "Lists containment actions",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/containment-actions/{id}/source-ack",
        method: "post",
        tag: "containment",
        summary: "Source-system receipt and verified actual state",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/capas",
        method: "get",
        tag: "capa",
        summary: "Lists persisted CAPA plans with an optional event filter",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/capas",
        method: "post",
        tag: "capa",
        summary: "Opens a CAPA plan with root-cause evidence and an independent reviewer",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/capas/{id}/effectiveness",
        method: "post",
        tag: "capa",
        summary: "Effectiveness review; an ineffective verdict reopens and escalates",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/recalls",
        method: "post",
        tag: "recall",
        summary: "Starts a recall; G3 human action",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/recalls",
        method: "get",
        tag: "recall",
        summary: "Lists recall cases",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/recalls/{id}/quantities",
        method: "post",
        tag: "recall",
        summary: "Records mutually exclusive lot quantities that must balance",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/audit",
        method: "get",
        tag: "audit",
        summary: "The tenant audit chain",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/audit/verify",
        method: "get",
        tag: "audit",
        summary: "Verifies the SM3 hash chain and states its limitation",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/auto-oq/run",
        method: "get",
        tag: "audit",
        summary: "Automatic test evidence package, not a certification",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/delegations",
        method: "post",
        tag: "identity",
        summary: "A human grants a bounded Act-As delegation to an agent",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/delegations",
        method: "get",
        tag: "identity",
        summary: "The Act-As delegations of the tenant",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/delegations/{id}/revoke",
        method: "post",
        tag: "identity",
        summary: "Revokes an Act-As delegation",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/objects",
        method: "get",
        tag: "objects",
        summary: "Every registered object contract with ownership, states and gates",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/objects/{object_type}/records",
        method: "post",
        tag: "objects",
        summary: "Creates a record of one base object",
        path_params: &["object_type"],
        request_body: true,
    },
    RouteDoc {
        path: "/objects/{object_type}/records",
        method: "get",
        tag: "objects",
        summary: "Lists the records of one base object",
        path_params: &["object_type"],
        request_body: false,
    },
    RouteDoc {
        path: "/objects/{object_type}/records/{id}",
        method: "get",
        tag: "objects",
        summary: "One record with its revisions and signatures",
        path_params: &["object_type", "id"],
        request_body: false,
    },
    RouteDoc {
        path: "/objects/{object_type}/records/{id}",
        method: "patch",
        tag: "objects",
        summary: "Revises a record and appends a revision",
        path_params: &["object_type", "id"],
        request_body: true,
    },
    RouteDoc {
        path: "/objects/{object_type}/records/{id}/transition",
        method: "post",
        tag: "objects",
        summary: "Moves a record to a declared state",
        path_params: &["object_type", "id"],
        request_body: true,
    },
    RouteDoc {
        path: "/objects/{object_type}/records/{id}/esign",
        method: "post",
        tag: "objects",
        summary: "Human signature, optionally with the state change it authorises",
        path_params: &["object_type", "id"],
        request_body: true,
    },
    RouteDoc {
        path: "/openapi.json",
        method: "get",
        tag: "contracts",
        summary: "This contract document",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/outbox",
        method: "get",
        tag: "outbox",
        summary: "Undelivered commands with their attempt budget and lease",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/outbox/{id}/replay",
        method: "post",
        tag: "outbox",
        summary: "A human replays an undelivered command with a reason",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/outbox/{id}/delivery-attempt",
        method: "post",
        tag: "outbox",
        summary: "A connector records one bounded delivery attempt",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/retention/rules",
        method: "post",
        tag: "retention",
        summary: "Registers one versioned retention rule for a record category",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/retention/rules",
        method: "get",
        tag: "retention",
        summary: "The retention rules of the tenant",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/retention/objects/{object_type}/{object_id}",
        method: "get",
        tag: "retention",
        summary: "Retention facts, blockers, holds and disposal approvals of one record",
        path_params: &["object_type", "object_id"],
        request_body: false,
    },
    RouteDoc {
        path: "/retention/holds",
        method: "post",
        tag: "retention",
        summary: "Places a legal hold or an investigation hold on a record",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/retention/holds/{id}/release",
        method: "post",
        tag: "retention",
        summary: "Releases a hold with a reason",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/retention/disposals",
        method: "post",
        tag: "retention",
        summary: "Approves a disposal once every rule is satisfied; never deletes evidence",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/acceptance/rounds",
        method: "post",
        tag: "acceptance",
        summary: "Records one verification round of one acceptance gate",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/acceptance/gates",
        method: "get",
        tag: "acceptance",
        summary: "The five acceptance gates with their live verdicts and whether production release is permitted",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/acceptance/gates/{gate}",
        method: "get",
        tag: "acceptance",
        summary: "One acceptance gate with its rounds, defects, approvals and live verdict",
        path_params: &["gate"],
        request_body: false,
    },
    RouteDoc {
        path: "/acceptance/gates/{gate}/close",
        method: "post",
        tag: "acceptance",
        summary: "Closes a gate; refused while the recomputed verdict still has blockers",
        path_params: &["gate"],
        request_body: true,
    },
    RouteDoc {
        path: "/acceptance/gates/{gate}/sign-off",
        method: "post",
        tag: "acceptance",
        summary: "Records one go-live sign-off approval",
        path_params: &["gate"],
        request_body: true,
    },
    RouteDoc {
        path: "/acceptance/gates/{gate}/defects/{defect_ref}/resolve",
        method: "post",
        tag: "acceptance",
        summary: "Resolves one recorded acceptance gap",
        path_params: &["gate", "defect_ref"],
        request_body: true,
    },
    RouteDoc {
        path: "/acceptance/gates/{gate}/defects/{defect_ref}/waive",
        method: "post",
        tag: "acceptance",
        summary: "Waives one low risk gap; a high risk gap may never be waived",
        path_params: &["gate", "defect_ref"],
        request_body: true,
    },
    RouteDoc {
        path: "/acceptance/baselines",
        method: "post",
        tag: "acceptance",
        summary: "Records one value baseline metric; an improvement ratio needs a denominator and an observation period",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/acceptance/baselines",
        method: "get",
        tag: "acceptance",
        summary: "The recorded value baseline metrics",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/genealogy/lots",
        method: "post",
        tag: "genealogy",
        summary: "Registers one lot at one plant",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/genealogy/edges",
        method: "post",
        tag: "genealogy",
        summary: "Records one charging, split or mix edge between two registered lots",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/genealogy/trace-back",
        method: "get",
        tag: "genealogy",
        summary: "Traces a lot back to every input; coverage only, never safety",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/genealogy/trace-forward",
        method: "get",
        tag: "genealogy",
        summary: "Traces a lot forward to every affected finished lot",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/contract-manufacturing/agreements",
        method: "post",
        tag: "contract-manufacturing",
        summary: "Registers a contract manufacturing agreement and binds both parties",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/contract-manufacturing/agreements",
        method: "get",
        tag: "contract-manufacturing",
        summary: "The contract manufacturing agreements of the tenant",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/contract-manufacturing/agreements/{id}",
        method: "get",
        tag: "contract-manufacturing",
        summary: "One agreement with its bindings, confirmations, evidence and report tasks",
        path_params: &["id"],
        request_body: false,
    },
    RouteDoc {
        path: "/contract-manufacturing/agreements/{id}/confirmations",
        method: "post",
        tag: "contract-manufacturing",
        summary: "One party confirms in its own role and keeps its own retained copy",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/contract-manufacturing/agreements/{id}/evidence",
        method: "post",
        tag: "contract-manufacturing",
        summary: "Records agreement evidence under the caller's own party role",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/contract-manufacturing/agreements/{id}/report-obligations",
        method: "post",
        tag: "contract-manufacturing",
        summary: "Creates one party's report task due ten working days after the change",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/contract-manufacturing/report-obligations",
        method: "get",
        tag: "contract-manufacturing",
        summary: "The regulatory report obligations of the tenant with their live status",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/contract-manufacturing/report-obligations/{id}/submit",
        method: "post",
        tag: "contract-manufacturing",
        summary: "Files the report of the party that owes it",
        path_params: &["id"],
        request_body: true,
    },
    RouteDoc {
        path: "/attachments",
        method: "post",
        tag: "attachments",
        summary: "Captures evidence bytes for an object in the content-addressed store",
        path_params: &[],
        request_body: true,
    },
    RouteDoc {
        path: "/attachments",
        method: "get",
        tag: "attachments",
        summary: "The attachments captured for one object",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/attachments/{id}",
        method: "get",
        tag: "attachments",
        summary: "One attachment and its recorded digest",
        path_params: &["id"],
        request_body: false,
    },
    RouteDoc {
        path: "/attachments/{id}/content",
        method: "get",
        tag: "attachments",
        summary: "The attachment bytes, re-verified against the recorded digest",
        path_params: &["id"],
        request_body: false,
    },
    RouteDoc {
        path: "/exports",
        method: "get",
        tag: "exports",
        summary: "A human-only, audited export of one record family in the caller's tenant",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/delivery/package",
        method: "get",
        tag: "delivery",
        summary: "The six deliverables of the connection and whether each may be handed over",
        path_params: &[],
        request_body: false,
    },
    RouteDoc {
        path: "/source-interception/{source_system}",
        method: "get",
        tag: "containment",
        summary: "Whether shipments may be promised to be blocked for a source system",
        path_params: &["source_system"],
        request_body: false,
    },
    RouteDoc {
        path: "/source-interception/{source_system}",
        method: "put",
        tag: "containment",
        summary: "Establishes how a source system behaves when a hold races with a shipment",
        path_params: &["source_system"],
        request_body: true,
    },
];

fn error_schema() -> Value {
    json!({
        "type": "object",
        "required": ["code", "message"],
        "properties": {
            "code": { "type": "string" },
            "message": { "type": "string" },
            "details": { "type": ["object", "null"] },
            "request_id": { "type": ["string", "null"] }
        }
    })
}

fn actor_schema() -> Value {
    json!({
        "type": "object",
        "required": ["id", "tenant_id", "kind", "display_name", "max_gate"],
        "properties": {
            "id": { "type": "string", "format": "uuid" },
            "tenant_id": { "type": "string", "format": "uuid" },
            "kind": { "type": "string", "enum": ["HUMAN", "AGENT", "SYSTEM"] },
            "display_name": { "type": "string" },
            "roles": { "type": "array", "items": { "type": "string" } },
            "max_gate": { "type": "string", "enum": ["G0", "G1", "G2", "G3"] },
            "allowed_source_systems": { "type": "array", "items": { "type": "string" } }
        }
    })
}

fn object_schemas() -> Map<String, Value> {
    let mut schemas = Map::new();
    for contract in objects::registry() {
        let mut schema = (contract.schema)();
        let transitions: Vec<Value> = contract
            .transitions
            .iter()
            .map(|(from, to)| json!({ "from": from, "to": to }))
            .collect();
        if let Some(object) = schema.as_object_mut() {
            object.insert(
                "x-qms".to_string(),
                json!({
                    "name": contract.name,
                    "version": contract.version,
                    "description": contract.description,
                    "workflow_status": contract.workflow_status.as_str(),
                    "source_systems": contract.source_systems,
                    "states": contract.states,
                    "initial_state": contract.initial_state,
                    "transitions": transitions,
                    "required_fields": contract.required_fields,
                    "traits": contract.traits,
                }),
            );
        }
        schemas.insert(contract.name.to_string(), schema);
    }
    schemas
}

fn paths() -> Map<String, Value> {
    let mut paths: Map<String, Value> = Map::new();
    for route in ROUTES {
        let parameters: Vec<Value> = route
            .path_params
            .iter()
            .map(|name| {
                json!({
                    "name": name,
                    "in": "path",
                    "required": true,
                    "schema": { "type": "string" }
                })
            })
            .collect();
        let mut operation = json!({
            "tags": [route.tag],
            "summary": route.summary,
            "parameters": parameters,
            "responses": {
                "200": { "description": "success" },
                "400": {
                    "description": "request rejected",
                    "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } }
                },
                "401": {
                    "description": "unauthenticated",
                    "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } }
                },
                "403": {
                    "description": "not permitted for this identity or gate",
                    "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } }
                },
                "404": {
                    "description": "not found in this tenant",
                    "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } }
                },
                "409": {
                    "description": "state or version conflict",
                    "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } }
                },
                "422": {
                    "description": "contract or evidence requirement not met",
                    "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Error" } } }
                }
            }
        });
        if route.request_body {
            let schema = if route.path == "/auth/login" && route.method == "post" {
                json!({
                    "type": "object",
                    "required": ["company_name", "email", "password"],
                    "properties": {
                        "company_name": { "type": "string", "minLength": 1 },
                        "email": { "type": "string", "format": "email" },
                        "password": { "type": "string", "writeOnly": true }
                    }
                })
            } else {
                json!({ "type": "object" })
            };
            operation["requestBody"] = json!({
                "required": true,
                "content": { "application/json": { "schema": schema } }
            });
        }
        let entry = paths
            .entry(route.path.to_string())
            .or_insert_with(|| json!({}));
        if let Some(object) = entry.as_object_mut() {
            object.insert(route.method.to_string(), operation);
        }
    }
    paths
}

/// Builds the OpenAPI 3.1 document for the served surface.
pub fn document() -> Value {
    let mut schemas = object_schemas();
    schemas.insert("Error".to_string(), error_schema());
    schemas.insert("Actor".to_string(), actor_schema());

    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "OMNI-QMS",
            "version": env!("CARGO_PKG_VERSION"),
            "description": "Deterministic quality kernel: fourteen logical objects, four contracts and the G0-G3 gates."
        },
        "servers": [{ "url": "/api/v1" }],
        "paths": paths(),
        "components": {
            "schemas": schemas,
            "securitySchemes": {
                "bearerAuth": { "type": "http", "scheme": "bearer" }
            }
        },
        "security": [{ "bearerAuth": [] }]
    })
}
