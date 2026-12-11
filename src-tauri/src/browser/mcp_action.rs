//! The Browser MCP wire contract; the driver still receives the original input.
use schemars::JsonSchema;
use serde::Deserialize;

// Validate known keys globally as before. Irrelevant but known keys are harmless
// and older clients may include them, so don't deny them on individual variants.
#[derive(Deserialize, JsonSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
#[allow(dead_code, reason = "Driver adapters retain the original wire object")]
pub(super) enum BrowserAction {
    Tabs {},
    Current {},
    Open {
        /// http, https or file URL (navigate, open)
        url: String,
        #[schemars(extend("default" = true))]
        background: Option<bool>,
    },
    Select {
        /// Embedded tab id from tabs; default: the repository's current tab
        tab: String,
    },
    Close {},
    Navigate {
        /// http, https or file URL (navigate, open)
        url: String,
    },
    Back {},
    Forward {},
    Reload {},
    Snapshot {
        selector: Option<String>,
        interactive: Option<bool>,
        delta: Option<bool>,
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        depth: Option<u64>,
        urls: Option<bool>,
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        offset: Option<u64>,
    },
    Read {
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        offset: Option<u64>,
    },
    Text {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: String,
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        offset: Option<u64>,
    },
    Screenshot {
        full_page: Option<bool>,
        #[schemars(extend("enum" = ["webp", "png"]))]
        format: Option<String>,
        #[schemars(range(min = 1, max = 100))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        quality: Option<u64>,
    },
    Click {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: String,
        #[schemars(extend("enum" = ["left", "middle", "right"]))]
        button: Option<String>,
        double: Option<bool>,
        modifiers: Option<Vec<String>>,
    },
    #[schemars(extend("anyOf" = [{"required":["value"]}, {"required":["secret"]}]))]
    Fill {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: String,
        /// Text for fill, or the value/label for select_option
        value: Option<String>,
        /// Name of a TUIC secret to fill; the host reads it, never pass the value
        secret: Option<String>,
    },
    Type {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: Option<String>,
        text: String,
    },
    Press {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: Option<String>,
        /// Key or chord, e.g. Enter, Control+a
        key: String,
    },
    Hover {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: String,
    },
    Focus {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: String,
    },
    Check {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: String,
        on: Option<bool>,
    },
    SelectOption {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: String,
        /// Text for fill, or the value/label for select_option
        value: Option<String>,
        label: Option<String>,
    },
    Drag {
        from: String,
        to: String,
    },
    Upload {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: String,
        /// Absolute file paths inside the caller's repository (upload)
        paths: Vec<String>,
    },
    Scroll {
        /// Element ref from the last snapshot, e.g. e3
        r#ref: Option<String>,
        dx: Option<f64>,
        dy: Option<f64>,
    },
    Mouse {
        x: f64,
        y: f64,
        #[schemars(extend("enum" = ["left", "middle", "right"]))]
        button: Option<String>,
    },
    InsertText {
        text: String,
    },
    #[schemars(extend("anyOf" = [{"required":["text"]}, {"required":["url"]}, {"required":["selector"]}, {"required":["load"]}]))]
    Wait {
        text: Option<String>,
        /// http, https or file URL (navigate, open)
        url: Option<String>,
        selector: Option<String>,
        load: Option<bool>,
        #[schemars(range(min = 1))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        timeout_ms: Option<u64>,
    },
    Console {
        #[schemars(range(min = 1))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        limit: Option<u64>,
    },
    Errors {},
    Network {
        #[schemars(range(min = 1))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        limit: Option<u64>,
    },
    #[schemars(extend("anyOf" = [{"required":["reset"]}, {"required":["width","height"]}]))]
    Viewport {
        /// viewport: drop the emulation and return to the tab size
        reset: Option<bool>,
        #[schemars(range(min = 1, max = 10000))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        width: Option<u64>,
        #[schemars(range(min = 1, max = 10000))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        height: Option<u64>,
        #[schemars(range(min = 0, max = 4))]
        scale: Option<f64>,
        mobile: Option<bool>,
    },
    Dialog {
        accept: Option<bool>,
        dismiss: Option<bool>,
        text: Option<String>,
    },
    Annotations {},
    #[schemars(extend("anyOf" = [{"required":["function"]}, {"required":["script"]}]))]
    Eval {
        function: Option<String>,
        script: Option<String>,
        /// Element ref from the last snapshot, e.g. e3
        r#ref: Option<String>,
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        offset: Option<u64>,
    },
}

/// Fields that apply independently of the selected browser operation.
#[derive(JsonSchema)]
#[allow(dead_code, reason = "Schema projection for shared driver inputs")]
pub(super) struct TargetFields {
    /// Embedded tab id from tabs; default: the repository's current tab
    tab: Option<String>,
    /// Refuse unless the page URL contains this
    expect_url: Option<String>,
}
