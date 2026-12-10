//! Native UI inputs shared by validation, discovery and dispatch.
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Deserialize, JsonSchema)]
#[allow(
    dead_code,
    reason = "The Design Mode adapter preserves the original driver options"
)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum UiAction<'a> {
    #[schemars(extend("oneOf" = [{"required":["html"]}, {"required":["url"]}]))]
    Tab {
        /// Stable identifier for dedup — same id reuses existing tab (action=tab, required)
        id: &'a str,
        /// Tab or notification title (action=tab/toast/confirm, required except settings proposal confirmation)
        title: &'a str,
        /// Inline HTML content to render in sandboxed iframe (action=tab, mutually exclusive with url)
        html: Option<&'a str>,
        /// Tab URL (action=tab, xor html). http(s) → iframe. file:///path → read and inline. tuic://edit/<path>?line=N → native editor. tuic://open/<path> → markdown tab. Absolute paths need `//` prefix. For design_start/design_navigate: absolute HTTP(S) page URL; remote hosts require sidebar host consent.
        url: Option<&'a str>,
        /// Pin tab across all branches (default false)
        pinned: Option<bool>,
        /// Switch to this tab when it is first opened (action=tab, default false: reports open in the background and never steal terminal input focus). Updates of an open tab never switch.
        focus: Option<bool>,
        /// Live agent PTY id, TUIC session, alias, unique prefix or display name; required for start
        session_id: Option<&'a str>,
    },
    Toast {
        /// Tab or notification title (action=tab/toast/confirm, required except settings proposal confirmation)
        title: &'a str,
        /// Optional body text (action=toast/confirm)
        message: Option<&'a str>,
        /// Toast level: info, warn, error (default: info)
        level: Option<&'a str>,
        /// action=toast (default: normal, same names as agent action=send). normal = bell only. urgent = a transient card on the desktop window plus the bell entry.
        #[schemars(extend("enum" = ["normal", "urgent"]))]
        urgency: Option<&'a str>,
        /// Audible signal for action=toast (default: none). true = the tone matching `level`. Or name one: question, completion, error, warning, info, attention. `attention` is a triangular G4→G4→E5 callback, unlike any other sound in the app — use it when you are running unattended and need the user back (a blocking question, a decision only they can make). Plays through the user's notification settings, so volume, output device and mutes are respected.
        #[schemars(extend("anyOf" = [{"type":"boolean"}, {"type":"string","enum":["question","completion","error","warning","info","attention"]}]))]
        sound: Option<Value>,
    },
    #[schemars(extend("anyOf" = [{"required":["title"]}, {"required":["proposalId"]}]))]
    Confirm {
        /// Tab or notification title (action=tab/toast/confirm, required except settings proposal confirmation)
        title: Option<&'a str>,
        /// Optional body text (action=toast/confirm)
        message: Option<&'a str>,
        /// Opaque backend-issued settings proposal (action=confirm). Displays the backend redacted diff; ignores supplied title/message. Human answer required; never accepts a confirmed flag.
        #[serde(rename = "proposalId")]
        proposal_id: Option<&'a str>,
    },
    Screenshot {
        /// Stable identifier for dedup — same id reuses existing tab (action=tab, required)
        id: &'a str,
    },
    DesignStart {
        /// Live agent PTY id, TUIC session, alias, unique prefix or display name; required for start
        session_id: &'a str,
        #[schemars(extend("enum" = ["chrome", "edge"]))]
        browser: Option<&'a str>,
        /// Tab URL (action=tab, xor html). http(s) → iframe. file:///path → read and inline. tuic://edit/<path>?line=N → native editor. tuic://open/<path> → markdown tab. Absolute paths need `//` prefix. For design_start/design_navigate: absolute HTTP(S) page URL; remote hosts require sidebar host consent.
        url: Option<&'a str>,
    },
    DesignStop {
        /// Repository path returned by start/status; required for stop, reload and navigate
        repo_path: &'a str,
    },
    DesignStatus {
        /// Repository path returned by start/status; required for stop, reload and navigate
        repo_path: Option<&'a str>,
    },
    DesignReload {
        /// Repository path returned by start/status; required for stop, reload and navigate
        repo_path: &'a str,
    },
    DesignNavigate {
        /// Repository path returned by start/status; required for stop, reload and navigate
        repo_path: &'a str,
        /// Tab URL (action=tab, xor html). http(s) → iframe. file:///path → read and inline. tuic://edit/<path>?line=N → native editor. tuic://open/<path> → markdown tab. Absolute paths need `//` prefix. For design_start/design_navigate: absolute HTTP(S) page URL; remote hosts require sidebar host consent.
        url: &'a str,
    },
    DesignScreenshot {
        /// Repository path returned by start/status; required for stop, reload and navigate
        repo_path: &'a str,
        /// Screenshot encoding: WebP for text/layout, PNG for pixel-exact detail
        #[schemars(extend("enum" = ["webp", "png"], "default" = "webp"))]
        format: Option<&'a str>,
        /// WebP quality; use 50+ for small glyphs and icons. Ignored for PNG
        #[schemars(range(min = 1, max = 100), extend("default" = 25))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        quality: Option<u64>,
        /// Maximum screenshot long edge in pixels; downsize only, before encoding
        #[schemars(range(min = 1, max = 9007199254740991u64))]
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        max_long_edge: Option<u64>,
    },
    DesignErrors {
        /// Repository path returned by start/status; required for stop, reload and navigate
        repo_path: &'a str,
    },
    DesignEval {
        /// Repository path returned by start/status; required for stop, reload and navigate
        repo_path: &'a str,
        /// JavaScript expression for eval; requires sidebar host consent
        script: &'a str,
        /// Eval evidence page start: pass next_offset from the previous eval; the script runs again
        #[schemars(with = "Option<u64>")]
        #[serde(
            default,
            deserialize_with = "crate::mcp_http::mcp_input_contract::legacy_optional_u64"
        )]
        result_offset: Option<u64>,
    },
    Help,
}

impl UiAction<'_> {
    /// Adapt the native UI dialect to the existing Design Mode executor.
    pub(super) fn design_args(&self, original: &Value) -> Option<Value> {
        let action = match self {
            Self::DesignStart { .. } => "start",
            Self::DesignStop { .. } => "stop",
            Self::DesignStatus { .. } => "status",
            Self::DesignReload { .. } => "reload",
            Self::DesignNavigate { .. } => "navigate",
            Self::DesignScreenshot { .. } => "screenshot",
            Self::DesignErrors { .. } => "errors",
            Self::DesignEval { .. } => "eval",
            _ => return None,
        };
        let mut args = original.clone();
        args["action"] = action.into();
        Some(args)
    }
}

#[cfg(test)]
#[test]
fn migrated_native_compatibility_design_mode_keeps_embedded_driver_options() {
    use serde_json::json;

    for (action, mut fields) in [
        ("screenshot", json!({"full_page":true,"quality":25.0})),
        (
            "eval",
            json!({"script":"1","function":"() => 2","ref":"e3","offset":12}),
        ),
    ] {
        fields["repo_path"] = json!("/repo");
        fields["action"] = json!(format!("design_{action}"));
        let typed = UiAction::deserialize(&fields).unwrap();
        let adapted = typed.design_args(&fields).unwrap();
        fields["action"] = json!(action);
        assert_eq!(adapted, fields);
    }
}
