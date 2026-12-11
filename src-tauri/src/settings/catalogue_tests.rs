use super::super::native::{native_catalogue, native_catalogue_for};
use super::*;
use serde_json::json;

// Catches: missing unset fields. Serialization omits unset options in several stores.
#[test]
fn unannotated_optional_field_fails() {
    let schema = schema::<crate::config::AppConfig>();
    assert!(
        schema["properties"]["shell"].get("x-setting").is_some(),
        "unset shell needs mandatory catalogue metadata, independent of serialization"
    );
    let mut schema = schema;
    schema["properties"]["shell"]
        .as_object_mut()
        .unwrap()
        .remove("x-setting");
    let mut catalogue = Catalogue::default();
    let err = catalogue
        .register_schema("app", "machine", &schema, None, Availability::Available)
        .unwrap_err();
    assert_eq!(err.path, "/shell");
    assert!(
        catalogue.fields.is_empty(),
        "failed registration must not publish a partial catalogue"
    );
}

// Catches: unsafe defaults. Missing sensitivity never falls back to public.
#[test]
fn missing_sensitivity_fails() {
    let schema = schema::<crate::config::AuthConfig>();
    assert_eq!(
        schema["properties"]["password_hash"]["x-setting"]["sensitivity"], "derived_secret",
        "password hashes must never inherit public sensitivity"
    );
    let mut schema = schema;
    schema["properties"]["password_hash"]["x-setting"]
        .as_object_mut()
        .unwrap()
        .remove("sensitivity");
    let err = Catalogue::default()
        .register_schema("auth", "machine", &schema, None, Availability::Available)
        .unwrap_err();
    assert_eq!(err.path, "/password_hash");
}

// Catches: schema descriptions accidentally exposing secret defaults/examples.
#[test]
fn secret_defaults_and_examples_never_leave_catalogue() {
    let mut schema = schema::<crate::config::AuthConfig>();
    schema["properties"]["session_token"]["default"] = json!("secret-canary");
    schema["properties"]["session_token"]["examples"] = json!(["secret-example"]);
    let mut catalogue = Catalogue::default();
    catalogue
        .register_schema(
            "auth",
            "machine",
            &schema,
            Some(&json!({"session_token":"stored-canary"})),
            Availability::Available,
        )
        .unwrap();
    let wire = catalogue.typescript().unwrap();
    for canary in ["secret-canary", "secret-example", "stored-canary"] {
        assert!(!wire.contains(canary));
    }
    assert!(catalogue.fields["auth.session_token"].default.is_none());
}

// Catches: treating an unavailable backend as an empty choices list or omitting its settings.
#[test]
fn native_inventory_preserves_optional_dynamic_and_unavailable_fields() {
    let catalogue = native_catalogue().unwrap();
    assert_eq!(
        catalogue.fields["app.ego_executable"].annotation.apply,
        ApplyMode::NextSession
    );
    assert_eq!(
        catalogue.fields["agents.agents.{key}.ego_mode"].schema["enum"],
        json!(["plan", "default", "edits", "auto", "yolo", null])
    );
    assert!(
        catalogue
            .fields
            .contains_key("upstreams.servers.{id}.auth.client_secret")
    );
    assert!(catalogue.fields.contains_key("prompts.prompts.{id}.text"));
    assert!(catalogue.fields.contains_key("voice.device"));
    assert!(
        catalogue
            .fields
            .contains_key("corrections.replacements.{from}.to")
    );
    #[cfg(not(feature = "dictation"))]
    assert!(matches!(
        catalogue.fields["corrections.replacements.{from}.to"].availability,
        Availability::Unavailable { .. }
    ));
    #[cfg(not(feature = "dictation"))]
    assert!(matches!(
        catalogue.fields["voice.device"].availability,
        Availability::Unavailable { .. }
    ));
    assert!(
        catalogue
            .exclusions
            .iter()
            .any(|e| e.path == "/ai_chat_peer_ids" && !e.reason.is_empty())
    );
}

