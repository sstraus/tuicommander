//! Private native validation contracts and client-compatible advertised schemas.
use std::{collections::HashMap, sync::LazyLock};

use serde_json::{Value, json};

use super::mcp_transport_catalogue::native_validation_tool_definitions;

#[path = "mcp_required_fields.rs"]
mod required_fields;
pub(super) use required_fields::action_requirements;

/// Requirements from the complete decoder contract, before legacy field-only projection.
pub(crate) fn action_schema_requirements<T: schemars::JsonSchema>(schema: &Value) -> String {
    let mut complete = action_schema::<T>();
    // Generic help is added by the catalogue, not by the decoder enum.
    if schema["properties"]["action"]["enum"]
        .as_array()
        .is_some_and(|actions| actions.iter().any(|action| action == "help"))
    {
        complete["oneOf"]
            .as_array_mut()
            .expect("tagged action enum")
            .push(json!({"properties":{"action":{"const":"help"}}}));
    }
    required_fields::action_requirements(&complete)
}

pub(crate) fn action_schema<T: schemars::JsonSchema>() -> Value {
    let generator = schemars::generate::SchemaSettings::draft2020_12().into_generator();
    let mut schema =
        serde_json::to_value(generator.into_root_schema_for::<T>()).expect("native action schema");
    schema.as_object_mut().unwrap().remove("$schema");
    schema
}

/// Preserve legacy `Value::as_u64` semantics. JSON Schema accepts integral
/// decimal/exponent spellings, but legacy consumers treat these as absent or
/// let the service reject them; coercion here would change both behaviors.
pub(crate) fn legacy_optional_u64<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<u64>, D::Error> {
    use serde::Deserialize;
    Value::deserialize(deserializer).map(|value| value.as_u64())
}

/// Keep the public type for each field rather than exposing the Rust storage
/// type. Optional means omittable, not nullable, except for PTY descriptions
/// and automation time zones, whose wire contracts accept explicit null.
fn flat_property(name: &str, field: &Value) -> Value {
    let mut field = field.clone();
    if !matches!(name, "pty_description" | "timezone")
        && let Some(types) = field["type"].as_array()
        && types.len() == 2
        && types.iter().any(|ty| ty == "null")
        && let Some(primitive) = types.iter().find(|ty| *ty != "null")
    {
        field["type"] = primitive.clone();
    }
    let object = field.as_object_mut().expect("field schema");
    if matches!(
        object.get("format").and_then(Value::as_str),
        Some("int64" | "uint" | "uint32" | "uint64" | "double")
    ) {
        object.remove("format");
    }
    // `serde(default)` on a custom optional decoder is omission handling,
    // not a public `default: null` for a non-nullable wire field.
    if object.get("default") == Some(&Value::Null) {
        object.remove("default");
    }
    if object.get("additionalProperties") == Some(&Value::Bool(true)) {
        object.remove("additionalProperties");
    }
    field
}

