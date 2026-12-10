//! MCP's reportable progress input. Journal kinds written by the host are not wire actions.
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, de::Error};
use serde_json::{Value, json};

use crate::progress::{
    MAX_STEP_CHARS, MAX_TEXT_CHARS, ProgressKind, ProgressQuestion, ProgressReportInput,
};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case", try_from = "String")]
#[schemars(!try_from, inline)]
enum ReportableKind {
    Done,
    Blocked,
}

impl TryFrom<String> for ReportableKind {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match ProgressKind::parse_reportable(&value)? {
            ProgressKind::Done => Ok(Self::Done),
            ProgressKind::Blocked => Ok(Self::Blocked),
            _ => unreachable!("parse_reportable only accepts client report kinds"),
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct McpProgressInput {
    /// Blocked only. Yes/No buttons for attributable reports; omit for free text. Replies arrive by agent mail.
    #[serde(default, deserialize_with = "decode_question")]
    #[schemars(schema_with = "question_schema")]
    question: Option<ProgressQuestion>,
    #[serde(rename = "type")]
    kind: ReportableKind,
    /// Outcome, not implementation. At most 500 Unicode scalar values, before trimming; not UTF-8 bytes, UTF-16 units or grapheme clusters.
    #[schemars(extend("minLength" = 1, "maxLength" = MAX_TEXT_CHARS, "pattern" = "\\S"))]
    text: String,
    /// Optional display label, not an ID.
    #[schemars(extend("type" = "string", "maxLength" = MAX_STEP_CHARS))]
    step: Option<String>,
}

impl From<McpProgressInput> for ProgressReportInput {
    fn from(input: McpProgressInput) -> Self {
        let McpProgressInput {
            question,
            kind,
            text,
            step,
        } = input;
        let kind = match kind {
            ReportableKind::Done => ProgressKind::Done,
            ReportableKind::Blocked => ProgressKind::Blocked,
        };
        Self {
            question,
            kind,
            text,
            step,
        }
    }
}

fn decode_question<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<ProgressQuestion>, D::Error> {
    Option::deserialize(deserializer)
        .map_err(|error| D::Error::custom(crate::progress::invalid_question(&error.to_string())))
}

fn question_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let generated = ProgressQuestion::json_schema(generator).to_value();
    let mut schema = generated["oneOf"][0].clone();
    // Keep the original MCP discovery dialect: an enum for the single button kind.
    let kind = schema["properties"]["kind"].as_object_mut().unwrap();
    let tag = kind.remove("const").expect("internally tagged question");
    kind.insert("enum".into(), json!([tag]));
    schemars::Schema::try_from(schema).expect("question schema object")
}

pub(super) fn input_schema() -> Value {
    let mut schema = super::mcp_input_contract::action_schema::<McpProgressInput>();
    schema.as_object_mut().unwrap().remove("title");
    // Defaulting the decoder lets the caller omit question, not advertise null.
    schema["properties"]["question"]
        .as_object_mut()
        .unwrap()
        .remove("default");
    schema
}
