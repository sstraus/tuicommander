//! Worktree overlays: a linked worktree searches the main checkout's index plus
//! only the files it changed.

use super::super::{enforce_memory_budget, ensure_index, refresh_overlays, release_index};
use super::*;
use std::fs;
use tuic_git::git_cli::git_cmd;

struct Checkouts {
    _dir: tempfile::TempDir,
    main: String,
    /// Git's spelling of `main`: the key of a main checkout nobody registered.
    main_key: String,
    worktree: String,
}

fn git(dir: &Path, args: &[&str]) {
    git_cmd(dir)
        .args(args)
        .run()
        .unwrap_or_else(|e| panic!("git {args:?}: {e}"));
}

fn write(dir: &str, rel: &str, text: &str) {
    fs::write(Path::new(dir).join(rel), text).unwrap();
}

/// A main checkout and one linked worktree on `feature`, next to each other.
///
/// Main: `shared.rs`, `doomed.rs`, `changed.rs`, `drift.rs` and filler, all
/// committed; then `drift.rs` is edited in main without a commit.
/// Worktree: deletes `doomed.rs` and rewrites `changed.rs` (committed), and adds
/// `only_here.rs` without committing it. `drift.rs` keeps the committed text.
fn checkouts() -> Checkouts {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonical_path().unwrap();
    let main = root.join("main");
    fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q"]);
    git(&main, &["config", "user.email", "test@test.com"]);
    git(&main, &["config", "user.name", "Test"]);
    git(&main, &["config", "commit.gpgsign", "false"]);
    // Git's spelling, which keys the base index: not the verbatim `\\?\` path
    // `canonicalize` gives on Windows.
    let spelled =
        |path: &Path| tuic_core::path_spelling::portable_spelling(&path.to_string_lossy());
    let m = spelled(&main);
    write(
        &m,
        "shared.rs",
        "fn shared_helper() { let common_token = 1; }\n",
    );
    write(&m, "doomed.rs", "fn doomed() { let zebra_marker = 2; }\n");
    write(&m, "changed.rs", "fn changed() { let alpha_marker = 3; }\n");
    write(&m, "drift.rs", "fn drift() { let original_marker = 4; }\n");
    for i in 0..20 {
        write(
            &m,
            &format!("filler_{i}.rs"),
            &format!("fn filler_{i}() {{ let common_token = {i}; }}\n"),
        );
    }
    git(&main, &["add", "."]);
    git(&main, &["commit", "-q", "-m", "init"]);
    git(
        &main,
        &["worktree", "add", "-q", "-b", "feature", "../worktree"],
    );
    let worktree = root.join("worktree");
    let w = spelled(&worktree);

    fs::remove_file(worktree.join("doomed.rs")).unwrap();
    write(&w, "changed.rs", "fn changed() { let omega_marker = 3; }\n");
    git(&worktree, &["commit", "-q", "-am", "branch work"]);
    write(
        &w,
        "only_here.rs",
        "fn only_here() { let quokka_marker = 5; }\n",
    );
    write(&m, "drift.rs", "fn drift() { let penguin_marker = 4; }\n");

    Checkouts {
        _dir: dir,
        main_key: crate::fs::portable_spelling(&m),
        main: m,
        worktree: w,
    }
}

fn state() -> Arc<crate::state::AppState> {
    Arc::new(crate::state::tests_support::make_test_app_state())
}