/// Compile a tagged enum into the original flat MCP dialect. The root owns
/// every known field's type, even when the selected action doesn't use it.
/// Only action-local requirements are conditional; their placeholder schemas
/// must never take part in the root field projection.
pub(crate) fn flat_action_schema<T: schemars::JsonSchema>(
    describe_actions: bool,
    mut properties: Value,
    deny_unknown: bool,
) -> Value {
    let schema = action_schema::<T>();
    for (name, field) in properties.as_object_mut().expect("shared fields") {
        *field = flat_property(name, field);
    }
    let mut actions = Vec::new();
    let mut required: Vec<(Value, Vec<Value>)> = Vec::new();
    let mut alternatives = Vec::new();
    for variant in schema["oneOf"].as_array().expect("tagged action enum") {
        let action = variant["properties"]["action"]["const"].clone();
        actions.push(action.clone());
        for (name, field) in variant["properties"].as_object().unwrap() {
            if name != "action" && properties.get(name).is_none() {
                properties[name] = flat_property(name, field);
            }
        }
        for field in variant["required"].as_array().into_iter().flatten() {
            if field == "action" {
                continue;
            }
            if let Some((_, tags)) = required.iter_mut().find(|(name, _)| name == field) {
                tags.push(action.clone());
            } else {
                required.push((field.clone(), vec![action.clone()]));
            }
        }
        for keyword in ["anyOf", "oneOf"] {
            if let Some(clause) = variant.get(keyword) {
                alternatives.push(json!({
                    "if": {"properties":{"action":{"const":action}}, "required":["action"]},
                    "then": {(keyword):clause},
                }));
            }
        }
    }
    properties["action"] = json!({"type":"string", "enum":actions});
    if describe_actions {
        properties["action"]["description"] = json!(format!(
            "One of: {}",
            actions
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    // Coalesce fields with the same required-action set (e.g. `send`), while
    // keeping the validator's repair constraints compact and client-readable.
    let mut groups: Vec<(Vec<Value>, Vec<Value>)> = Vec::new();
    for (field, actions) in required {
        if let Some((_, fields)) = groups.iter_mut().find(|(tags, _)| tags == &actions) {
            fields.push(field);
        } else {
            groups.push((actions, vec![field]));
        }
    }
    let mut conditions: Vec<_> = groups
        .into_iter()
        .map(|(tags, fields)| {
            json!({
                "if": {"properties":{"action":{"enum":tags}}, "required":["action"]},
                "then": {"required":fields},
            })
        })
        .collect();
    conditions.extend(alternatives);
    let mut schema = json!({"type":"object", "properties":properties, "required":["action"], "allOf":conditions});
    if deny_unknown {
        schema["additionalProperties"] = false.into();
    }
    schema
}

/// Anthropic rejects root combinators. Keep the full contract private and publish
/// the union of action fields; tool discovery separately lists required fields per action.
/// Nested anyOf parameters are supported by the Anthropic JSON Schema API.
pub(super) fn project_discovery_schema(schema: &mut Value) {
    let object = schema.as_object_mut().expect("native input schema object");
    // Discovery text carries compact per-action fields, not serialized conditions.
    object.remove("allOf");
    for keyword in ["oneOf", "anyOf"] {
        let Some(variants) = object.remove(keyword) else {
            continue;
        };
        fn collect_object_alternatives<'a>(schema: &'a Value, objects: &mut Vec<&'a Value>) {
            if schema.get("properties").is_some() {
                objects.push(schema);
            }
            // Untagged envelopes and flattened owner enums can wrap tagged
            // actions. Traverse their object-level unions, not field schemas.
            for keyword in ["oneOf", "anyOf", "allOf"] {
                if let Some(variants) = schema[keyword].as_array() {
                    for variant in variants {
                        collect_object_alternatives(variant, objects);
                    }
                }
            }
        }
        let mut objects = Vec::new();
        for variant in variants.as_array().expect("native action variants") {
            collect_object_alternatives(variant, &mut objects);
        }
        let mut fields: std::collections::BTreeMap<String, Vec<Value>> = Default::default();
        let mut actions = Vec::new();
        let mut required: Option<Vec<Value>> = None;
        for variant in objects {
            let names = variant["required"].as_array().cloned().unwrap_or_default();
            required = Some(match required {
                None => names,
                Some(previous) => previous
                    .into_iter()
                    .filter(|name| names.contains(name))
                    .collect(),
            });
            if let Some(properties) = variant["properties"].as_object() {
                for (name, property) in properties {
                    if name == "action" {
                        for action in property
                            .get("const")
                            .into_iter()
                            .chain(property["enum"].as_array().into_iter().flatten())
                        {
                            if !actions.contains(action) {
                                actions.push(action.clone());
                            }
                        }
                    } else {
                        let options = fields.entry(name.clone()).or_default();
                        if !options.contains(property) {
                            options.push(property.clone());
                        }
                    }
                }
            }
        }
        let properties = object.entry("properties").or_insert(json!({}));
        for (name, mut options) in fields {
            properties[&name] = if options.len() == 1 {
                options.pop().unwrap()
            } else {
                json!({"anyOf":options})
            };
        }
        if !actions.is_empty() {
            let required = required.get_or_insert_default();
            if !required.iter().any(|field| field == "action") {
                required.push(json!("action"));
            }
            properties["action"] = json!({"type":"string", "enum":actions,
                "description":"Select the action. Its required fields are described by the tool; the server validates the complete action contract before dispatch."});
        }
        object.insert("type".into(), json!("object"));
        object.insert("required".into(), json!(required.unwrap_or_default()));
    }
    // Use the documented nested union form, not exclusive-union enforcement:
    // exclusivity remains in the unchanged private validator.
    fn nested_unions(value: &mut Value) {
        match value {
            Value::Object(object) => {
                if let Some(variants) = object.remove("oneOf") {
                    object.insert("anyOf".into(), variants);
                }
                for child in object.values_mut() {
                    nested_unions(child);
                }
            }
            Value::Array(array) => array.iter_mut().for_each(nested_unions),
            _ => {}
        }
    }
    nested_unions(schema);
    prune_unreferenced_defs(schema);
}

/// The workflow advertises an opaque payload to stay within the discovery
/// budget. Validation still uses the full derived payload schema.
pub(super) fn compact_workflow_discovery_schema(schema: &mut Value) {
    schema["properties"]["input"] = json!({
        "type": "object",
        "description": "Action payload. The server returns typed field errors for invalid input."
    });
    prune_unreferenced_defs(schema);
    if let Some(defs) = schema.get_mut("$defs").and_then(Value::as_object_mut) {
        for def in defs.values_mut() {
            walk_type_notes(def, "", &mut |_, _| {}, true);
        }
    }
}

/// Tools whose advertised schema leaves its `$defs` notes to `help`: the
/// `workflow` schema sits at the 65,536-byte `search_tools` budget, and the
/// notes are prose, not contract. The private validation schema keeps them.
pub(super) const TYPE_NOTES_IN_HELP: &[&str] = &["workflow"];

/// Visit every `description` keyword of a schema, keyed by its JSON path, and
/// remove it when `strip`. Keys of a `properties` map are field names, so a
/// field named `description` is never touched.
fn walk_type_notes(schema: &mut Value, path: &str, note: &mut dyn FnMut(&str, &str), strip: bool) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    let description = if strip {
        object.remove("description")
    } else {
        object.get("description").cloned()
    };
    if let Some(text) = description.as_ref().and_then(Value::as_str) {
        note(path, text);
    }
    for (keyword, child) in object.iter_mut() {
        match keyword.as_str() {
            "properties" | "$defs" | "definitions" | "patternProperties" => {
                if let Some(map) = child.as_object_mut() {
                    for (name, field) in map.iter_mut() {
                        walk_type_notes(field, &format!("{path}/{name}"), note, strip);
                    }
                }
            }
            "anyOf" | "oneOf" | "allOf" | "prefixItems" => {
                if let Some(items) = child.as_array_mut() {
                    for (index, item) in items.iter_mut().enumerate() {
                        walk_type_notes(item, &format!("{path}/{index}"), note, strip);
                    }
                }
            }
            "items" | "additionalProperties" | "not" => {
                walk_type_notes(child, path, note, strip);
            }
            _ => {}
        }
    }
}

/// The `$defs` notes a tool's advertised schema leaves out, keyed `Type/field`.
pub(super) fn type_notes(tool: &Value) -> serde_json::Map<String, Value> {
    let mut notes = serde_json::Map::new();
    let mut schema = tool["inputSchema"]["$defs"].clone();
    if let Some(defs) = schema.as_object_mut() {
        for (name, def) in defs.iter_mut() {
            walk_type_notes(
                def,
                name,
                &mut |path, text| {
                    notes.insert(path.to_owned(), json!(text));
                },
                false,
            );
        }
    }
    notes
}

/// Keep only the root `$defs` that the advertised schema still reaches. A capability denial
/// removes action variants, and their subtypes must not stay advertised through `$defs`.
fn prune_unreferenced_defs(schema: &mut Value) {
    let Some(Value::Object(mut defs)) = schema.as_object_mut().and_then(|o| o.remove("$defs"))
    else {
        return;
    };
    fn collect_refs(value: &Value, refs: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                if let Some(name) = object
                    .get("$ref")
                    .and_then(Value::as_str)
                    .and_then(|target| target.strip_prefix("#/$defs/"))
                {
                    refs.push(name.to_owned());
                }
                object.values().for_each(|child| collect_refs(child, refs));
            }
            Value::Array(array) => array.iter().for_each(|child| collect_refs(child, refs)),
            _ => {}
        }
    }
    let mut pending = Vec::new();
    collect_refs(schema, &mut pending);
    let mut reached = std::collections::BTreeSet::new();
    while let Some(name) = pending.pop() {
        if reached.insert(name.clone())
            && let Some(definition) = defs.get(&name)
        {
            collect_refs(definition, &mut pending);
        }
    }
    defs.retain(|name, _| reached.contains(name));
    if !defs.is_empty() {
        schema["$defs"] = Value::Object(defs);
    }
}

