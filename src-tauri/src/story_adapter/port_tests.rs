//! A project bound to the reference adapter through the TUIC settings file:
//! story actions, capabilities and watch paths reach the adapter, never SQLite.

use super::binding::SETTINGS_FILE;
use crate::stories::{StoryStore, story_action, story_capabilities_for};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use tempfile::TempDir;

struct Bound {
    _config: TempDir,
    _guard: Box<dyn std::any::Any>,
    dir: TempDir,
}

impl Bound {
    fn project(&self) -> PathBuf {
        tuic_ipc::paths::canonicalize_verbatim(self.dir.path()).unwrap()
    }
    fn store_file(&self) -> PathBuf {
        self.project().join(".tuic-reference-stories.json")
    }
}

fn scratch() -> TempDir {
    TempDir::new_in(crate::test_support::test_temp_root()).unwrap()
}

/// Binds a fresh project to `command` in the settings file of a fresh config dir.
fn bind(command: &str, args: &[String]) -> Bound {
    let config = scratch();
    let guard = Box::new(crate::config::set_config_dir_override(
        config.path().to_path_buf(),
    ));
    let dir = scratch();
    let project = tuic_ipc::paths::canonicalize_verbatim(dir.path()).unwrap();
    std::fs::write(
        config.path().join(SETTINGS_FILE),
        json!({ project.to_string_lossy(): { "command": command, "args": args } }).to_string(),
    )
    .unwrap();
    Bound {
        _config: config,
        _guard: guard,
        dir,
    }
}

fn bind_reference() -> Bound {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../scripts/story-adapter-reference/adapter.mjs");
    bind("node", &[script.to_string_lossy().into_owned()])
}

fn act(project: &Path, action: Value) -> Result<Value, String> {
    let action = serde_json::from_value(action).expect("story action");
    story_action(project.to_str().unwrap(), action, None)
        .map(|reply| serde_json::to_value(reply).unwrap())
}

#[test]
fn a_bound_project_reads_and_writes_its_adapter_store_not_sqlite() {
    // Catches: story actions still opening the native SQLite store for a bound
    // project (a silent fallback), a stale revision accepted, or a note not sent
    // to the adapter. Transitions: execution_tests.rs.
    let bound = bind_reference();
    let project = bound.project();

    let plans = act(&project, json!({"action": "list_plans"})).unwrap();
    assert_eq!(plans["value"][0]["id"], "default", "{plans}");

    let created = act(
        &project,
        json!({"action": "create_story", "input": {
            "planId": "default", "title": "Fix login", "criteria": ["works"],
            "priority": 1, "origin": {"type": "native"}, "fileScope": []
        }}),
    )
    .unwrap();
    let id = created["value"]["id"].as_str().unwrap().to_string();
    let revision = created["value"]["revision"].as_i64().unwrap();
    let file = std::fs::read_to_string(bound.store_file()).unwrap();
    assert!(file.contains("Fix login"), "{file}");
    assert!(StoryStore::open().unwrap().get_story(&id).is_err());

    let stale = act(
        &project,
        json!({"action": "update_story", "story_id": id, "expected_revision": revision + 1,
               "patch": {"title": "Other"}}),
    )
    .unwrap_err();
    assert!(stale.starts_with("stale_revision: "), "{stale}");

    let updated = act(
        &project,
        json!({"action": "update_story", "story_id": id, "expected_revision": revision,
               "patch": {"title": "Fix sign-in"}}),
    )
    .unwrap();
    assert_eq!(updated["value"]["title"], "Fix sign-in");
    let revision = updated["value"]["revision"].as_i64().unwrap();

    act(
        &project,
        json!({"action": "add_note", "story_id": id, "expected_revision": revision,
               "text": "checked by hand"}),
    )
    .unwrap();
    let notes = act(&project, json!({"action": "list_notes", "story_id": id})).unwrap();
    assert_eq!(notes["value"][0]["text"], "checked by hand", "{notes}");
}

// Catches: the ticker aggregate using retained SQLite rows instead of the
// selected external project projection, or ignoring an explicit native override.
#[test]
fn open_count_tracks_selected_external_and_native_stores() {
    let bound = bind_reference();
    let project = bound.project();
    let store = StoryStore::open().unwrap();
    let plan = store
        .create_plan(crate::stories::NewPlan {
            project: project.to_string_lossy().into_owned(),
            title: "Retained native".into(),
            source: "native.md".into(),
        })
        .unwrap();
    for title in ["Native one", "Native two"] {
        store
            .create_story(crate::stories::NewStory {
                plan_id: plan.id.clone(),
                title: title.into(),
                criteria: vec!["Verified".into()],
                priority: 2,
                story_type: None,
                origin: crate::stories::StoryOrigin::Native,
                file_scope: vec![],
            })
            .unwrap();
    }
    act(&project, json!({"action":"create_story","input":{
        "planId":"default","title":"External open","criteria":["Verified"],"priority":2,"origin":{"type":"native"},"fileScope":[]
    }})).unwrap();
    let count = act(&project, json!({"action":"open_story_count"})).unwrap();
    assert_eq!(count["value"]["openCount"], 1);
    assert_eq!(count["value"]["backend"], "external:tuic-reference");
    assert!(count["value"]["generation"].is_string());
    assert!(count["value"].get("stories").is_none());
    super::binding::set_override(&project, "native").unwrap();
    let native = act(&project, json!({"action":"open_story_count"})).unwrap();
    assert_eq!(native["value"]["openCount"], 2);
    assert_eq!(native["value"]["backend"], "native");
}

