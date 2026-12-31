//! The advertised and validating input schema of every native tool, recorded so each
//! change to a tool contract shows up as a reviewed diff of `fixtures/native-tool-schemas.json`.
use super::*;
use crate::mcp_http::mcp_transport_catalogue::native_tool_definitions;

const FIXTURE: &str = include_str!("fixtures/native-tool-schemas.json");
/// The most schema text one tool may advertise (the `search_tools` schema budget).
const SCHEMA_BYTE_BUDGET: usize = 65536;

fn current() -> Value {
    let by_name = |tools: Value| -> serde_json::Map<String, Value> {
        tools
            .as_array()
            .expect("tool array")
            .iter()
            .map(|tool| {
                (
                    tool["name"].as_str().expect("tool name").to_owned(),
                    tool["inputSchema"].clone(),
                )
            })
            .collect()
    };
    json!({
        "advertised": by_name(native_tool_definitions()),
        "validating": by_name(native_validation_tool_definitions()),
    })
}

fn recorded_for_build() -> Value {
    let mut recorded: Value = serde_json::from_str(FIXTURE).expect("snapshot is JSON");
    // The base fixture is desktop without dictation. Apply only the independently
    // recorded feature differences, then compare the entire contract as before.
    if !cfg!(feature = "desktop") {
        for view in ["advertised", "validating"] {
            recorded[view]
                .as_object_mut()
                .unwrap()
                .remove("browser")
                .unwrap();
        }
    }
    if cfg!(feature = "dictation") {
        let additions: serde_json::Map<String, Value> =
            serde_json::from_str(include_str!("fixtures/native-tool-schemas-dictation.json"))
                .expect("dictation snapshot is JSON");
        for (pointer, schema) in additions {
            recorded
                .pointer_mut(&pointer)
                .unwrap()
                .as_array_mut()
                .unwrap()
                .push(schema);
        }
    }
    recorded
}

// The derived rules may group and order required fields differently. Compare
// them per action, including every alternative, without forgiving field drift.
fn normalize_flat_conditions(snapshot: &mut Value) {
    fn per_action(conditions: &Value) -> Value {
        let mut rules = std::collections::BTreeMap::<String, Vec<String>>::new();
        for rule in conditions.as_array().unwrap() {
            let selector = &rule["if"]["properties"]["action"];
            assert_eq!(
                rule["if"],
                json!({"properties":{"action":selector}, "required":["action"]})
            );
            let actions = selector["enum"]
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![selector["const"].clone()]);
            for action in actions {
                let rules = rules
                    .entry(action.as_str().unwrap().to_owned())
                    .or_default();
                if let Some(fields) = rule["then"]["required"].as_array() {
                    assert_eq!(rule["then"].as_object().unwrap().len(), 1);
                    rules.extend(
                        fields
                            .iter()
                            .map(|field| json!({"required":[field]}).to_string()),
                    );
                } else {
                    let mut clause = rule["then"].clone();
                    clause.sort_all_objects();
                    rules.push(clause.to_string());
                }
            }
        }
        for rules in rules.values_mut() {
            rules.sort_unstable();
        }
        json!(rules)
    }
    for tool in ["session", "agent", "repo", "ui", "browser"] {
        if !cfg!(feature = "desktop") && tool == "browser" {
            continue;
        }
        let private = &mut snapshot["validating"][tool]["allOf"];
        *private = per_action(private);
    }
}

// Catches: a tool contract changing silently, for example a required field dropped from
// one action while the description still promises it.
#[test]
fn native_tool_input_schemas_match_the_recorded_snapshot() {
    let mut current = current();
    // Regenerate: TUIC_UPDATE_TOOL_SCHEMAS=<output path> cargo nextest run ... then review the diff.
    if let Some(path) = std::env::var_os("TUIC_UPDATE_TOOL_SCHEMAS") {
        let text = serde_json::to_string_pretty(&current).unwrap() + "\n";
        std::fs::write(path, text).unwrap();
        return;
    }
    let mut recorded = recorded_for_build();
    normalize_flat_conditions(&mut current);
    normalize_flat_conditions(&mut recorded);
    for view in ["advertised", "validating"] {
        for (tool, schema) in current[view].as_object().unwrap() {
            assert_eq!(schema, &recorded[view][tool], "{view} {tool}");
        }
    }
    assert!(
        recorded == current,
        "tool schemas changed; regenerate with TUIC_UPDATE_TOOL_SCHEMAS=<path> and review the diff"
    );
}

