//! Compact action requirements from the private schema, before discovery flattens it.
use serde_json::Value;
use std::collections::BTreeSet;

type Fields = BTreeSet<String>;

fn alternatives(schema: &Value, action: &Value) -> Vec<Fields> {
    let tag = &schema["properties"]["action"];
    if tag.get("const").is_some_and(|tag| tag != action)
        || tag["enum"]
            .as_array()
            .is_some_and(|tags| !tags.contains(action))
    {
        return Vec::new();
    }
    let mut result = vec![
        schema["required"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|field| *field != "action")
            .map(str::to_owned)
            .collect(),
    ];
    for keyword in ["allOf", "oneOf", "anyOf"] {
        if let Some(branches) = schema[keyword].as_array() {
            if keyword == "allOf" {
                for branch in branches {
                    result = combine(result, alternatives(branch, action));
                }
            } else {
                result = combine(
                    result,
                    branches
                        .iter()
                        .flat_map(|branch| alternatives(branch, action))
                        .collect(),
                );
            }
        }
    }
    let selector = &schema["if"]["properties"]["action"];
    if !selector.is_null() {
        let matched = selector.get("const") == Some(action)
            || selector["enum"]
                .as_array()
                .is_some_and(|tags| tags.contains(action));
        let branch = if matched { "then" } else { "else" };
        if let Some(schema) = schema.get(branch) {
            result = combine(result, alternatives(schema, action));
        }
    }
    result
}

fn combine(left: Vec<Fields>, right: Vec<Fields>) -> Vec<Fields> {
    left.into_iter()
        .flat_map(|left| {
            right
                .iter()
                .map(move |right| left.union(right).cloned().collect())
        })
        .collect()
}

fn actions(schema: &Value, names: &mut BTreeSet<String>) {
    let tag = &schema["properties"]["action"];
    names.extend(
        tag.get("const")
            .into_iter()
            .chain(tag["enum"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .map(str::to_owned),
    );
    for keyword in ["allOf", "oneOf", "anyOf"] {
        for branch in schema[keyword].as_array().into_iter().flatten() {
            actions(branch, names);
        }
    }
}

/// One line per action; `|` preserves alternative required-field sets.
/// Tools without an action keep their ordinary root `required` contract.
pub(crate) fn action_requirements(schema: &Value) -> String {
    let mut names = BTreeSet::new();
    actions(schema, &mut names);
    names
        .into_iter()
        .map(|name| {
            let fields: BTreeSet<String> = alternatives(schema, &Value::String(name.clone()))
                .into_iter()
                .map(|fields| {
                    if fields.is_empty() {
                        "-".to_owned()
                    } else {
                        fields.into_iter().collect::<Vec<_>>().join(",")
                    }
                })
                .collect();
            format!(
                "{name}: {}",
                fields.into_iter().collect::<Vec<_>>().join(" | ")
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