struct Contract {
    schema: Value,
    validator: Result<jsonschema::Validator, String>,
}

static CONTRACTS: LazyLock<HashMap<String, Contract>> = LazyLock::new(|| {
    native_validation_tool_definitions()
        .as_array()
        .expect("native tool array")
        .iter()
        .map(|tool| {
            let schema = tool["inputSchema"].clone();
            let validator = jsonschema::validator_for(&schema)
                .map_err(|_| "invalid native input schema".to_owned());
            (
                tool["name"].as_str().expect("native name").to_owned(),
                Contract { schema, validator },
            )
        })
        .collect()
});

type ValidationError = jsonschema::ValidationError<'static>;

fn union_branches(error: &ValidationError) -> Option<&Vec<Vec<ValidationError>>> {
    match error.kind() {
        jsonschema::error::ValidationErrorKind::OneOfNotValid { context }
        | jsonschema::error::ValidationErrorKind::AnyOf { context } => Some(context),
        _ => None,
    }
}

/// Deepest instance location this error or a nested union branch reaches.
fn reach(error: &ValidationError) -> usize {
    let own = error.instance_path().as_str().matches('/').count();
    union_branches(error)
        .into_iter()
        .flatten()
        .flatten()
        .map(reach)
        .fold(own, usize::max)
}

