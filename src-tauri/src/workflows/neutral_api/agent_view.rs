//! The MCP view of run replies. Every effect event embeds the full publication
//! it invoked, and its decision repeats the fields of its command, so 21 events
//! of one PR review weighed 173 KB (97 KB in this view). An agent reads the
//! definition once through `get_publication`; the stored events, the HTTP route
//! and the Designer keep the full documents.
use serde_json::{Map, Value};

/// Project every inspection receipt; shrink event publications to references.
/// Full inspection bypasses this function at the MCP action boundary.
pub(crate) fn compact(mut reply: Value) -> Value {
    if reply["type"] == "inspection" {
        return inspection(reply, false);
    }
    if reply["type"] == "events" {
        shrink(&mut reply["value"]);
    }
    if reply["type"] == "events"
        && let Some(events) = reply["value"].as_array_mut()
    {
        events.iter_mut().for_each(drop_repeated_command_fields);
    }
    reply
}

/// Keep the existing progress projection, with the decision fields from its
/// snapshot. Full inspection is opt-in on MCP only; other transports do not use
/// this projection and retain their snapshot and events.
pub(crate) fn inspection(mut reply: Value, full: bool) -> Value {
    if full || reply["type"] != "inspection" {
        return reply;
    }
    let view = &reply["value"];
    let snapshot = &view["snapshot"];
    let mut progress = Value::Object(view["progress"].as_object().cloned().unwrap_or_default());
    progress
        .as_object_mut()
        .unwrap()
        .entry("next_actions")
        .or_insert_with(|| serde_json::json!(["inspect"]));
    let mut output_budget = 2048;
    let outputs = clipped_output(&snapshot["outputs"], &mut output_budget);
    let running = snapshot["status"]["type"] == "running";
    progress["status_observation"] = serde_json::json!({
        "status": snapshot["status"],
        "observed_at": utc_time(&progress["server_now_ms"]),
        "last_checked_at": utc_time(&progress["last_checked_at_ms"]),
        "next_check_at": utc_time(&progress["next_check_at_ms"]),
        "scope": "as_of_observation_not_live"
    });
    let mut effects = Vec::new();
    let mut reason = snapshot["status"]["reason"].clone();
    let error = snapshot["status"]["diagnostic"].clone();
    let mut commit = snapshot["outputs"]["commit"].clone();
    if let Some(retained) = snapshot["effects"].as_object() {
        // Newest first: the last attempt decides, so it gets the shared output
        // allowance before earlier attempts of a correction loop.
        let mut retained: Vec<_> = retained.values().collect();
        retained
            .sort_by_key(|effect| std::cmp::Reverse(effect["key"]["fence"]["activation"].as_u64()));
        for effect in retained {
            let outcome = &effect["observation"]["outcome"];
            if reason.is_null() && outcome["type"] == "uncertain" {
                reason = outcome["diagnostic"].clone();
            }
            if !running && commit.is_null() && outcome["result"]["outputs"]["commit"].is_string() {
                commit = outcome["result"]["outputs"]["commit"].clone();
            }
            effects.push(serde_json::json!({"key":effect["key"],
                "step":effect["invocation"]["descriptor"]["id"]["name"],
                "outputs":clipped_output(&outcome["result"]["outputs"], &mut output_budget),
                "outcome":outcome["type"],
                "result":outcome["result"]["outcome"],
                "diagnostic":outcome["diagnostic"].as_str().or_else(|| outcome["result"]["diagnostic"].as_str()),
                "mutation_resolution":effect["mutation_resolution"]}));
        }
    }
    progress["run_id"] = snapshot["run"]["id"].clone();
    progress["status"] = snapshot["status"].clone();
    progress["current_node"] = snapshot["node"].clone();
    progress["outcome"] = snapshot["status"]["outcome"].clone();
    progress["reason"] = reason;
    progress["error"] = error;
    progress["commit"] = commit;
    progress["event_cursor"] = snapshot["sequence"].clone();
    progress["effects"] = serde_json::json!(effects);
    progress["outputs"] = outputs;
    if let Some(publication) = view.get("delivery_publication") {
        progress["delivery_publication"] = publication.clone();
    }
    if let Some(updated) = view.get("updated_scripts") {
        progress["updated_scripts"] = updated.clone();
    }
    shrink(&mut progress);
    reply["value"] = progress;
    reply
}