// Catches: flattening hides an action's required fields from model-visible discovery,
// including alternative field sets; the literal outlines are reviewed with schema changes.
#[test]
fn native_discovery_names_required_fields_for_every_action() {
    let mut expected: Value =
        serde_json::from_str(include_str!("fixtures/native-tool-required-fields.json")).unwrap();
    let tools = native_tool_definitions();
    if !cfg!(feature = "desktop") {
        expected.as_object_mut().unwrap().remove("browser");
    }
    assert_eq!(
        tools.as_array().unwrap().len(),
        expected.as_object().unwrap().len()
    );
    for tool in tools.as_array().unwrap() {
        let name = tool["name"].as_str().unwrap();
        let fields = expected[name].as_str().unwrap();
        if !fields.is_empty() {
            assert!(
                tool["description"]
                    .as_str()
                    .unwrap()
                    .ends_with(&format!("\n{fields}")),
                "{name}: expected action requirements:\n{fields}\ngot: {}",
                tool["description"]
            );
        }
        if name == "story" {
            assert!(
                tool["description"]
                    .as_str()
                    .unwrap()
                    .contains("source=repo-relative plan file")
            );
        }
    }
}

// Catches: a generated schema growing past the budget the discovery search can return.
#[test]
fn every_advertised_tool_schema_fits_the_byte_budget() {
    for (name, schema) in current()["advertised"].as_object().unwrap() {
        let bytes = schema.to_string().len();
        assert!(
            bytes <= SCHEMA_BYTE_BUDGET,
            "{name}: {bytes} bytes exceeds {SCHEMA_BYTE_BUDGET}"
        );
    }
}

#[test]
fn migrated_native_compatibility_global_fields_do_not_bypass_validation() {
    for (tool, args, field) in [
        (
            "session",
            json!({"action":"status", "session_id":"live", "rows":"24"}),
            "rows",
        ),
        ("repo", json!({"action":"list", "path":42}), "path"),
        (
            "ui",
            json!({"action":"toast", "title":"Done", "pinned":"false"}),
            "pinned",
        ),
        (
            "ui",
            json!({"action":"tab", "id":"demo", "title":"Demo", "html":null}),
            "html",
        ),
        (
            "agent",
            json!({"action":"launch", "launch_id":null}),
            "launch_id",
        ),
    ] {
        let error = validate(tool, &args).expect("must reject before dispatch");
        assert_eq!(error["code"], "invalid_arguments", "{tool}: {field}");
        assert_eq!(error["effect"], "not_started");
        assert!(
            error["violations"]
                .as_array()
                .unwrap()
                .iter()
                .any(|violation| {
                    violation["path"] == format!("/{field}")
                        && violation["schema_path"] == format!("/properties/{field}/type")
                }),
            "{tool}: {error}"
        );
    }
}

#[test]
fn migrated_native_compatibility_unknown_actions_get_flat_repairs() {
    for tool in ["session", "repo", "ui"] {
        let error = validate(tool, &json!({"action":"not_an_action"})).unwrap();
        let violation = &error["violations"][0];
        assert_eq!(violation["path"], "/action", "{tool}: {error}");
        assert_eq!(violation["schema_path"], "/properties/action/enum");
        assert_eq!(
            violation["constraint"][0],
            if tool == "ui" { "tab" } else { "list" }
        );
    }
}

#[test]
fn migrated_native_compatibility_launch_placeholders_do_not_publish_untyped_fields() {
    let schema = &current()["advertised"]["agent"];
    let validator = jsonschema::validator_for(schema).unwrap();
    let mut args = json!({"action":"launch", "idempotency_key":"k", "parent_session_id":"parent", "name":"worker", "keep_open":true, "workspace":{"existing_path":"/repo"}, "spawn":{"prompt":"task"}});
    assert!(validator.is_valid(&args));
    args["keep_open"] = json!("true");
    assert!(!validator.is_valid(&args));
}
