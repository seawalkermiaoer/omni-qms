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
        summary: "Agent draft that requires citations",
        path_params: &[],
        request_body: true,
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
            operation["requestBody"] = json!({
                "required": true,
                "content": { "application/json": { "schema": { "type": "object" } } }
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
