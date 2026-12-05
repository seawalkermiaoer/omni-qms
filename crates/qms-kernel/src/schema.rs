//! A deliberately small, fail-closed JSON Schema (Draft 2020-12 subset)
//! validator.
//!
//! Supported keywords: `type`, `required`, `properties`, `additionalProperties`,
//! `items`, `minItems`, `maxItems`, `enum`, `const`, `minimum`, `maximum`,
//! `exclusiveMinimum`, `exclusiveMaximum`, `minLength`, `maxLength`, `format`
//! (`uuid`, `date-time`, `date`), `$defs` with local `$ref`, `oneOf`, `anyOf`
//! and `allOf`.
//!
//! Every other keyword - including `pattern`, `not`, `if/then/else` and
//! `multipleOf` - is a **compile error**. A schema that cannot be validated
//! exactly must never be silently accepted.

use chrono::{DateTime, NaiveDate};
use serde_json::Value;
use uuid::Uuid;

/// A schema could not be compiled because it uses an unsupported construct.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaError {
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for SchemaError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "unsupported schema at {}: {}", self.path, self.message)
    }
}

impl std::error::Error for SchemaError {}

/// A single validation failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationIssue {
    pub path: String,
    pub message: String,
}

impl std::fmt::Display for ValidationIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

const ANNOTATION_KEYWORDS: &[&str] = &[
    "$schema",
    "$id",
    "title",
    "description",
    "$comment",
    "examples",
    "default",
    "deprecated",
    "readOnly",
    "writeOnly",
];

const SUPPORTED_KEYWORDS: &[&str] = &[
    "type",
    "required",
    "properties",
    "additionalProperties",
    "items",
    "minItems",
    "maxItems",
    "enum",
    "const",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "minLength",
    "maxLength",
    "format",
    "$defs",
    "$ref",
    "oneOf",
    "anyOf",
    "allOf",
];

const SUPPORTED_TYPES: &[&str] = &[
    "object", "array", "string", "integer", "number", "boolean", "null",
];

const SUPPORTED_FORMATS: &[&str] = &["uuid", "date-time", "date"];

/// A compiled schema.
#[derive(Clone, Debug)]
pub struct Schema {
    root: Value,
}

impl Schema {
    /// Compiles a schema, failing closed on any unsupported keyword.
    pub fn compile(value: &Value) -> Result<Schema, SchemaError> {
        check_supported(value, value, "$")?;
        Ok(Schema {
            root: value.clone(),
        })
    }

    /// The schema document this validator was compiled from.
    pub fn root(&self) -> &Value {
        &self.root
    }

    /// Validates an instance.
    pub fn validate(&self, value: &Value) -> Result<(), Vec<ValidationIssue>> {
        let mut issues = Vec::new();
        validate_node(&self.root, &self.root, value, "$", &mut issues);
        if issues.is_empty() {
            Ok(())
        } else {
            Err(issues)
        }
    }
}

fn is_supported_keyword(key: &str) -> bool {
    SUPPORTED_KEYWORDS.contains(&key) || ANNOTATION_KEYWORDS.contains(&key)
}