/// `ensure_index` on the worktree, waited until it can answer a search.
async fn opened(state: &Arc<crate::state::AppState>, repo: &str) -> SharedIndex {
    let index = ensure_index(state, repo);
    for _ in 0..400 {
        if index.read().is_ready() && !state.index_in_flight.contains(repo) {
            return index;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("index for {repo} never became ready");
}

fn hits(index: &SharedIndex, query: &str) -> Vec<String> {
    index
        .read()
        .search(query, 50)
        .into_iter()
        .map(|hit| hit.rel_path)
        .collect()
}

// Catches: an overlay that ignores branch changes, serving main's file list.
#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_finds_its_own_new_file_and_not_the_one_it_deleted() {
    let c = checkouts();
    let state = state();
    let index = opened(&state, &c.worktree).await;

    assert_eq!(
        hits(&index, "quokka_marker"),
        vec!["only_here.rs".to_string()]
    );
    assert!(
        hits(&index, "zebra_marker").is_empty(),
        "a file deleted in the worktree must not be returned from the main index"
    );
    let main = opened(&state, &c.main).await;
    assert_eq!(hits(&main, "zebra_marker"), vec!["doomed.rs".to_string()]);
    assert_eq!(hits(&main, "quokka_marker"), [] as [String; 0]);
}

// Catches: stale main content ranking a file the worktree rewrote, including
// a file only main's own uncommitted edit made different.
#[tokio::test(flavor = "multi_thread")]
async fn a_changed_file_ranks_by_its_worktree_content() {
    let c = checkouts();
    let state = state();
    let index = opened(&state, &c.worktree).await;

    assert_eq!(hits(&index, "omega_marker"), vec!["changed.rs".to_string()]);
    assert_eq!(hits(&index, "alpha_marker"), [] as [String; 0]);
    assert_eq!(
        hits(&index, "original_marker"),
        vec!["drift.rs".to_string()]
    );
    assert!(
        hits(&index, "penguin_marker").is_empty(),
        "main's uncommitted edit is not in the worktree"
    );
    // Unchanged files resolve to the worktree's own copy for the grep phase.
    let found = index.read().search("shared_helper", 1);
    assert_eq!(found[0].rel_path, "shared.rs");
    // Compared canonically: the index root is canonical (verbatim on Windows),
    // the fixture path is git's spelling; both must name the worktree's copy.
    assert_eq!(
        index
            .read()
            .absolute_path(&found[0].rel_path)
            .canonical_path()
            .unwrap(),
        Path::new(&c.worktree)
            .join("shared.rs")
            .canonical_path()
            .unwrap()
    );
}

// Catches: a parser that mixes line and NUL framing, so a `-z` name with a
// newline in it becomes two keys and the stale base content stays unshadowed.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_changed_file_with_a_newline_in_its_name_ranks_by_its_worktree_content() {
    let dir = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let root = dir.path().canonical_path().unwrap();
    let main = root.join("main");
    fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q"]);
    git(&main, &["config", "user.email", "test@test.com"]);
    git(&main, &["config", "user.name", "Test"]);
    git(&main, &["config", "commit.gpgsign", "false"]);
    let m = main.to_string_lossy().into_owned();
    let name = "one\ntwo.rs";
    write(&m, name, "fn split() { let walrus_marker = 1; }\n");
    for i in 0..20 {
        write(
            &m,
            &format!("filler_{i}.rs"),
            &format!("fn filler_{i}() {{ let common_token = {i}; }}\n"),
        );
    }
    git(&main, &["add", "."]);
    git(&main, &["commit", "-q", "-m", "init"]);
    git(
        &main,
        &["worktree", "add", "-q", "-b", "feature", "../worktree"],
    );
    let w = root.join("worktree").to_string_lossy().into_owned();
    write(&w, name, "fn split() { let narwhal_marker = 1; }\n");

    let state = state();
    let index = opened(&state, &w).await;
    assert_eq!(hits(&index, "narwhal_marker"), vec![name.to_string()]);
    assert!(
        hits(&index, "walrus_marker").is_empty(),
        "the base content of a file the worktree changed was returned"
    );
}

// Catches: opening a worktree re-indexing the whole corpus, or a second copy of
// the main index instead of the shared one.
#[tokio::test(flavor = "multi_thread")]
async fn opening_a_worktree_embeds_only_its_delta_over_the_shared_main_index() {
    let c = checkouts();
    let state = state();
    let index = opened(&state, &c.worktree).await;

    let guard = index.read();
    let overlay = guard
        .overlay
        .as_ref()
        .expect("a linked worktree gets an overlay");
    let base = state
        .content_indices
        .get(&c.main_key)
        .map(|entry| Arc::clone(entry.value()))
        .expect("the main checkout is indexed once, under its own key");
    assert!(Arc::ptr_eq(&overlay.base, &base));
    // changed.rs, drift.rs and only_here.rs; doomed.rs only shadows.
    assert_eq!(guard.len(), 3);
    assert_eq!(base.read().len(), 24);
}

