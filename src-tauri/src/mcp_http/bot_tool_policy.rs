//! Classify effective native calls, not wrapper names or permission titles.
use serde_json::{Value, json};
use std::{collections::HashSet, sync::LazyLock};

static NATIVE: LazyLock<HashSet<String>> = LazyLock::new(|| {
    super::mcp_transport_catalogue::native_validation_tool_definitions()
        .as_array()
        .expect("native catalogue")
        .iter()
        .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
        .collect()
});

pub(crate) fn native_tools(tool: &str, arguments: &Value) -> Option<Vec<String>> {
    let mut tools = Vec::new();
    effective(tool, arguments, &mut tools).then_some(tools)
}

fn effective(tool: &str, arguments: &Value, tools: &mut Vec<String>) -> bool {
    // The tools/call router gives upstream names precedence over action slices.
    if tool.contains("__") || !arguments.is_object() {
        return false;
    }
    match tool {
        "call_tool" => {
            let Some(name) = arguments["tool_name"].as_str() else {
                return false;
            };
            if matches!(
                name,
                "call_tool" | "batch" | "search_tools" | "get_tool_schema"
            ) {
                return false;
            }
            let Some(args) = arguments.get("arguments").filter(|args| args.is_object()) else {
                return false;
            };
            return effective(name, args, tools);
        }
        "batch" => {
            let Some(calls) = arguments["calls"].as_array() else {
                return false;
            };
            if arguments
                .get("stop_on_error")
                .is_some_and(|value| !value.is_boolean())
            {
                return false;
            }
            return !calls.is_empty()
                && calls.len() <= 32
                && calls.iter().all(|call| {
                    call["tool"].as_str().is_some_and(|tool| {
                        !matches!(
                            tool,
                            "batch" | "call_tool" | "search_tools" | "get_tool_schema"
                        ) && effective(tool, call.get("arguments").unwrap_or(&json!({})), tools)
                    })
                });
        }
        "search_tools" | "get_tool_schema" => {
            tools.push(tool.to_owned());
            return true;
        }
        _ => {}
    }
    let (name, args) =
        if let Some((name, action)) = super::action_slices::split_action_tool_name(tool) {
            let mut args = arguments.clone();
            if args.get("action").is_some_and(|given| given != action) {
                return false;
            }
            args["action"] = json!(action);
            (name, args)
        } else {
            (tool, arguments.clone())
        };
    if !NATIVE.contains(name) {
        return false;
    }
    // Native dispatch validates arguments before any action. A malformed native
    // call needs its correction error, not a human permission to run it.
    let action = if name == "workflow" {
        args["input"]["action"].as_str().unwrap_or("")
    } else {
        args["action"].as_str().unwrap_or("")
    };
    // These calls can change grants, or their permission effect needs stored state.
    // Let the existing user path and execution-time policy decide them.
    tools.push(format!("{name}.{action}"));
    !match name {
        "agent" => match action {
            "spawn" => child_authority(&args),
            "launch" => child_authority(&args["spawn"]),
            _ => false,
        },
        "settings" => !matches!(action, "describe" | "get" | "refresh"),
        "repo" => matches!(action, "set_settings" | "orphan_cleanup_answer"),
        "workflow" => matches!(
            action,
            "delivery_limit"
                | "answer"
                | "operator_answer"
                | "save_trigger_binding"
                | "enable_trigger_binding"
                | "publish"
        ),
        "story" => matches!(action, "set_backend" | "approve_connector"),
        _ => false,
    }
}

fn child_authority(args: &Value) -> bool {
    let nonempty = |value: &Value| match value {
        Value::Null => false,
        Value::Array(values) => !values.is_empty(),
        Value::Object(values) => !values.is_empty(),
        _ => true,
    };
    if ["capabilities", "env", "args"]
        .iter()
        .any(|field| nonempty(&args[*field]))
        || !args["binary_path"].is_null()
    {
        return true;
    }
    let Some(name) = args.get("agent_type") else {
        return false;
    };
    let Some(name) = name.as_str() else {
        return true;
    };
    let Ok(config) = crate::config::ConfigFile::<crate::config::AgentsConfig>::new(
        crate::config::AGENTS_CONFIG_FILE,
    )
    .read_preserving_invalid() else {
        return true;
    };
    let resolved = crate::launch_service::spawn::resolve_run_config(name, &config);
    resolved.command.is_some() || !crate::agent::is_known_agent_type(&resolved.agent_type)
}
