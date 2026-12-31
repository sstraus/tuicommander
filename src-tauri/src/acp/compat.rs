//! Normalize a v1 wire connection before it reaches the shared v2 client.
//!
//! The SDK owns the process and shutdown. This frame adapter owns only wire
//! differences; bot state, permissions and chat persistence stay in the actor.
use std::collections::HashMap;

use agent_client_protocol::{
    AcpAgent, Channel, Client, ConnectTo, ConnectionDriver, TransportFrame,
};
use futures_util::{FutureExt, StreamExt};
use serde_json::{Value, json};

pub(super) const V1_CAPABILITIES: &str = "it.straus.tuicommander/v1Capabilities";

pub(super) struct CompatibleAgent {
    pub agent: AcpAgent,
    pub program: Option<crate::acp_chat::ChatAgent>,
}

impl ConnectTo<Client> for CompatibleAgent {
    async fn connect_to(
        self,
        client: impl ConnectTo<agent_client_protocol::Agent>,
    ) -> agent_client_protocol::Result<()> {
        let (channel, driver) = self.into_channel_and_future();
        let client = ConnectTo::<Client>::connect_to(channel, client);
        futures_util::try_join!(client, driver.expect("the process owns its driver"))?;
        Ok(())
    }

    fn into_channel_and_future(self) -> (Channel, Option<ConnectionDriver>) {
        let (process, driver) = ConnectTo::<Client>::into_channel_and_future(self.agent);
        let (client, adapter) = Channel::duplex();
        let relay = relay(process, adapter, self.program);
        let driver = driver
            .expect("the SDK process always owns its driver")
            .map_future(|work| async move {
                futures_util::try_join!(work, relay)?;
                Ok(())
            });
        (client, Some(driver))
    }
}

fn frame(value: Value) -> Result<TransportFrame, agent_client_protocol::Error> {
    serde_json::from_value(value)
        .map(TransportFrame::Single)
        .map_err(|error| agent_client_protocol::Error::internal_error().data(error.to_string()))
}

async fn relay(
    mut process: Channel,
    mut client: Channel,
    program: Option<crate::acp_chat::ChatAgent>,
) -> agent_client_protocol::Result<()> {
    let mut translation = Translation::new(program);
    loop {
        let (frames, to_process) = futures_util::select! {
            incoming = process.rx.next().fuse() => match incoming {
                Some(TransportFrame::Single(message)) => {
                    let value = serde_json::to_value(message).expect("JSON-RPC serializes");
                    (translation.incoming(value), false)
                }
                Some(other) => {
                    client.tx.unbounded_send(other).map_err(|_| agent_client_protocol::Error::internal_error())?;
                    continue;
                }
                None => return Ok(()),
            },
            outgoing = client.rx.next().fuse() => match outgoing {
                Some(TransportFrame::Single(message)) => {
                    let value = serde_json::to_value(message).expect("JSON-RPC serializes");
                    let output = translation.outgoing(value);
                    for value in output.to_client {
                        client.tx.unbounded_send(frame(value)?).map_err(|_| agent_client_protocol::Error::internal_error())?;
                    }
                    (output.to_agent, true)
                }
                Some(other) => {
                    process.tx.unbounded_send(other).map_err(|_| agent_client_protocol::Error::internal_error())?;
                    continue;
                }
                None => {
                    // Closing the SDK writer requests ordinary process shutdown.
                    drop(process.tx);
                    while let Some(incoming) = process.rx.next().await {
                        let output = match incoming {
                            TransportFrame::Single(message) => translation.incoming(serde_json::to_value(message).expect("JSON-RPC serializes")),
                            other => {
                                let _ = client.tx.unbounded_send(other);
                                continue;
                            }
                        };
                        for value in output {
                            let _ = client.tx.unbounded_send(frame(value)?);
                        }
                    }
                    return Ok(());
                }
            },
        };
        for value in frames {
            let target = if to_process { &process.tx } else { &client.tx };
            target
                .unbounded_send(frame(value)?)
                .map_err(|_| agent_client_protocol::Error::internal_error())?;
        }
    }
}