#[test]
fn a_bound_adapter_that_cannot_start_is_unavailable_not_native() {
    // Catches: a broken adapter making TUIC show the project's native plans.
    // Even retained native records must not become an error fallback.
    let bound = bind("/nonexistent/story-adapter", &[]);
    let project = bound.project();
    let store = StoryStore::open().unwrap();
    let native = store
        .create_plan(crate::stories::NewPlan {
            project: project.to_string_lossy().into_owned(),
            title: "Native".into(),
            source: "plan.md".into(),
        })
        .unwrap();
    store
        .set_plan_archived(
            &native.id,
            native.revision,
            true,
            crate::stories::StoryTransitionActor::Human,
        )
        .unwrap();

    let error = act(&project, json!({"action": "list_plans"})).unwrap_err();
    assert!(error.contains("unavailable: cannot start"), "{error}");
    let error = story_capabilities_for(project.to_str().unwrap()).unwrap_err();
    assert!(error.contains("unavailable: cannot start"), "{error}");
    let status = act(&project, json!({"action":"backend_status"})).unwrap();
    assert_eq!(status["type"], "backend_status");
    assert_eq!(status["value"]["provenance"], "explicit");
    assert_eq!(status["value"]["availability"], "unavailable");
    assert_ne!(status["value"]["backend"], "native");
}

#[test]
fn capabilities_of_a_bound_project_come_from_its_adapter() {
    // Catches: the native descriptor answered for an external project, so the
    // UI and MCP offer plan creation, archive and transitions it cannot do.
    let bound = bind_reference();
    let caps = story_capabilities_for(bound.project().to_str().unwrap()).unwrap();
    let caps = serde_json::to_value(caps).unwrap();
    assert_eq!(caps["backend"], "external:tuic-reference");
    let ops = &caps["operations"];
    for supported in [
        "create_story",
        "update_story",
        "dependencies",
        "notes",
        "transitions",
    ] {
        assert_eq!(ops[supported], true, "{supported}: {caps}");
    }
    for refused in [
        "create_plan",
        "update_plan",
        "archive_plan",
        "archive_story",
    ] {
        assert_eq!(ops[refused], false, "{refused}: {caps}");
    }
}

#[test]
fn explicit_native_overrides_detection_and_invalid_override_never_falls_back() {
    let bound = bind("unused", &[]);
    let project = bound.project();
    std::fs::create_dir(project.join("stories")).unwrap();
    std::fs::write(project.join("stories/1-abcd-pending-P2-work.md"), "data").unwrap();
    std::fs::write(
        bound._config.path().join(SETTINGS_FILE),
        json!({project.to_string_lossy(): {"backend":"native"}}).to_string(),
    )
    .unwrap();
    let status = act(&project, json!({"action":"backend_status"})).unwrap();
    assert_eq!(status["value"]["backend"], "native");
    assert_eq!(status["value"]["provenance"], "explicit");
    assert_eq!(
        act(&project, json!({"action":"list_plans"})).unwrap()["value"],
        json!([])
    );
    std::fs::write(
        bound._config.path().join(SETTINGS_FILE),
        json!({project.to_string_lossy(): {"backend":"invalid"}}).to_string(),
    )
    .unwrap();
    assert!(
        act(&project, json!({"action":"list_plans"}))
            .unwrap_err()
            .contains("invalid explicit")
    );
    assert_eq!(
        act(&project, json!({"action":"backend_status"})).unwrap()["value"]["availability"],
        "unavailable"
    );
}

/// Catches: an unfinished native plan vetoing an explicit external binding,
/// or switching back to native losing the original records.
#[test]
fn external_selection_preserves_open_native_records_for_explicit_native_access() {
    let bound = bind_reference();
    let project = bound.project();
    let store = StoryStore::open().unwrap();
    let plan = store
        .create_plan(crate::stories::NewPlan {
            project: project.to_string_lossy().into_owned(),
            title: "Still open".into(),
            source: "plans/open.md".into(),
        })
        .unwrap();
    assert_eq!(
        act(&project, json!({"action":"list_plans"})).unwrap()["value"][0]["id"],
        "default"
    );
    assert_eq!(store.get_plan(&plan.id).unwrap(), plan);
    act(&project, json!({"action":"set_backend","backend":"native"})).unwrap();
    assert_eq!(
        act(&project, json!({"action":"list_plans"})).unwrap()["value"][0]["id"],
        plan.id
    );
    assert_eq!(store.get_plan(&plan.id).unwrap(), plan);
}

