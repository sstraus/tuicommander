//! The MCP view of run replies. Every effect event embeds the full publication
//! it invoked, and its decision repeats the fields of its command, so 21 events
//! of one PR review weighed 173 KB (97 KB in this view). An agent reads the
//! definition once through `get_publication`; the stored events, the HTTP route
//! and the Designer keep the full documents.
use serde_json::{Map, Value};

/// Shrink each embedded publication of an `events` or `inspection` reply to
/// its reference. Other replies are returned unchanged.
pub(crate) fn compact(mut reply: Value) -> Value {
    if matches!(reply["type"].as_str(), Some("events" | "inspection")) {
        shrink(&mut reply["value"]);
    }
    if reply["type"] == "events"
        && let Some(events) = reply["value"].as_array_mut()
    {
        events.iter_mut().for_each(drop_repeated_command_fields);
    }
    reply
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
}