fn check_supported(node: &Value, root: &Value, path: &str) -> Result<(), SchemaError> {
    match node {
        Value::Bool(_) => Ok(()),
        Value::Object(map) => {
            for (key, child) in map {
                let child_path = format!("{path}.{key}");
                if !is_supported_keyword(key) {
                    return Err(SchemaError {
                        path: child_path,
                        message: format!(
                            "keyword `{key}` is not supported by this validator subset"
                        ),
                    });
                }
                match key.as_str() {
                    "properties" | "$defs" => {
                        let entries = child.as_object().ok_or_else(|| SchemaError {
                            path: child_path.clone(),
                            message: "must be an object".to_string(),
                        })?;
                        for (name, sub) in entries {
                            check_supported(sub, root, &format!("{child_path}.{name}"))?;
                        }
                    }
                    "items" | "additionalProperties" => {
                        check_supported(child, root, &child_path)?;
                    }
                    "oneOf" | "anyOf" | "allOf" => {
                        let list = child.as_array().ok_or_else(|| SchemaError {
                            path: child_path.clone(),
                            message: "must be an array of schemas".to_string(),
                        })?;
                        if list.is_empty() {
                            return Err(SchemaError {
                                path: child_path.clone(),
                                message: "must not be empty".to_string(),
                            });
                        }
                        for (index, sub) in list.iter().enumerate() {
                            check_supported(sub, root, &format!("{child_path}[{index}]"))?;
                        }
                    }
                    "type" => match child {
                        Value::String(name) => {
                            if !SUPPORTED_TYPES.contains(&name.as_str()) {
                                return Err(SchemaError {
                                    path: child_path.clone(),
                                    message: format!("unknown type `{name}`"),
                                });
                            }
                        }
                        Value::Array(names) => {
                            for name in names {
                                let name = name.as_str().ok_or_else(|| SchemaError {
                                    path: child_path.clone(),
                                    message: "type entries must be strings".to_string(),
                                })?;
                                if !SUPPORTED_TYPES.contains(&name) {
                                    return Err(SchemaError {
                                        path: child_path.clone(),
                                        message: format!("unknown type `{name}`"),
                                    });
                                }
                            }
                        }
                        _ => {
                            return Err(SchemaError {
                                path: child_path.clone(),
                                message: "must be a string or an array of strings".to_string(),
                            })
                        }
                    },
                    "format" => {
                        let name = child.as_str().ok_or_else(|| SchemaError {
                            path: child_path.clone(),
                            message: "must be a string".to_string(),
                        })?;
                        if !SUPPORTED_FORMATS.contains(&name) {
                            return Err(SchemaError {
                                path: child_path.clone(),
                                message: format!("format `{name}` is not supported"),
                            });
                        }
                    }
                    "required" => {
                        let list = child.as_array().ok_or_else(|| SchemaError {
                            path: child_path.clone(),
                            message: "must be an array of property names".to_string(),
                        })?;
                        for entry in list {
                            if !entry.is_string() {
                                return Err(SchemaError {
                                    path: child_path.clone(),
                                    message: "entries must be strings".to_string(),
                                });
                            }
                        }
                    }
                    "enum" => {
                        let list = child.as_array().ok_or_else(|| SchemaError {
                            path: child_path.clone(),
                            message: "must be an array".to_string(),
                        })?;
                        if list.is_empty() {
                            return Err(SchemaError {
                                path: child_path.clone(),
                                message: "must not be empty".to_string(),
                            });
                        }
                    }
                    "minItems" | "maxItems" | "minLength" | "maxLength" => {
                        if child.as_u64().is_none() {
                            return Err(SchemaError {
                                path: child_path.clone(),
                                message: "must be a non-negative integer".to_string(),
                            });
                        }
                    }
                    "minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" => {
                        if !child.is_number() {
                            return Err(SchemaError {
                                path: child_path.clone(),
                                message: "must be a number".to_string(),
                            });
                        }
                    }
                    "$ref" => {
                        let target = child.as_str().ok_or_else(|| SchemaError {
                            path: child_path.clone(),
                            message: "must be a string".to_string(),
                        })?;
                        if !target.starts_with("#/$defs/") {
                            return Err(SchemaError {
                                path: child_path.clone(),
                                message: "only local `#/$defs/...` references are supported"
                                    .to_string(),
                            });
                        }
                        if resolve_ref(root, target).is_none() {
                            return Err(SchemaError {
                                path: child_path.clone(),
                                message: format!("reference `{target}` does not resolve"),
                            });
                        }
                    }
                    _ => {}
                }
            }
            Ok(())
        }
        _ => Err(SchemaError {
            path: path.to_string(),
            message: "a schema must be an object or a boolean".to_string(),
        }),
    }
}

fn resolve_ref<'a>(root: &'a Value, target: &str) -> Option<&'a Value> {
    let name = target.strip_prefix("#/$defs/")?;
    root.get("$defs")?.get(name)
}

fn type_matches(expected: &str, instance: &Value) -> bool {
    match expected {
        "object" => instance.is_object(),
        "array" => instance.is_array(),
        "string" => instance.is_string(),
        "boolean" => instance.is_boolean(),
        "null" => instance.is_null(),
        "integer" => instance.is_i64() || instance.is_u64(),
        "number" => instance.is_number(),
        _ => false,
    }
}

fn push(issues: &mut Vec<ValidationIssue>, path: &str, message: impl Into<String>) {
    issues.push(ValidationIssue {
        path: path.to_string(),
        message: message.into(),
    });
}