// Catches: IDF combined wrongly across the two scorers — with nothing changed,
// the worktree must score exactly like its main checkout.
#[tokio::test(flavor = "multi_thread")]
async fn an_unchanged_worktree_scores_exactly_like_main() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonical_path().unwrap();
    let main = root.join("main");
    fs::create_dir_all(&main).unwrap();
    git(&main, &["init", "-q"]);
    git(&main, &["config", "user.email", "test@test.com"]);
    git(&main, &["config", "user.name", "Test"]);
    git(&main, &["config", "commit.gpgsign", "false"]);
    let m = main.to_string_lossy().into_owned();
    for i in 0..10 {
        write(
            &m,
            &format!("f{i}.rs"),
            &"common_token rare_token ".repeat(i + 1),
        );
    }
    git(&main, &["add", "."]);
    git(&main, &["commit", "-q", "-m", "init"]);
    git(
        &main,
        &["worktree", "add", "-q", "-b", "feature", "../worktree"],
    );
    let w = root.join("worktree").to_string_lossy().into_owned();
    write(&w, "extra.rs", "unrelated words only\n");

    let state = state();
    let worktree = opened(&state, &w).await;
    let main = opened(&state, &m).await;
    let scores = |index: &SharedIndex| {
        let mut hits: Vec<(String, f32)> = index
            .read()
            .search("rare_token", 50)
            .into_iter()
            .map(|hit| (hit.rel_path, hit.score))
            .collect();
        hits.sort_by(|a, b| a.0.cmp(&b.0));
        hits
    };
    let (in_main, in_worktree) = (scores(&main), scores(&worktree));
    assert_eq!(in_main.len(), 10);
    // The extra document grows the corpus by one, as a single index would.
    let corpus_of_eleven = {
        let mut one = Scorer::<u32>::new();
        let base = main.read();
        for (id, embedding) in base.engine.scorer.embeddings() {
            one.upsert(id, embedding.clone());
        }
        let extra = worktree.read();
        for (_, embedding) in extra.engine.scorer.embeddings() {
            one.upsert(&999, embedding.clone());
        }
        let query = base.engine.embedder.embed("rare_token");
        let mut hits: Vec<(String, f32)> = one
            .matches(&query)
            .into_iter()
            .filter_map(|hit| {
                base.entries
                    .get(hit.id as usize)
                    .and_then(|slot| slot.as_ref())
                    .map(|entry| (entry.rel_path.clone(), hit.score))
            })
            .collect();
        hits.sort_by(|a, b| a.0.cmp(&b.0));
        hits
    };
    assert_eq!(in_worktree, corpus_of_eleven);
}

// Catches: a worktree edit left out of the overlay until a full rebuild.
#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_edit_refreshes_the_overlay() {
    let c = checkouts();
    let state = state();
    let index = opened(&state, &c.worktree).await;

    write(
        &c.worktree,
        "shared.rs",
        "fn shared_helper() { let narwhal_marker = 1; }\n",
    );
    super::super::refresh_overlay(&state, &index, &c.worktree, None);

    assert_eq!(
        hits(&index, "narwhal_marker"),
        vec!["shared.rs".to_string()]
    );
    assert_eq!(index.read().len(), 4, "only the new delta path is added");
}

// Catches: the main checkout moving without its worktrees recomputing what
// they shadow.
#[tokio::test(flavor = "multi_thread")]
async fn a_base_that_moved_schedules_its_overlays() {
    let c = checkouts();
    let state = state();
    let index = opened(&state, &c.worktree).await;
    let base = state
        .content_indices
        .get(&c.main_key)
        .map(|e| Arc::clone(e.value()))
        .unwrap();

    refresh_overlays(&state, &c.main_key);
    assert!(
        !state.index_in_flight.contains(&c.worktree),
        "an unchanged base costs nothing"
    );

    base.write().built_at = Instant::now();
    refresh_overlays(&state, &c.main_key);
    assert!(state.index_in_flight.contains(&c.worktree));
    drop(index);
}

// --- Memory budget and release ---

fn resident(state: &crate::state::AppState, key: &str, bytes: usize) -> SharedIndex {
    let mut index = ContentIndex::empty(PathBuf::from(key));
    index.engine_bytes = bytes;
    index.ready = true;
    let shared = Arc::new(parking_lot::RwLock::new(index));
    state
        .content_indices
        .insert(key.to_string(), Arc::clone(&shared));
    shared
}

fn overlay_on(state: &crate::state::AppState, key: &str, base_key: &str, bytes: usize) {
    let base = state
        .content_indices
        .get(base_key)
        .map(|e| Arc::clone(e.value()))
        .unwrap();
    let mut index = ContentIndex::empty(PathBuf::from(key));
    index.engine_bytes = bytes;
    index.ready = true;
    index.overlay = Some({
        let mut overlay = Overlay::new(
            base,
            base_key.to_string(),
            PathBuf::from(base_key),
            HashSet::new(),
        );
        overlay.avgdl = 1.0;
        overlay
    });

    state
        .content_indices
        .insert(key.to_string(), Arc::new(parking_lot::RwLock::new(index)));
}