/// Keep date arithmetic out of generated status answers. An absent or invalid
/// timestamp is unknown, never the epoch or the time of this formatting call.
fn utc_time(value: &Value) -> Option<String> {
    chrono::DateTime::from_timestamp_millis(value.as_i64()?)
        .map(|at| at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
}

/// Keep small structured outputs intact; large outputs carry a UTF-8/JSON-safe
/// preview. One shared byte allowance covers the run and all effect outputs.
fn clipped_output(value: &Value, remaining: &mut usize) -> Value {
    let allowance = (*remaining).min(512);
    if allowance < 32 {
        return Value::Null;
    }
    let encoded = value.to_string();
    let out = if encoded.len() <= allowance {
        value.clone()
    } else {
        let mut preview = String::new();
        let mut bytes = serde_json::json!({"preview":"","truncated":true})
            .to_string()
            .len();
        for ch in encoded.chars() {
            let cost = serde_json::to_string(&ch.to_string()).unwrap().len() - 2;
            if bytes + cost > allowance {
                break;
            }
            preview.push(ch);
            bytes += cost;
        }
        serde_json::json!({"preview":preview,"truncated":true})
    };
    *remaining -= out.to_string().len();
    out
}

/// A command field equal to the same field of its decision says nothing new.
/// The command keeps its `type` and every field that differs.
fn drop_repeated_command_fields(event: &mut Value) {
    let Some(decision) = event["kind"]["decision"]["decision"].as_object().cloned() else {
        return;
    };
    if let Some(command) = event["kind"]["command"]["command"].as_object_mut() {
        command.retain(|key, field| key == "type" || decision.get(key) != Some(field));
    }
}

fn shrink(value: &mut Value) {
    match value {
        Value::Object(object) => {
            for (key, child) in object.iter_mut() {
                if key == "publication" && child.get("definition").is_some() {
                    *child = reference(child);
                } else {
                    shrink(child);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(shrink),
        _ => {}
    }
}

fn reference(publication: &Value) -> Value {
    let mut out = Map::new();
    for key in ["project", "id", "revision"] {
        if let Some(field) = publication.get(key) {
            out.insert(key.into(), field.clone());
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::compact;
    use serde_json::json;

    fn full() -> serde_json::Value {
        json!({"project":"/p","id":"pub","revision":3,"format_version":11,
            "definition":{"control":{}},"pins":{"pins":[]}})
    }

    // Catches: an MCP events page that still repeats the whole definition in
    // every effect, or a compaction that also drops the reference an agent
    // needs to fetch it.
    #[test]
    fn events_keep_only_the_publication_reference() {
        let reply = json!({"type":"events","value":[
            {"kind":{"command":{"effect":{"invocation":{"publication":full()}}}}}
        ]});
        let out = compact(reply);
        assert_eq!(
            out["value"][0]["kind"]["command"]["effect"]["invocation"]["publication"],
            json!({"project":"/p","id":"pub","revision":3})
        );
    }

    // Catches: an events page that repeats each effect in both command and
    // decision, or a deduplication that drops a command field the decision
    // does not hold (who answered an approval).
    #[test]
    fn a_command_keeps_only_fields_its_decision_lacks() {
        let reply = json!({"type":"events","value":[{"kind":{
            "command":{"type":"effect","command":{"type":"answer","effect":{"big":1},"approved":true}},
            "decision":{"type":"effect","decision":{"type":"answer","effect":{"big":1}}}
        }}]});
        let out = compact(reply);
        assert_eq!(
            out["value"][0]["kind"]["command"]["command"],
            json!({"type":"answer","approved":true})
        );
        assert_eq!(
            out["value"][0]["kind"]["decision"]["decision"]["effect"],
            json!({"big":1})
        );
    }

    // Catches: compaction rewriting a reply whose definition is the content
    // the caller asked for.
    #[test]
    fn a_publication_reply_stays_complete() {
        let reply = json!({"type":"publication","value":{"publication":full()}});
        assert_eq!(compact(reply.clone()), reply);
    }

    // Recorded case 1: the provider approval arrived at 15:33:29Z,
    // after the 15:32:44.810Z poll and before this 15:35:51Z inspection.
    // Catches: the compact receipt presents the old poll as a live provider read.
    #[test]
    fn inspection_dates_the_recorded_waiting_condition() {
        let reply = json!({"type":"inspection","value":{
            "snapshot":{"run":{"id":"b1413a0a-3dd4-4e36-8ef8-665f42a235de"},
                "status":{"type":"running"},"node":"wait_1","sequence":51,
                "wait_due_ms":1798645065344_i64},
            "progress":{"server_now_ms":1798644951071_i64,"updated_ms":1798644765344_i64,
                "last_checked_at_ms":1798644764810_i64,"next_check_at_ms":1798645065344_i64}}});
        let out = compact(reply);
        assert_eq!(
            out["value"]["status_observation"],
            json!({
            "status":{"type":"running"},"observed_at":"2026-12-30T15:35:51.071Z",
            "last_checked_at":"2026-12-30T15:32:44.810Z","next_check_at":"2026-12-30T15:37:45.344Z",
            "scope":"as_of_observation_not_live"})
        );
    }

    // Case 10's actual order: running inspection, initial answer ending
    // 16:31:34.622Z, completion at 16:31:37.944Z, natural correction
    // ending 16:32:02.446Z. These receipts straddle the completion boundary;
    // a completion before an answer must not inherit the earlier running fact.
    #[test]
    fn inspection_dates_running_and_completed_receipts_at_the_reply_boundary() {
        let reply = |status, observed, due| {
            json!({"type":"inspection","value":{
            "snapshot":{"run":{"id":"6f84383a-30f7-48de-9c48-7a834ef4e758"},
                "status":status,"wait_due_ms":due},
            "progress":{"server_now_ms":observed}}})
        };
        let running = compact(reply(
            json!({"type":"running"}),
            1798648288026_i64,
            json!(null),
        ));
        assert_eq!(
            running["value"]["status_observation"],
            json!({
            "status":{"type":"running"},"observed_at":"2026-12-30T16:31:28.026Z",
            "last_checked_at":null,"next_check_at":null,
            "scope":"as_of_observation_not_live"})
        );
        let completed = compact(reply(
            json!({"type":"completed","outcome":"verification_needed"}),
            1798648312246_i64,
            json!(1798648500000_i64),
        ));
        assert_eq!(
            completed["value"]["status_observation"],
            json!({
            "status":{"type":"completed","outcome":"verification_needed"},
            "observed_at":"2026-12-30T16:31:52.246Z","last_checked_at":null,
            "next_check_at":null,"scope":"as_of_observation_not_live"})
        );
    }
}
