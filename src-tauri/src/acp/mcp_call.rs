//! The MCP call a permission request is about, in one shape for every program.
//!
//! Each program names the server, the tool and the arguments in its own way.
//! [`McpCall::attach`] reads them once and puts them on the request under
//! [`MCP_CALL_META_KEY`], so no host has to know the spellings.

use crate::acp::schema as acp;
use serde::Serialize;
use serde_json::{Map, Value};

use super::ego_ext::meta_key;

/// `_meta` key of a permission request that holds its [`McpCall`].
pub(super) const MCP_CALL_META_KEY: &str = "it.straus.tuicommander/mcpCall";

#[derive(Debug, Serialize)]
struct McpCall {
    /// Absent when the program does not name the server on its own.
    #[serde(skip_serializing_if = "Option::is_none")]
    server: Option<String>,
    tool: String,
    arguments: Map<String, Value>,
}

/// Set the MCP call of `request`, or nothing when the program does not state it.
///
/// A value under the key that came from the agent is removed: only this client
/// writes it.
pub(super) fn attach(request: &mut acp::RequestPermissionRequest) {
    if let Some(meta) = &mut request.meta {
        meta.remove(MCP_CALL_META_KEY);
    }
    let Some(acp::RequestPermissionSubject::ToolCall(subject)) = &request.subject else {
        return;
    };
    let call = serde_json::to_value(&subject.tool_call)
        .ok()
        .and_then(|call| McpCall::read(&call))
        .and_then(|call| serde_json::to_value(call).ok());
    if let Some(call) = call {
        request
            .meta
            .get_or_insert_default()
            .insert(MCP_CALL_META_KEY.to_owned(), call);
    }
}

impl McpCall {
    /// A name that joins server and tool without a separate server field, such
    /// as `mcp_<server>_<tool>`, is not split: both parts may hold a `_`.
    fn read(call: &Value) -> Option<Self> {
        let input = &call["rawInput"];
        let meta = &call["_meta"];

        // Conflicting provider shapes do not establish a single identity.
        let has = |value: &Value, key: &str| value.get(key).is_some();
        let identities = [
            has(meta, &meta_key("mcpTool")),
            has(&meta["claudeCode"], "mcpServer"),
        ];
        if identities.into_iter().filter(|present| *present).count() > 1 {
            return None;
        }

        // ego: the names are in its extension, the input is the arguments.
        let ego = &meta[meta_key("mcpTool")];
        if let (Some(server), Some(tool)) = (ego["server"].as_str(), ego["tool"].as_str()) {
            return Some(Self {
                server: Some(server.to_owned()),
                tool: tool.to_owned(),
                arguments: arguments(input)?,
            });
        }

        // Claude: the tool is named `mcp__<server>__<tool>`, the input is the arguments.
        if let (Some(server), Some(name)) = (
            meta["claudeCode"]["mcpServer"]["name"].as_str(),
            call["name"].as_str(),
        ) {
            let tool = name
                .strip_prefix("mcp__")
                .and_then(|name| name.strip_prefix(server))
                .and_then(|name| name.strip_prefix("__"))
                .unwrap_or(name);
            return Some(Self {
                server: Some(server.to_owned()),
                tool: tool.to_owned(),
                arguments: arguments(input)?,
            });
        }

        // Codex and agy: the input wraps the names and the arguments. A lone
        // tool name is not enough to call it an MCP call.
        [
            ("server", "tool", "arguments"),
            ("ServerName", "ToolName", "Arguments"),
        ]
        .into_iter()
        .find_map(|(server, tool, args)| {
            Some(Self {
                server: input[server].as_str().map(str::to_owned),
                tool: input[tool].as_str()?.to_owned(),
                arguments: arguments(&input[args])?,
            })
        })
        .filter(|call| call.server.is_some() || !call.arguments.is_empty())
    }
}

/// Only supplied object input establishes the arguments, including an explicit `{}`.
fn arguments(value: &Value) -> Option<Map<String, Value>> {
    match value {
        Value::Object(arguments) => Some(arguments.clone()),
        _ => None,
    }
}

#[cfg(test)]
#[path = "mcp_call_tests.rs"]
mod tests;
