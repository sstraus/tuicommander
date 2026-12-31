//! Released activity contracts. A changed body needs a new descriptor version.
mod setup;
use super::super::neutral_runtime::NeutralHost;
use super::NativeHost;
use crate::workflows::catalog::{DescriptorId, DescriptorPin};
use crate::workflows::neutral_host::NeutralCatalogHost;
use std::collections::BTreeMap;
use std::sync::Arc;

// Catches in-place edits to released id@version contracts. Unlike a full wire
// capture, this baseline is not regenerated when a descriptor changes.
#[test]
fn released_activity_contracts_require_a_new_version_when_changed() {
    let root = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let _guard = crate::config::set_config_dir_override(root.path().into());
    let state = Arc::new(crate::state::tests_support::make_test_app_state());
    setup::configure(root.path(), &state);
    let host = NativeHost::install(&state).unwrap();
    let catalog = host.catalog("/workflow-fixture/native").unwrap();
    let mut expected = BTreeMap::new();
    for line in include_str!("catalog_fixture/released-digests.tsv").lines() {
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let fields: Vec<_> = line.split_whitespace().collect();
        assert_eq!(fields.len(), 3, "invalid released digest row: {line}");
        let [key, release, released] = fields[..] else {
            unreachable!()
        };
        assert!(
            expected.insert((key, released), release).is_none(),
            "duplicate row: {key} {released}"
        );
    }
    let actual: BTreeMap<_, _> = catalog
        .descriptors()
        .map(|descriptor| {
            let DescriptorId {
                namespace,
                name,
                version,
            } = &descriptor.id;
            let key = format!("{namespace}/{name}@{version}");
            (key, catalog.pin(&descriptor.id).unwrap().sha256)
        })
        .collect();
    let handlers = host.registry().available_handlers();
    for ((key, released), release) in &expected {
        let descriptor = catalog
            .descriptors()
            .find(|d| format!("{}/{}@{}", d.id.namespace, d.id.name, d.id.version) == *key)
            .unwrap();
        let pin = DescriptorPin {
            id: descriptor.id.clone(),
            sha256: (*released).into(),
        };
        assert!(
            catalog.resolve_pinned(&pin, &handlers).is_ok(),
            "{key} was released in {release} with digest {released}; keep its exact body"
        );
    }
    for key in actual.keys() {
        assert!(
            expected.contains_key(&(key.as_str(), actual[key].as_str())),
            "add a digest row for the new activity version {key}; do not edit an existing released row"
        );
    }
}