/// A failed union only says that no branch matched. Rank each branch by whether its tag matched
/// (no `const` failure of its own), then by how deep it got into the instance. When exactly one
/// branch leads, report its errors, so a malformed or missing field of the matched action keeps
/// its path. Mismatched branches fail on their tag, and untagged branches at equal depth tie.
fn most_specific(error: jsonschema::ValidationError<'_>) -> Vec<ValidationError> {
    let error = error.to_owned();
    let Some(branches) = union_branches(&error) else {
        return vec![error];
    };
    let ranks: Vec<(bool, usize)> = branches
        .iter()
        .map(|branch| {
            let tag_matched = !branch.iter().any(|error| {
                matches!(
                    error.kind(),
                    jsonschema::error::ValidationErrorKind::Constant { .. }
                )
            });
            (tag_matched, branch.iter().map(reach).max().unwrap_or(0))
        })
        .collect();
    let best = ranks.iter().copied().max().unwrap_or_default();
    let mut leaders = (0..ranks.len()).filter(|index| ranks[*index] == best);
    let (Some(index), None) = (leaders.next(), leaders.next()) else {
        return vec![error];
    };
    match error.into_parts().kind {
        jsonschema::error::ValidationErrorKind::OneOfNotValid { mut context }
        | jsonschema::error::ValidationErrorKind::AnyOf { mut context } => context
            .swap_remove(index)
            .into_iter()
            .flat_map(most_specific)
            .collect(),
        _ => unreachable!("union error kind checked above"),
    }
}

pub(super) fn validate(name: &str, args: &Value) -> Option<Value> {
    let contract = CONTRACTS.get(name)?;
    let validator = match &contract.validator {
        Ok(validator) => validator,
        Err(error) => {
            return Some(
                json!({"error":error,"code":"invalid_contract","effect":"not_started","retryable":false}),
            );
        }
    };
    let violations: Vec<Value> = validator
        .iter_errors(args)
        .flat_map(most_specific)
        .take(16)
        .map(|error| {
            let schema_path = error.schema_path().to_string();
            json!({
                "path":error.instance_path().to_string(),
                "schema_path":schema_path,
                "constraint":contract.schema.pointer(&schema_path),
                "message":error.masked().to_string()
            })
        })
        .collect();
    (!violations.is_empty()).then(|| rejection(name, violations))
}