#[derive(Default)]
struct Translation {
    v1: bool,
    allow_v1: bool,
    system_prompt_metadata_path: Option<&'static [&'static str]>,
    requests: HashMap<String, Pending>,
    sessions: HashMap<String, Transcript>,
}

struct Pending {
    method: String,
    session: String,
    user_message: String,
}

#[derive(Default)]
struct Transcript {
    message: Option<(String, &'static str, Vec<Value>)>,
    replay: bool,
    prompts: usize,
    latest_user_message: String,
    completion: Option<Value>,
}

#[derive(Default)]
struct Outgoing {
    to_agent: Vec<Value>,
    to_client: Vec<Value>,
}

fn key(id: &Value) -> String {
    id.to_string()
}

fn update(session: &str, update: Value) -> Value {
    json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": update}})
}

impl Translation {
    fn new(program: Option<crate::acp_chat::ChatAgent>) -> Self {
        Self {
            allow_v1: program.is_some_and(crate::acp_chat::ChatAgent::supports_acp_v1),
            system_prompt_metadata_path: program
                .and_then(crate::acp_chat::ChatAgent::system_prompt_metadata_path),
            ..Self::default()
        }
    }

    fn outgoing(&mut self, mut value: Value) -> Outgoing {
        let mut output = Outgoing::default();
        let Some(method) = value
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            output.to_agent.push(value);
            return output;
        };
        let mut pending = Pending {
            method: method.clone(),
            session: value["params"]["sessionId"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
            user_message: String::new(),
        };
        if self.v1 {
            // v2 omits empty stdio collections; v1 requires both fields.
            if let Some(servers) = value
                .get_mut("params")
                .and_then(|params| params.get_mut("mcpServers"))
                .and_then(Value::as_array_mut)
            {
                for server in servers {
                    if server.get("command").is_some()
                        && let Some(server) = server.as_object_mut()
                    {
                        server.entry("args").or_insert_with(|| json!([]));
                        server.entry("env").or_insert_with(|| json!([]));
                    }
                }
            }
            if let Some(path) = self.system_prompt_metadata_path {
                append_instructions(&mut value["params"], path);
            }
            if method == "session/resume" && !value["params"]["replayFrom"].is_null() {
                value["method"] = json!("session/load");
                pending.method = "session/load".into();
                self.sessions
                    .entry(pending.session.clone())
                    .or_default()
                    .replay = true;
                value["params"]
                    .as_object_mut()
                    .unwrap()
                    .remove("replayFrom");
            }
            if method == "session/prompt" {
                pending.user_message = uuid::Uuid::new_v4().to_string();
                let transcript = self.sessions.entry(pending.session.clone()).or_default();
                transcript.prompts += 1;
                transcript
                    .latest_user_message
                    .clone_from(&pending.user_message);
                transcript.completion = None;
                // v2 accepts insertion immediately. The v1 response comes only
                // at turn end, and is translated to the actor's idle signal.
                output.to_client.push(json!({"jsonrpc": "2.0", "id": value["id"], "result": {"messageId": pending.user_message}}));
                output.to_client.push(update(&pending.session, json!({"sessionUpdate": "user_message", "messageId": pending.user_message, "content": value["params"]["prompt"]})));
                output.to_client.push(update(
                    &pending.session,
                    json!({"sessionUpdate": "state_update", "state": "running"}),
                ));
            }
        }
        if let Some(id) = value.get("id") {
            self.requests.insert(key(id), pending);
        }
        output.to_agent.push(value);
        output
    }

