use super::*;

// Nucleus N2/N3: observable form responses, file round-trip, refusals and reset.
// Inputs: both roles, shipped/override text, CRLF, missing/empty headings,
// stale baseline, a rejected bot write, and an unreadable override path.
#[test]
fn contract_form_round_trip_and_refusals() {
    let temp = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let db = temp.path().join("tuic.sqlite3");
    let config = temp.path().join("config");
    for role in [BotType::Orchestrator, BotType::Architect] {
        let shipped = match role {
            BotType::Orchestrator => {
                include_str!("../../../../engagement-contracts/orchestrator-contract.md")
            }
            BotType::Architect => {
                include_str!("../../../../engagement-contracts/architect-contract.md")
            }
        };
        let read = |action_name: &str, text: Option<&str>| {
            let mut request = serde_json::json!({"action": action_name, "botType": role});
            if let Some(text) = text {
                request["text"] = text.into();
            }
            action(&db, &config, serde_json::from_value(request).unwrap(), 1)
        };
        let first = read("read", None).unwrap();
        assert_eq!(first["isOverride"], false);
        assert_eq!(first["differsFromDefault"], false);
        assert_eq!(first["text"], shipped);
        let revised = format!("{}\nAn additional standing note.\n", shipped);
        let save = |id: Option<&str>, text: &str, expected: &str| {
            action(
                &db,
                &config,
                serde_json::from_value(serde_json::json!({
                    "action": "save", "id": id, "input": crate::bots::tests::input(role),
                    "text": text, "expectedText": expected,
                }))
                .unwrap(),
                2,
            )
        };
        let created = save(None, &revised, shipped).unwrap();
        let id = created["id"].as_str().unwrap();
        assert_eq!(
            std::fs::read_to_string(override_path(&config, role)).unwrap(),
            revised
        );
        assert_eq!(read("read", None).unwrap()["isOverride"], true);
        assert_eq!(read("read", None).unwrap()["text"], revised);
        assert_eq!(
            read("validate", Some(&revised.replace('\n', "\r\n"))).unwrap()["headings"],
            serde_json::json!([
                {"name":"Reads","issue":null}, {"name":"May do","issue":null},
                {"name":"Talks to","issue":null}, {"name":"Wakes on","issue":null},
                {"name":"Standing directives","issue":null}, {"name":"Worker standing directives","issue":null}
            ])
        );
        let missing = revised.replace("\n## Reads\n", "\n## Reads renamed\n");
        assert_eq!(
            read("validate", Some(&missing)).unwrap()["headings"][0],
            serde_json::json!({"name":"Reads","issue":"missing"})
        );
        let empty = revised.replace("\n## Reads\n", "\n## Reads\n\n## Extra\n");
        assert_eq!(
            read("validate", Some(&empty)).unwrap()["headings"][0],
            serde_json::json!({"name":"Reads","issue":"empty"})
        );
        let error = |result: Result<serde_json::Value, BotError>| {
            serde_json::to_value(result.unwrap_err()).unwrap()
        };
        assert_eq!(
            error(save(Some(id), &missing, &revised)),
            serde_json::json!({
                "code":"invalid_input", "error":format!("Engagement contract {} is missing Reads", override_path(&config, role).display())
            })
        );
        assert_eq!(
            error(save(Some(id), &empty, &revised)),
            serde_json::json!({
                "code":"invalid_input", "error":format!("Engagement contract {} has an empty Reads", override_path(&config, role).display())
            })
        );
        assert_eq!(
            error(save(Some(id), shipped, "stale baseline")),
            serde_json::json!({
                "code":"invalid_input", "error":"The role contract changed while this form was open. Reopen the form before saving."
            })
        );
        assert_eq!(
            std::fs::read_to_string(override_path(&config, role)).unwrap(),
            revised
        );
        // A duplicate bot refuses the record and restores the previous contract.
        assert_eq!(
            error(save(None, shipped, &revised)),
            serde_json::json!({
                "code":"type_exists", "error":"An active bot of this type already exists", "botType":role
            })
        );
        assert_eq!(
            std::fs::read_to_string(override_path(&config, role)).unwrap(),
            revised
        );
        save(Some(id), shipped, &revised).unwrap();
        assert!(!override_path(&config, role).exists());
        assert_eq!(read("read", None).unwrap()["text"], shipped);
        // Invalid persisted overrides stay editable, not hidden behind loader failure.
        std::fs::write(override_path(&config, role), "invalid override").unwrap();
        assert_eq!(
            read("read", None).unwrap()["headings"][0]["issue"],
            "missing"
        );
        save(Some(id), shipped, "invalid override").unwrap();
        std::fs::create_dir(override_path(&config, role)).unwrap();
        assert_eq!(error(read("read", None))["code"], "store");
        std::fs::remove_dir(override_path(&config, role)).unwrap();
    }
}