/// Catches: approved automatic Wiz selection still reading retained native plans.
/// Uses the actual installed connector and registry, but only a disposable project
/// and disposable TUIC approval store; never writes the installed connector or live data.
#[test]
#[ignore = "requires explicit TUIC_TEST_WIZ_CONNECTOR matching the installed registry"]
fn actual_approved_wiz_selection_reads_connector_with_open_native_plan() {
    let entry = std::env::var("TUIC_TEST_WIZ_CONNECTOR").expect("explicit installed entry");
    let installation = tuic_ipc::paths::canonicalize_verbatim(
        Path::new(&entry).parent().unwrap().parent().unwrap(),
    )
    .unwrap();
    let bound = bind("unused", &[]);
    let project = bound.project();
    // A real repository boundary prevents the connector walking up to this checkout.
    let git = tuic_ipc::process::background_command("git")
        .args(["init", "-q"])
        .current_dir(&project)
        .output()
        .unwrap();
    assert!(
        git.status.success(),
        "{}",
        String::from_utf8_lossy(&git.stderr)
    );
    std::fs::remove_file(bound._config.path().join(SETTINGS_FILE)).unwrap();
    std::fs::create_dir(project.join("stories")).unwrap();
    std::fs::write(project.join("stories/1-abcd-pending-P2-work.md"), "data").unwrap();
    std::fs::create_dir(project.join("plans")).unwrap();
    let store = StoryStore::open().unwrap();
    let native = store
        .create_plan(crate::stories::NewPlan {
            project: project.to_string_lossy().into_owned(),
            title: "Retained native plan".into(),
            source: "native.md".into(),
        })
        .unwrap();
    let proposed = act(&project, json!({"action":"backend_status"})).unwrap();
    assert_eq!(
        proposed["value"]["availability"], "approval_required",
        "{proposed}"
    );
    assert_eq!(proposed["value"]["installation"], json!(installation));
    act(
        &project,
        json!({"action":"approve_connector", "installation":installation,
        "expected_identity":proposed["value"]["generation"]}),
    )
    .unwrap();
    let status = act(&project, json!({"action":"backend_status"})).unwrap();
    assert_eq!(status["value"]["backend"], "external:wiz-stories");
    assert_eq!(status["value"]["availability"], "available", "{status}");
    let plans = act(&project, json!({"action":"list_plans"})).unwrap();
    assert!(
        plans["value"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["id"] != native.id)
    );
    assert_eq!(store.get_plan(&native.id).unwrap(), native);
    act(&project, json!({"action":"set_backend","backend":"native"})).unwrap();
    assert_eq!(
        act(&project, json!({"action":"get_plan","plan_id":native.id})).unwrap()["value"]["title"],
        "Retained native plan"
    );
    // Approval remains pinned when automatic selection is restored.
    let restored = act(
        &project,
        json!({"action":"set_backend","backend":"automatic"}),
    )
    .unwrap();
    assert_eq!(restored["value"]["backend"], "external:wiz-stories");
    assert_eq!(restored["value"]["availability"], "available");
}

/// Catches: newly strict parsing disabling a legacy binding (even via unrelated extra metadata).
#[test]
fn legacy_command_map_tolerates_extra_keys() {
    let bound = bind_reference();
    let project = bound.project();
    let path = bound._config.path().join(SETTINGS_FILE);
    let mut settings: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    settings[project.to_str().unwrap()]["comment"] = json!("previously tolerated");
    settings["/unrelated"] = json!({"command":"unused", "futureKey":true});
    std::fs::write(path, settings.to_string()).unwrap();
    assert_eq!(
        act(&project, json!({"action":"list_plans"})).unwrap()["value"][0]["id"],
        "default"
    );
}

/// Catches: hook runtime state blocking native creation or changing an active native binding.
#[test]
fn runtime_wiz_folder_keeps_native_story_creation_available() {
    let bound = bind("unused", &[]);
    let project = bound.project();
    std::fs::remove_file(bound._config.path().join(SETTINGS_FILE)).unwrap();
    std::fs::create_dir(project.join(".wiz")).unwrap();
    assert_eq!(
        act(&project, json!({"action":"backend_status"})).unwrap()["value"]["backend"],
        "native"
    );
    let plan = act(
        &project,
        json!({"action":"create_plan", "title":"Native plan", "source":"plans/native.md"}),
    )
    .unwrap();
    std::fs::remove_dir(project.join(".wiz")).unwrap();
    std::fs::create_dir(project.join(".wiz")).unwrap();
    let story = act(
        &project,
        json!({"action":"create_story", "input": {"planId":plan["value"]["id"],
            "title":"Native story", "criteria":["Remains native"], "priority":2,
            "origin":{"type":"native"}, "fileScope":[]}}),
    )
    .unwrap();
    assert_eq!(story["value"]["title"], "Native story");
    assert_eq!(
        act(&project, json!({"action":"backend_status"})).unwrap()["value"]["backend"],
        "native"
    );
}