    fn incoming(&mut self, mut value: Value) -> Vec<Value> {
        if let Some(id) = value.get("id")
            && value.get("method").is_none()
            && let Some(pending) = self.requests.remove(&key(id))
        {
            if pending.method == "initialize" {
                self.v1 = self.allow_v1 && value["result"]["protocolVersion"] == 1;
                if self.v1 {
                    if value["result"]["agentCapabilities"]["_meta"]["antigravity"]["systemPrompt"]
                        ["append"]
                        == true
                    {
                        self.system_prompt_metadata_path =
                            Some(&["antigravity", "systemPrompt", "append"]);
                    }
                    value["result"] =
                        initialize(&value["result"], self.system_prompt_metadata_path.is_some());
                }
            } else if self.v1 {
                if pending.method == "session/prompt" {
                    let transcript = self.sessions.entry(pending.session.clone()).or_default();
                    transcript.prompts = transcript.prompts.saturating_sub(1);
                    if pending.user_message == transcript.latest_user_message {
                        transcript.completion = Some(value.clone());
                    }
                    // v2 inserts a follow-up into the running turn. Some v1
                    // agents replace the first prompt instead. Its completion
                    // must not end the replacement's still-running work.
                    if transcript.prompts != 0 {
                        return Vec::new();
                    }
                    let value = transcript.completion.take().unwrap_or(value);
                    let mut output = self.flush(&pending.session);
                    if let Some(message) = value["error"]["message"].as_str() {
                        output.push(update(&pending.session, json!({"sessionUpdate": "notice", "severity": "error", "title": message})));
                    }
                    // A v1 prompt error is a terminal error, not a second reply
                    // to the v2 insertion response already delivered above.
                    let reason = value["result"]["stopReason"].as_str().unwrap_or("error");
                    let mut idle = json!({"sessionUpdate": "state_update", "state": "idle", "stopReason": reason});
                    if let Some(error) = value.get("error") {
                        idle["error"] = error.clone();
                    }
                    if let Some(usage) = value["result"].get("usage") {
                        idle["usage"] = usage.clone();
                    }
                    output.push(update(&pending.session, idle));
                    return output;
                }
                if let Some(result) = value.get_mut("result") {
                    normalize_options(result);
                }
                if pending.method == "session/load" {
                    let mut output = self.flush(&pending.session);
                    self.sessions
                        .entry(pending.session.clone())
                        .or_default()
                        .replay = false;
                    if value.get("error").is_none() {
                        output.push(update(
                            &pending.session,
                            json!({"sessionUpdate": "state_update", "state": "idle"}),
                        ));
                        output.push(update(
                            &pending.session,
                            json!({"sessionUpdate": "replay_complete"}),
                        ));
                    }
                    output.push(value);
                    return output;
                }
                if (pending.method == "session/close" || pending.method == "session/delete")
                    && value.get("error").is_none()
                {
                    self.sessions.remove(&pending.session);
                }
            }
            return vec![value];
        }
        if !self.v1 {
            return vec![value];
        }
        match value["method"].as_str() {
            Some("session/update") => self.notification(value),
            Some("session/request_permission") => {
                let params = &mut value["params"];
                if let Some(tool) = params
                    .as_object_mut()
                    .and_then(|params| params.remove("toolCall"))
                {
                    params["title"] = tool["title"]
                        .as_str()
                        .map(Value::from)
                        .unwrap_or_else(|| tool["toolCallId"].clone());
                    params["subject"] = json!({"type": "tool_call", "toolCall": tool});
                }
                vec![value]
            }
            _ => vec![value],
        }
    }