// Catches: ownerless inventory gaps silently passing the cutover gate.
#[test]
fn inventory_gap_without_owner_fails_and_cutover_refuses_open_gaps() {
    let mut catalogue = native_catalogue().unwrap();
    catalogue.require_complete_inventory().unwrap();
    catalogue.gaps.push(InventoryGap {
        store: "fixture".into(),
        path: "/missing_owner".into(),
        owner_step: "fixture owner".into(),
        reason: "Fixture proves the cutover refuses an unresolved owner".into(),
    });
    assert!(catalogue.require_complete_inventory().is_err());
    let gap = InventoryGap {
        store: "plugin.example".into(),
        path: "/token".into(),
        owner_step: String::new(),
        reason: "Missing plugin schema".into(),
    };
    assert!(gap.validate().is_err());
    catalogue.gaps.clear();
    catalogue.require_complete_inventory().unwrap();
}

// Catches: recursively accepting untyped JSON as complete settings coverage.
#[test]
fn opaque_or_unkeyed_records_are_rejected() {
    let mut schema = schema::<crate::config::PromptLibraryConfig>();
    schema["properties"]["prompts"]
        .as_object_mut()
        .unwrap()
        .remove("x-collection-key");
    assert!(
        Catalogue::default()
            .register_schema(
                "prompts",
                "instance",
                &schema,
                None,
                Availability::Available
            )
            .is_err()
    );
    let mut schema = super::schema::<crate::config::AppConfig>();
    schema["properties"]["shell"] = json!({});
    assert!(
        Catalogue::default()
            .register_schema("app", "machine", &schema, None, Availability::Available)
            .is_err()
    );
}

// The checked-in descriptors are shared by stable, beta and nightly builds.
// Pin exported build-dependent defaults; live descriptors retain the build defaults.
fn generated_typescript(mut catalogue: Catalogue) -> String {
    let channel = catalogue.fields.get_mut("app.update_channel").unwrap();
    channel.default = Some(json!("stable"));
    channel.schema["default"] = json!("stable");
    let audit = catalogue
        .fields
        .get_mut("app.mcp_call_audit_enabled")
        .unwrap();
    let release_default = json!(crate::config::RELEASE_MCP_CALL_AUDIT_ENABLED);
    audit.default = Some(release_default.clone());
    audit.schema["default"] = release_default;
    catalogue.typescript().unwrap()
}

// Catches: build-dependent channel or audit defaults leaking into the export.
#[test]
fn generated_typescript_is_independent_of_build_channel() {
    let expected = generated_typescript(native_catalogue_for(true).unwrap());
    for channel in ["stable", "beta", "nightly"] {
        for audit in [true, false] {
            let mut catalogue = native_catalogue_for(true).unwrap();
            let field = catalogue.fields.get_mut("app.update_channel").unwrap();
            field.default = Some(json!(channel));
            field.schema["default"] = json!(channel);
            let field = catalogue
                .fields
                .get_mut("app.mcp_call_audit_enabled")
                .unwrap();
            field.default = Some(json!(audit));
            field.schema["default"] = json!(audit);
            assert_eq!(
                generated_typescript(catalogue),
                expected,
                "{channel}/{audit}"
            );
        }
    }
}