/// The JSON schema is one flat object for every action, so a field legal for another action
/// (`count` on `list`) passes it and only the typed parser rejects it. That is still the caller's
/// malformed arguments, not a server fault: answer it with the same contract error.
/// Reuse the decoded action after admission instead of parsing again at execution.
pub(super) fn decode_automation(
    args: Value,
) -> Result<crate::automations::api::AutomationAction, Value> {
    crate::automations::api::parse(args).map_err(|message| {
        rejection(
            "automations",
            vec![json!({"path":"","schema_path":"","constraint":null,"message":message})],
        )
    })
}

/// One repairable sentence per violation. A failed `oneOf`/`anyOf` only says "not valid under any
/// schema"; its constraint lists the alternatives, so name the required fields instead.
fn violation_text(violation: &Value) -> String {
    let path = violation["path"].as_str().unwrap_or("");
    let alternatives = violation["constraint"].as_array().and_then(|options| {
        options
            .iter()
            .map(|option| {
                let required = option["required"].as_array()?;
                let names: Vec<&str> = required.iter().filter_map(Value::as_str).collect();
                // A tagged union names its branch by the `action` constant, so the
                // caller reads `publish(id+expected_revision)`, not `action+id+...`.
                if let Some(tag) = option["properties"]["action"]["const"].as_str() {
                    let fields: Vec<&str> =
                        names.into_iter().filter(|name| *name != "action").collect();
                    return Some(if fields.is_empty() {
                        tag.to_owned()
                    } else {
                        format!("{tag}({})", fields.join("+"))
                    });
                }
                (!names.is_empty()).then(|| names.join("+"))
            })
            .collect::<Option<Vec<_>>>()
    });
    let schema_path = violation["schema_path"].as_str().unwrap_or("");
    let quantifier = if schema_path.ends_with("/oneOf") {
        "exactly one"
    } else if schema_path.ends_with("/anyOf") {
        "at least one"
    } else {
        ""
    };
    let body = match alternatives {
        Some(names) if !quantifier.is_empty() => {
            format!("{quantifier} of {} is required", names.join(", "))
        }
        _ => violation["message"]
            .as_str()
            .unwrap_or("invalid arguments")
            .to_owned(),
    };
    format!("{path}: {body}")
}

