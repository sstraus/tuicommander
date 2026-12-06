use super::*;

fn node(
    id: &str,
    parent: Option<&str>,
    role: &str,
    name: &str,
    backend: Option<i64>,
    children: &[&str],
) -> AxNode {
    AxNode {
        id: id.into(),
        parent: parent.map(String::from),
        role: role.into(),
        name: name.into(),
        backend_id: backend,
        children: children.iter().map(|c| c.to_string()).collect(),
        ..AxNode::default()
    }
}

fn page_nodes() -> Vec<AxNode> {
    vec![
        node("1", None, "RootWebArea", "Shop", None, &["2", "3", "4"]),
        node("2", Some("1"), "heading", "Cart", Some(10), &[]),
        node("3", Some("1"), "button", "Buy", Some(11), &[]),
        node("4", Some("1"), "generic", "", Some(12), &["5"]),
        node("5", Some("4"), "link", "Help", Some(13), &[]),
    ]
}

// Catches: refs numbered over non-actionable nodes, or generic wrappers cluttering the tree.
#[test]
fn only_interactive_nodes_get_refs_and_wrappers_are_flattened() {
    let snapshot = build(&page_nodes(), Options::default(), None);
    assert_eq!(snapshot.refs.get("e1"), Some(&11));
    assert_eq!(snapshot.refs.get("e2"), Some(&13));
    assert_eq!(snapshot.refs.len(), 2);
    let text = render(&snapshot);
    assert!(text.contains("- button \"Buy\" [ref=e1]"), "{text}");
    assert!(!text.contains("generic"), "{text}");
}

// Catches: interactive mode still returning headings (the token saver is lost).
#[test]
fn interactive_mode_lists_only_actionable_nodes_flat() {
    let text = render(&build(
        &page_nodes(),
        Options {
            interactive: true,
            ..Options::default()
        },
        None,
    ));
    assert_eq!(text, "- button \"Buy\" [ref=e1]\n- link \"Help\" [ref=e2]");
}

// Catches: an action landing on an element outside the requested selector.
#[test]
fn a_selector_restricts_the_snapshot_to_its_subtree() {
    let snapshot = build(&page_nodes(), Options::default(), Some(12));
    assert_eq!(snapshot.lines.len(), 1);
    assert!(snapshot.lines[0].text.contains("link \"Help\""));
}

#[test]
fn depth_limits_the_tree() {
    let snapshot = build(
        &page_nodes(),
        Options {
            depth: 1,
            ..Options::default()
        },
        None,
    );
    assert_eq!(snapshot.lines.len(), 1, "only the root area");
}

// Catches: a changed page reported as unchanged, or an unchanged page re-sent whole.
#[test]
fn delta_reports_new_and_changed_lines_and_none_when_equal() {
    let before = build(&page_nodes(), Options::default(), None);
    assert!(delta(&before, &before).is_none());
    let mut changed = page_nodes();
    changed[2].name = "Buy now".into();
    changed.push(node("6", Some("1"), "button", "Undo", Some(14), &[]));
    changed[0].children.push("6".into());
    let after = build(&changed, Options::default(), None);
    let (text, removed) = delta(&before, &after).unwrap();
    assert!(text.contains("Buy now") && text.contains("Undo"), "{text}");
    assert!(
        !text.contains("heading"),
        "unchanged lines stay out: {text}"
    );
    assert_eq!(removed, 0);
}

// Catches: a page boundary splitting a multi-byte character, or a wrong next offset.
#[test]
fn paging_cuts_on_utf8_boundaries_and_chains_offsets() {
    let text = "é".repeat(PAGE_BYTES);
    let (first, next) = page(&text, 0).unwrap();
    assert!(first.len() <= PAGE_BYTES && std::str::from_utf8(first.as_bytes()).is_ok());
    let (second, _) = page(&text, next.unwrap()).unwrap();
    assert_eq!(
        first.len() + second.len(),
        text.len().min(first.len() + PAGE_BYTES)
    );
    assert!(page(&text, 1).is_err(), "inside a character");
    assert!(page("abc", 9).is_err());
}