// Catches: checked-in UI descriptors diverging from the Rust schema used by consumers.
#[test]
fn generated_typescript_matches_native_catalogue() {
    let expected = generated_typescript(native_catalogue_for(true).unwrap());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../src/generated/settingsCatalogue.ts");
    if std::env::var_os("TUIC_UPDATE_SETTINGS_CATALOGUE").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &expected).unwrap();
    }
    // Catches: schema/serde defaults and exported UI defaults agreeing with each
    // other while all reporting the wrong effective fresh-install values.
    let catalogue = native_catalogue_for(true).unwrap();
    let prefs: crate::config::UIPrefsConfig = serde_json::from_value(json!({})).unwrap();
    let mut wrong = Vec::new();
    for (id, effective) in [
        ("app.github_pr_event_streams", json!(false)),
        ("preferences.sidebar_width", json!(300)),
        ("preferences.settings_nav_width", json!(232)),
        ("voice.speech_engine", json!("edge")),
    ] {
        if catalogue.fields[id].default.as_ref() != Some(&effective)
            || catalogue.fields[id].schema["default"] != effective
        {
            wrong.push(format!(
                "{id}: {:?} != {effective}",
                catalogue.fields[id].default
            ));
        }
    }
    if prefs.sidebar_width != 300 || prefs.settings_nav_width != 232 {
        wrong.push(format!(
            "serde preferences: {} / {}",
            prefs.sidebar_width, prefs.settings_nav_width
        ));
    }
    // Catches: fresh installs or legacy files opt in without the user choosing it.
    let mut legacy_app = serde_json::to_value(crate::config::AppConfig::default()).unwrap();
    if legacy_app["github_pr_event_streams"] != json!(false) {
        wrong.push("fresh app config enabled PR event streams".into());
    }
    legacy_app
        .as_object_mut()
        .unwrap()
        .remove("github_pr_event_streams");
    let legacy_app: crate::config::AppConfig = serde_json::from_value(legacy_app).unwrap();
    if legacy_app.github_pr_event_streams {
        wrong.push("legacy app config enabled PR event streams".into());
    }
    // An absent legacy choice must still reach the existing installation resolver.
    let legacy: crate::config::DictationConfig = serde_json::from_value(json!({})).unwrap();
    assert_eq!(legacy.speech_engine, "");
    let exported: serde_json::Value = serde_json::from_str(
        expected
            .split_once("export const settingsCatalogue = ")
            .unwrap()
            .1
            .strip_suffix(" as const;\n")
            .unwrap(),
    )
    .unwrap();
    if exported["fields"]["app.mcp_call_audit_enabled"]["default"] != json!(false)
        || exported["fields"]["app.mcp_call_audit_enabled"]["schema"]["default"] != json!(false)
    {
        wrong.push("exported audit must use the release default in both locations".into());
    }
    assert!(wrong.is_empty(), "effective defaults drifted: {wrong:?}");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        expected,
        "Regenerate with TUIC_UPDATE_SETTINGS_CATALOGUE=1 and this test filter; package version: {}",
        env!("CARGO_PKG_VERSION")
    );
    // Catches: the settings store starting from a default the catalogue no longer exports.
    let store_defaults = generated_store_defaults(&exported);
    let store_path = path.with_file_name("settingStoreDefaults.ts");
    if std::env::var_os("TUIC_UPDATE_SETTINGS_CATALOGUE").is_some() {
        std::fs::write(&store_path, &store_defaults).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(store_path).unwrap(),
        store_defaults,
        "Regenerate with TUIC_UPDATE_SETTINGS_CATALOGUE=1 and this test filter"
    );
}

/// Defaults that `src/stores/settings.ts` needs before the backend answers.
const STORE_DEFAULT_IDS: [&str; 3] = [
    "app.index_memory_budget_mb",
    "app.attachment_max_bytes",
    "app.background.webview_unload_minutes",
];

/// The settings store is in the initial load graph of the mobile page, which cannot
/// carry the whole catalogue. This export holds only the numbers that the store reads.
fn generated_store_defaults(exported: &serde_json::Value) -> String {
    let mut out = String::from(
        "// Generated from Rust settings schemas. Do not edit.\n\
         // biome-ignore-all format: Rust owns the generated byte format.\n\
         export const settingStoreDefaults = {\n",
    );
    for id in STORE_DEFAULT_IDS {
        let value = &exported["fields"][id]["default"];
        assert!(value.is_number(), "{id} has no numeric default: {value}");
        out.push_str(&format!("  \"{id}\": {value},\n"));
    }
    out.push_str("} as const;\n");
    out
}