    fn notification(&mut self, mut value: Value) -> Vec<Value> {
        let session = value["params"]["sessionId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let kind = value["params"]["update"]["sessionUpdate"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let mut output = Vec::new();
        if let Some(role) = match kind.as_str() {
            "user_message_chunk" => Some("user_message"),
            "agent_message_chunk" => Some("agent_message"),
            "agent_thought_chunk" => Some("agent_thought"),
            _ => None,
        } {
            // Live user messages were emitted at prompt insertion. A v1 load
            // replays chunks, which must acquire complete v2 message records.
            if role == "user_message" && !self.sessions.get(&session).is_some_and(|s| s.replay) {
                return Vec::new();
            }
            let transcript = self.sessions.entry(session.clone()).or_default();
            if transcript
                .message
                .as_ref()
                .is_some_and(|(_, current, _)| *current != role)
            {
                output.extend(self.flush(&session));
            }
            let transcript = self.sessions.entry(session.clone()).or_default();
            let (id, _, content) = transcript
                .message
                .get_or_insert_with(|| (uuid::Uuid::new_v4().to_string(), role, Vec::new()));
            let block = value["params"]["update"]["content"].clone();
            // Preserve non-text blocks. Merge adjacent text chunks so the final
            // transcript does not retain one allocation per token.
            if block["type"] == "text" && content.last().is_some_and(|last| last["type"] == "text")
            {
                let last = content.last_mut().unwrap();
                if let Value::String(text) = &mut last["text"] {
                    text.push_str(block["text"].as_str().unwrap_or_default());
                }
            } else {
                content.push(block);
            }
            value["params"]["update"]["messageId"] = json!(id);
        } else {
            let body = &mut value["params"]["update"];
            match kind.as_str() {
                "tool_call" => body["sessionUpdate"] = json!("tool_call_update"),
                "plan" => {
                    let entries = body["entries"].take();
                    *body = json!({"sessionUpdate": "plan_update", "plan": {"type": "items", "planId": "v1", "entries": entries}});
                }
                "config_option_update" => normalize_options(body),
                _ => {}
            }
        }
        output.push(value);
        output
    }

    fn flush(&mut self, session: &str) -> Vec<Value> {
        self.sessions
            .get_mut(session)
            .and_then(|transcript| transcript.message.take())
            .map(|(id, role, content)| {
                vec![update(
                    session,
                    json!({"sessionUpdate": role, "messageId": id, "content": content}),
                )]
            })
            .unwrap_or_default()
    }
}

fn append_instructions(params: &mut Value, path: &[&str]) {
    let Some(prompt) = params.get("systemPrompt") else {
        return;
    };
    if prompt["mode"] != "append" {
        return;
    }
    let Some(content) = prompt["content"].as_array() else {
        return;
    };
    let Some(text) = content
        .iter()
        .map(|block| {
            (block["type"] == "text")
                .then(|| block["text"].as_str())
                .flatten()
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    let text = text.join("\n");
    let Some(params) = params.as_object_mut() else {
        return;
    };
    let mut target = params.entry("_meta").or_insert_with(|| json!({}));
    for key in path {
        if !target.is_object() {
            *target = json!({});
        }
        target = target
            .as_object_mut()
            .unwrap()
            .entry((*key).to_owned())
            .or_insert(Value::Null);
    }
    *target = json!(text);
    params.remove("systemPrompt");
}

fn normalize_options(result: &mut Value) {
    if let Some(options) = result
        .get_mut("configOptions")
        .and_then(Value::as_array_mut)
    {
        for option in options {
            if let Some(id) = option.as_object_mut().and_then(|o| o.remove("id")) {
                option["configId"] = id;
            }
        }
    }
}

fn initialize(response: &Value, metadata_instructions: bool) -> Value {
    let capabilities = &response["agentCapabilities"];
    let session = &capabilities["sessionCapabilities"];
    let mut normalized = json!({"mcp": {"stdio": {}}});
    for (old, new) in [
        ("fork", "fork"),
        ("delete", "delete"),
        ("additionalDirectories", "additionalDirectories"),
    ] {
        if session.get(old).is_some_and(Value::is_object) {
            normalized[new] = json!({});
        }
    }
    for (old, new) in [
        ("image", "image"),
        ("audio", "audio"),
        ("embeddedContext", "embeddedContext"),
    ] {
        if capabilities["promptCapabilities"][old] == true {
            if normalized.get("prompt").is_none() {
                normalized["prompt"] = json!({});
            }
            normalized["prompt"][new] = json!({});
        }
    }
    if metadata_instructions {
        normalized["systemPrompt"] = json!({});
    }
    // v1 baseline methods are independent advertisements, unlike v2's
    // session baseline. Preserve that distinction for the existing UI guards.
    let flags = json!({
        "load": capabilities["loadSession"] == true,
        "resume": session.get("resume").is_some_and(Value::is_object),
        "list": session.get("list").is_some_and(Value::is_object),
        "close": session.get("close").is_some_and(Value::is_object),
    });
    json!({
        "protocolVersion": 2,
        "info": response.get("agentInfo").filter(|info| info.is_object()).cloned().unwrap_or_else(|| json!({"name": "unknown", "version": "unknown"})),

        "capabilities": {"session": normalized, "_meta": {(V1_CAPABILITIES): flags}},
    })
}

#[cfg(test)]
#[path = "compat_tests.rs"]
mod tests;