fn budget_state() -> Arc<crate::state::AppState> {
    let state = state();
    state.config.write().index_memory_budget_mb = 1;
    state
}

// Catches: evicting a base while its overlays keep it alive through their Arc,
// so the budget counts memory as freed that is still held.
#[test]
fn evicting_a_base_evicts_its_overlays() {
    let state = budget_state();
    resident(&state, "/main", 600_000);
    resident(&state, "/other", 600_000);
    state.content_indices.get("/other").unwrap().read().touch();
    // Newer than both: only its base makes it go.
    overlay_on(&state, "/wt", "/main", 100_000);
    resident(&state, "/built", 100_000);

    enforce_memory_budget(&state, "/built");

    assert!(!state.content_indices.contains_key("/main"));
    assert!(!state.content_indices.contains_key("/wt"));
    assert!(
        state.content_indices.contains_key("/other"),
        "freed enough already"
    );
}

// Catches: the base of the overlay that just built evicted, which takes the
// overlay with it and makes that build pointless.
#[test]
fn the_base_of_a_fresh_overlay_is_kept() {
    let state = budget_state();
    resident(&state, "/main", 900_000);
    resident(&state, "/other", 500_000);
    state.content_indices.get("/other").unwrap().read().touch();
    overlay_on(&state, "/wt", "/main", 50_000);

    enforce_memory_budget(&state, "/wt");

    assert!(state.content_indices.contains_key("/main"));
    assert!(state.content_indices.contains_key("/wt"));
    assert!(!state.content_indices.contains_key("/other"));
}

// Catches: an overlay weighed with its base, so two worktrees count main thrice.
#[test]
fn an_overlay_weighs_only_its_own_bytes() {
    let state = budget_state();
    resident(&state, "/main", 900_000);
    overlay_on(&state, "/wt", "/main", 10_000);
    let bytes = state
        .content_indices
        .get("/wt")
        .unwrap()
        .read()
        .approx_bytes();
    assert!(bytes < 20_000, "{bytes}");
}

// Catches: releasing a main checkout while its worktrees still hold its index.
#[test]
fn releasing_a_base_releases_its_overlays() {
    let state = budget_state();
    resident(&state, "/main", 10);
    overlay_on(&state, "/wt", "/main", 10);
    resident(&state, "/other", 10);

    release_index(&state, "/main");

    assert!(!state.content_indices.contains_key("/main"));
    assert!(!state.content_indices.contains_key("/wt"));
    assert!(state.content_indices.contains_key("/other"));
}

// Catches: a snapshot written for an overlay, which describes only a delta and
// would be restored as if it were a whole repo.
#[test]
fn an_overlay_writes_no_snapshot() {
    let state = budget_state();
    resident(&state, "/main", 10);
    overlay_on(&state, "/wt", "/main", 10);
    state
        .content_indices
        .get("/wt")
        .unwrap()
        .read()
        .save_snapshot(&state.data_dir, "/wt");
    assert!(!super::super::snapshot_path(&state.data_dir, "/wt").exists());
}

// Catches: a shadow set kept past the base build it was computed from, which would
// hide the wrong documents, or ranking that changes between a cached and a fresh query.
#[tokio::test(flavor = "multi_thread")]
async fn the_shadow_cache_follows_the_base_build_and_keeps_ranking() {
    let c = checkouts();
    let state = state();
    let index = opened(&state, &c.worktree).await;
    let first = index.read().search("common_token marker", 10);
    let second = index.read().search("common_token marker", 10);
    // Equal scores tie in scorer order, so compare the score lists and the unique top hit.
    let scores = |hits: &[RankedFile]| hits.iter().map(|h| h.score).collect::<Vec<_>>();
    assert_eq!(scores(&first), scores(&second));
    assert_eq!(first[0].rel_path, second[0].rel_path);
    let cached = index
        .read()
        .overlay
        .as_ref()
        .unwrap()
        .shadow
        .lock()
        .clone()
        .unwrap();
    let base = state
        .content_indices
        .get(&c.main)
        .map(|e| Arc::clone(e.value()))
        .unwrap();
    base.write().built_at = Instant::now();
    let third = index.read().search("common_token marker", 10);
    assert_eq!(first.len(), third.len());
    let fresh = index
        .read()
        .overlay
        .as_ref()
        .unwrap()
        .shadow
        .lock()
        .clone()
        .unwrap();
    assert!(
        !Arc::ptr_eq(&cached, &fresh),
        "a moved base must recompute the shadow"
    );
}