// Catches: tagged-union choices disappearing or variants weakening field sensitivity.
#[test]
fn tagged_union_choices_preserve_all_variants_and_metadata() {
    let catalogue = native_catalogue().unwrap();
    let field = &catalogue.fields["upstreams.servers.{id}.transport.type"];
    assert_eq!(field.schema["enum"], json!(["http", "stdio"]));
    match &field.choices {
        Some(Choices::Static { values }) => {
            assert_eq!(values, &vec![json!("http"), json!("stdio")])
        }
        other => panic!("tag choices missing: {other:?}"),
    }
    let mut schema = schema::<crate::config::TlsConfig>();
    for variant in schema["oneOf"].as_array_mut().unwrap() {
        variant["properties"]["mode"]["x-setting"] = json!({
            "sensitivity": if variant["properties"]["mode"]["const"] == "off" {"public"} else {"secret"},
            "apply":"service_restart", "effect":"Selects the TLS mode.", "operations":["get","set"], "confirmationClass":"network_exposure"
        });
    }
    assert!(
        Catalogue::default()
            .register_schema("tls", "machine", &schema, None, Availability::Available)
            .is_err()
    );
}

// Catches: corrupt ledger JSON silently becoming an empty, complete inventory.
#[test]
fn gap_ledger_rejects_malformed_json_with_inventory_context() {
    let mut catalogue = Catalogue::default();
    for source in ["[", "{}", "null", r#"[{"store":"fixture"}]"#] {
        let err = catalogue.register_gap_ledger(source).unwrap_err();
        assert_eq!(err.store, "inventory", "{source}");
        assert_eq!(err.path, "/gaps", "{source}");
        assert_eq!(err.reason, "invalid gap ledger", "{source}");
        assert!(catalogue.gaps.is_empty(), "{source}");
    }
}

// Catches: checking only the first ledger entry and accepting a later ownerless gap.
#[test]
fn gap_ledger_validates_later_entries() {
    let source = r#"[
        {"store":"first","path":"/valid","ownerStep":"Step 3","reason":"Missing schema"},
        {"store":"second","path":"/invalid","ownerStep":"","reason":"Missing schema"}
    ]"#;
    let err = Catalogue::default()
        .register_gap_ledger(source)
        .unwrap_err();
    assert_eq!(err.store, "second");
    assert_eq!(err.path, "/invalid");
    assert_eq!(
        err.reason,
        "inventory gap needs a concrete owner step, path and reason"
    );
}

// Catches: validating only ledger entries and overlooking invalid schema-derived gaps.
#[test]
fn gap_ledger_validates_existing_schema_gaps() {
    let mut catalogue = Catalogue::default();
    catalogue.gaps.push(InventoryGap {
        store: "schema".into(),
        path: "/unowned".into(),
        owner_step: String::new(),
        reason: "Missing schema".into(),
    });
    let err = catalogue.register_gap_ledger("[]").unwrap_err();
    assert_eq!(err.store, "schema");
    assert_eq!(err.path, "/unowned");
    assert_eq!(
        err.reason,
        "inventory gap needs a concrete owner step, path and reason"
    );
}

// Catches: replacing existing gaps or discarding valid owner records during registration.
#[test]
fn gap_ledger_preserves_existing_and_new_owner_records() {
    let mut catalogue = Catalogue::default();
    catalogue.register_gap_ledger("[]").unwrap();
    catalogue.require_complete_inventory().unwrap();
    catalogue.gaps.push(InventoryGap {
        store: "schema".into(),
        path: "/existing".into(),
        owner_step: "Step 3".into(),
        reason: "Existing gap".into(),
    });
    catalogue
        .register_gap_ledger(
            r#"[
        {"store":"ledger","path":"/new","ownerStep":"Step 4","reason":"New gap"}
    ]"#,
        )
        .unwrap();
    assert_eq!(
        serde_json::to_value(&catalogue.gaps).unwrap(),
        json!([
            {"store":"schema","path":"/existing","ownerStep":"Step 3","reason":"Existing gap"},
            {"store":"ledger","path":"/new","ownerStep":"Step 4","reason":"New gap"}
        ])
    );
    assert!(catalogue.require_complete_inventory().is_err());
}