fn rejection(name: &str, violations: Vec<Value>) -> Value {
    let summary: Vec<String> = violations.iter().take(8).map(violation_text).collect();
    json!({
        "error": format!("{name}: {}", summary.join("; ")),
        "code":"invalid_arguments", "effect":"not_started", "outcome":"rejected",
        "retryable":false, "repair":{"retry_after_correction":true}, "violations":violations
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Catches: union expansion naming an arbitrary branch when no action tag matched, so an
    /// unknown action is reported as a broken field of an unrelated action.
    #[test]
    fn unknown_nested_action_keeps_the_union_violation() {
        let error = validate(
            "workflow",
            &json!({"action":"neutral","input":{"action":"no_such_action"}}),
        )
        .unwrap();
        assert_eq!(error["code"], "invalid_arguments");
        let paths: Vec<&str> = error["violations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|violation| violation["path"].as_str().unwrap())
            .collect();
        assert!(
            paths.iter().all(|path| path.len() <= "/input".len()),
            "{error}"
        );
    }

    /// Catches: an unknown nested action answered with `action, action, ...`, which names
    /// no action the caller could send instead.
    #[test]
    fn unknown_nested_action_names_every_action_and_its_fields() {
        let error = validate(
            "workflow",
            &json!({"action":"neutral","input":{"action":"help"}}),
        )
        .unwrap();
        let text = error["error"].as_str().unwrap();
        assert!(text.contains("list_runs,"), "{text}");
        assert!(text.contains("publish(id+expected_revision)"), "{text}");
        assert!(text.contains("start_pr_review(pull_request)"), "{text}");
    }

    /// Catches: a matched action whose own field is missing being reported as the generic union
    /// failure (with the whole union as its constraint) instead of the missing field.
    #[test]
    fn matched_action_with_a_missing_field_names_that_field() {
        let error = validate(
            "workflow",
            &json!({"action":"neutral","input":{"action":"publish","id":"d"}}),
        )
        .unwrap();
        assert!(
            error["violations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|violation| {
                    let message = violation["message"].as_str().unwrap();
                    violation["path"] == "/input"
                        && message.contains("expected_revision")
                        && message.contains("required")
                }),
            "{error}"
        );
        let bytes = serde_json::to_vec(&error).unwrap().len();
        assert!(bytes < 4096, "{bytes} bytes: {error}");

        // The captured native request may pass bot approval, but cannot dispatch
        // create_plan without its source or lose the actionable correction error.
        let recorded: Value = serde_json::from_str(include_str!(
            "../../tests/fixtures/acp/ego-0.5.11-native-story-permission.json"
        ))
        .unwrap();
        let arguments = &recorded["subject"]["toolCall"]["rawInput"]["arguments"];
        let error = validate("story", arguments).unwrap();
        assert_eq!(error["code"], "invalid_arguments");
        assert_eq!(error["effect"], "not_started");
        assert_eq!(error["repair"], json!({"retry_after_correction":true}));
        assert!(
            error["violations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|violation| {
                    violation["path"] == ""
                        && violation["message"].as_str().unwrap().contains("source")
                }),
            "{error}"
        );
    }

    /// Catches: agent task actions accept a missing or non-string task handle before dispatch.
    #[test]
    fn agent_task_actions_require_a_string_task_id() {
        for action in ["task_get", "task_cancel"] {
            for args in [
                json!({"action":action}),
                json!({"action":action,"task_id":1}),
            ] {
                assert_eq!(
                    validate("agent", &args).unwrap()["code"],
                    "invalid_arguments"
                );
            }
            assert!(validate("agent", &json!({"action":action,"task_id":"handle"})).is_none());
        }
    }

    /// Catches: newly advertised subscription actions omit their repairable required fields.
    #[test]
    fn actionable_subscription_schema_requires_identity_and_ack_cursor() {
        for action in ["subscribe", "ack", "unsubscribe"] {
            let error = validate("agent", &json!({"action":action})).unwrap();
            assert_eq!(error["code"], "invalid_arguments");
            let args = json!({"action":action,"subscription_id":"pump"});
            assert_eq!(validate("agent", &args).is_some(), action == "ack");
        }
        assert!(
            validate(
                "agent",
                &json!({"action":"ack","subscription_id":"pump","cursor":1})
            )
            .is_none()
        );
    }

    /// Catches: a client and server disagree on historical bad inputs or Unicode boundaries.
    #[test]
    fn action_validation_consumer_fixture_matches_advertised_contract() {
        let cases: Value =
            serde_json::from_str(include_str!("fixtures/action-input-contract-2007.json")).unwrap();
        for case in cases.as_array().unwrap() {
            let tool = case["tool"].as_str().unwrap();
            let valid = case["valid"].as_bool().unwrap();
            assert_eq!(
                validate(tool, &case["arguments"]).is_none(),
                valid,
                "{}",
                case["name"]
            );
            if tool == "progress" && case["arguments"].get("text").is_some() {
                let input: crate::progress::ProgressReportInput =
                    serde_json::from_value(case["arguments"].clone()).unwrap();
                assert_eq!(
                    input.into_entry(None).unwrap().validate().is_ok(),
                    valid,
                    "shared HTTP/IPC core: {}",
                    case["name"]
                );
            }
        }
    }

    /// Catches: repair errors echo secret input values or recommend an unchanged retry.
    #[test]
    fn action_validation_repairs_exclude_argument_values() {
        let error = validate("agent", &json!({"action":"secret-token-not-an-action"})).unwrap();
        assert!(!error.to_string().contains("secret-token-not-an-action"));
        assert_eq!(error["violations"][0]["path"], "/action");
        assert!(
            error["violations"][0]["constraint"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item == "list_peers")
        );
        assert_eq!(error["effect"], "not_started");
        assert_eq!(error["retryable"], false);
    }
}

#[cfg(test)]
#[path = "mcp_input_contract_rejection_tests.rs"]
mod rejection_tests;

#[cfg(test)]
#[path = "mcp_input_contract_snapshot_tests.rs"]
mod snapshot_tests;