fn validate_node(
    root: &Value,
    schema: &Value,
    instance: &Value,
    path: &str,
    issues: &mut Vec<ValidationIssue>,
) {
    let map = match schema {
        Value::Bool(true) => return,
        Value::Bool(false) => {
            push(issues, path, "schema rejects every value");
            return;
        }
        Value::Object(map) => map,
        _ => {
            push(issues, path, "invalid schema node");
            return;
        }
    };

    if let Some(Value::String(target)) = map.get("$ref") {
        match resolve_ref(root, target) {
            Some(resolved) => validate_node(root, resolved, instance, path, issues),
            None => push(issues, path, format!("unresolvable reference {target}")),
        }
    }

    if let Some(Value::Array(branches)) = map.get("allOf") {
        for branch in branches {
            validate_node(root, branch, instance, path, issues);
        }
    }
    if let Some(Value::Array(branches)) = map.get("anyOf") {
        let matched = branches.iter().any(|branch| {
            let mut local = Vec::new();
            validate_node(root, branch, instance, path, &mut local);
            local.is_empty()
        });
        if !matched {
            push(issues, path, "value does not match any branch of anyOf");
        }
    }
    if let Some(Value::Array(branches)) = map.get("oneOf") {
        let matches = branches
            .iter()
            .filter(|branch| {
                let mut local = Vec::new();
                validate_node(root, branch, instance, path, &mut local);
                local.is_empty()
            })
            .count();
        if matches != 1 {
            push(
                issues,
                path,
                format!("value must match exactly one branch of oneOf (matched {matches})"),
            );
        }
    }

    if let Some(expected) = map.get("type") {
        let ok = match expected {
            Value::String(name) => type_matches(name, instance),
            Value::Array(names) => names
                .iter()
                .filter_map(Value::as_str)
                .any(|name| type_matches(name, instance)),
            _ => false,
        };
        if !ok {
            push(issues, path, format!("expected type {expected}"));
        }
    }

    if let Some(Value::Array(allowed)) = map.get("enum") {
        if !allowed.iter().any(|candidate| candidate == instance) {
            push(
                issues,
                path,
                "value is not one of the permitted enum entries",
            );
        }
    }
    if let Some(expected) = map.get("const") {
        if expected != instance {
            push(issues, path, "value does not equal the required const");
        }
    }

    match instance {
        Value::String(text) => {
            if let Some(min) = map.get("minLength").and_then(Value::as_u64) {
                if (text.chars().count() as u64) < min {
                    push(
                        issues,
                        path,
                        format!("string is shorter than {min} characters"),
                    );
                }
            }
            if let Some(max) = map.get("maxLength").and_then(Value::as_u64) {
                if (text.chars().count() as u64) > max {
                    push(
                        issues,
                        path,
                        format!("string is longer than {max} characters"),
                    );
                }
            }
            if let Some(format) = map.get("format").and_then(Value::as_str) {
                let ok = match format {
                    "uuid" => Uuid::parse_str(text).is_ok(),
                    "date-time" => DateTime::parse_from_rfc3339(text).is_ok(),
                    "date" => NaiveDate::parse_from_str(text, "%Y-%m-%d").is_ok(),
                    _ => false,
                };
                if !ok {
                    push(issues, path, format!("value is not a valid {format}"));
                }
            }
        }
        Value::Number(number) => {
            let as_f64 = number.as_f64().unwrap_or(f64::NAN);
            if let Some(min) = map.get("minimum").and_then(Value::as_f64) {
                if as_f64 < min {
                    push(issues, path, format!("value is below the minimum {min}"));
                }
            }
            if let Some(max) = map.get("maximum").and_then(Value::as_f64) {
                if as_f64 > max {
                    push(issues, path, format!("value is above the maximum {max}"));
                }
            }
            if let Some(bound) = map.get("exclusiveMinimum").and_then(Value::as_f64) {
                if as_f64 <= bound {
                    push(
                        issues,
                        path,
                        format!("value must be strictly greater than {bound}"),
                    );
                }
            }
            if let Some(bound) = map.get("exclusiveMaximum").and_then(Value::as_f64) {
                if as_f64 >= bound {
                    push(
                        issues,
                        path,
                        format!("value must be strictly less than {bound}"),
                    );
                }
            }
        }
        Value::Array(items) => {
            if let Some(min) = map.get("minItems").and_then(Value::as_u64) {
                if (items.len() as u64) < min {
                    push(issues, path, format!("array has fewer than {min} items"));
                }
            }
            if let Some(max) = map.get("maxItems").and_then(Value::as_u64) {
                if (items.len() as u64) > max {
                    push(issues, path, format!("array has more than {max} items"));
                }
            }
            if let Some(item_schema) = map.get("items") {
                for (index, item) in items.iter().enumerate() {
                    validate_node(root, item_schema, item, &format!("{path}[{index}]"), issues);
                }
            }
        }
        Value::Object(object) => {
            if let Some(Value::Array(required)) = map.get("required") {
                for name in required.iter().filter_map(Value::as_str) {
                    if !object.contains_key(name) {
                        push(
                            issues,
                            path,
                            format!("required property `{name}` is missing"),
                        );
                    }
                }
            }
            let properties = map.get("properties").and_then(Value::as_object);
            if let Some(properties) = properties {
                for (name, sub_schema) in properties {
                    if let Some(value) = object.get(name) {
                        validate_node(root, sub_schema, value, &format!("{path}.{name}"), issues);
                    }
                }
            }
            match map.get("additionalProperties") {
                Some(Value::Bool(false)) => {
                    for name in object.keys() {
                        let known = properties.map(|p| p.contains_key(name)).unwrap_or(false);
                        if !known {
                            push(issues, path, format!("property `{name}` is not allowed"));
                        }
                    }
                }
                Some(sub_schema @ Value::Object(_)) => {
                    for (name, value) in object {
                        let known = properties.map(|p| p.contains_key(name)).unwrap_or(false);
                        if !known {
                            validate_node(
                                root,
                                sub_schema,
                                value,
                                &format!("{path}.{name}"),
                                issues,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        _ => {}
    }
}
