//! Worktree overlays over the main checkout's index.
//!
//! A linked worktree shares almost every file with its main checkout, so a full
//! index per worktree re-reads and re-embeds the same corpus once per checkout.
//! Instead the main checkout is indexed once (the *base*) and each linked
//! worktree holds an overlay: only the files whose worktree content can differ
//! from what the base indexed, plus the paths it deleted.
//!
//! A query scores the union as one BM25 corpus: the base minus every path the
//! overlay shadows, plus the overlay's own documents. Corpus size and per-token
//! document frequency are combined from both scorers, and the overlay embeds
//! with the base's fitted `avgdl`, so a worktree file ranks as it would in a
//! single index of the worktree with that `avgdl`. Results resolve against the
//! worktree root, so the grep phase reads the worktree's own copy of an
//! unchanged file, which is identical to the one the base embedded.
//!
//! A directory in the delta is a submodule whose commit differs: the overlay
//! walks the worktree's copy and shadows every base path below it.
//!
//! Known approximation: a tracked file that also matches an ignore rule is in
//! `git diff` but never in the base walk, so the overlay can index a file a full
//! worktree index would skip. It only ever adds such a file, never hides one.

use super::{
    ContentIndex, EmbeddingIndex, FileEntry, FileStamp, IndexerThrottle, MAX_FILE_SIZE, RankedFile,
    THROTTLE_CHECKPOINT_INTERVAL, file_stamp, next_access_tick,
};
use bm25::{EmbedderBuilder, Scorer};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::{Duration, Instant};

/// The shared handle `AppState::content_indices` stores per repo.
pub(super) type SharedIndex = Arc<parking_lot::RwLock<ContentIndex>>;

/// Local git reads only; a hung git must not hold the build semaphore forever.
const GIT_TIMEOUT: Duration = Duration::from_secs(60);

/// What makes a worktree index an overlay rather than a full corpus.
pub(super) struct Overlay {
    /// The main checkout's index. Every worktree of that checkout shares it.
    pub(super) base: SharedIndex,
    /// The key of `base` in `content_indices`.
    pub(super) base_key: String,
    /// The main checkout's working tree.
    main_root: PathBuf,
    /// Every path whose worktree content may differ from the base: changed,
    /// added and deleted. Base results for these paths are discarded.
    shadowed: HashSet<String>,
    /// The base `avgdl` the overlay documents were embedded with.
    avgdl: f32,
    /// The base's `built_at` when this overlay was computed. A later base build
    /// means the main checkout moved and the shadowed set may be wrong.
    base_built_at: Instant,
}

impl Overlay {
    pub(super) fn approx_bytes(&self) -> usize {
        self.shadowed
            .iter()
            .map(|path| path.len() + std::mem::size_of::<String>())
            .sum()
    }

    /// Whether the overlay was computed against another base than `current`, or
    /// before `current` last changed.
    pub(super) fn is_behind(&self, current: &SharedIndex) -> bool {
        !Arc::ptr_eq(&self.base, current) || current.read().built_at > self.base_built_at
    }

    /// Rank the union of base and overlay. `own` is the overlay's index.
    pub(super) fn search(&self, own: &ContentIndex, query: &str, limit: usize) -> Vec<RankedFile> {
        let base = self.base.read();
        if !base.ready {
            return Vec::new();
        }
        let query = own.engine.embedder.embed(query);
        let base_scorer = &base.engine.scorer;
        let own_scorer = &own.engine.scorer;

        let shadowed_ids: HashSet<u32> = self
            .shadowed
            .iter()
            .filter_map(|path| base.path_to_idx.get(path))
            .map(|&id| id as u32)
            .collect();
        let corpus = (base_scorer.len() + own_scorer.len()).saturating_sub(shadowed_ids.len());

        let mut frequency: HashMap<u32, usize> = HashMap::new();
        for token in query.indices() {
            let shadowed_with_token = shadowed_ids
                .iter()
                .filter_map(|id| base_scorer.embedding(id))
                .filter(|embedding| embedding.indices().any(|t| t == token))
                .count();
            let count = (base_scorer.document_frequency(token)
                + own_scorer.document_frequency(token))
            .saturating_sub(shadowed_with_token);
            frequency.insert(*token, count);
        }
        // The formula `Scorer::idf` applies to a single corpus.
        let idf = |token: &u32| {
            let count = frequency.get(token).copied().unwrap_or(0) as f32;
            (1f32 + (corpus as f32 - count + 0.5) / (count + 0.5)).ln()
        };

        let path_of = |index: &ContentIndex, id: u32| {
            index
                .entries
                .get(id as usize)
                .and_then(|slot| slot.as_ref())
                .map(|entry| entry.rel_path.clone())
        };
        let mut ranked: Vec<RankedFile> = base_scorer
            .matches_with_idf(&query, idf, |id| shadowed_ids.contains(id))
            .into_iter()
            .filter_map(|hit| {
                path_of(&base, hit.id).map(|rel_path| RankedFile {
                    rel_path,
                    score: hit.score,
                })
            })
            .chain(
                own_scorer
                    .matches_with_idf(&query, idf, |_| false)
                    .into_iter()
                    .filter_map(|hit| {
                        path_of(own, hit.id).map(|rel_path| RankedFile {
                            rel_path,
                            score: hit.score,
                        })
                    }),
            )
            .collect();
        ranked.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        ranked.truncate(limit);
        ranked
    }
}

fn git_lines(dir: &Path, args: &[&str]) -> Option<Vec<String>> {
    let output = tuic_git::git_cli::git_cmd(dir)
        .args(args)
        .timeout(GIT_TIMEOUT)
        .run()
        .ok()?;
    Some(
        output
            .stdout
            .split(['\0', '\n'])
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

/// The main checkout of a linked worktree, or `None` for a main checkout, a
/// bare repository, or a path git does not recognise.
pub(super) fn linked_main_checkout(repo: &Path) -> Option<PathBuf> {
    let dirs = git_lines(
        repo,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--git-dir",
            "--git-common-dir",
        ],
    )?;
    let [git_dir, common_dir] = dirs.as_slice() else {
        return None;
    };
    if git_dir == common_dir {
        return None;
    }
    let common_dir = Path::new(common_dir);
    // A bare common dir has no main working tree to index.
    if common_dir.file_name()? != ".git" {
        return None;
    }
    let main = common_dir.parent()?;
    main.join(".git").is_dir().then(|| main.to_path_buf())
}

/// Paths whose content in `worktree` may differ from the files the base indexed
/// in `main`, or `None` when git cannot answer.
///
/// The base indexes `main`'s working tree, not a commit, so the delta has two
/// halves: the worktree against `main`'s `HEAD` (branch commits, staged and
/// unstaged edits, deletions, untracked files) and `main`'s own working-tree
/// changes against its `HEAD`. A path in both, or changed back, is merely
/// embedded once more; a path in neither is identical in both checkouts.
pub(super) fn worktree_delta(worktree: &Path, main: &Path) -> Option<HashSet<String>> {
    let main_head = git_lines(main, &["rev-parse", "HEAD"])?
        .into_iter()
        .next()?;
    let diff = ["diff", "--name-only", "-z", "--no-renames", "--no-ext-diff"];
    let untracked = ["ls-files", "-z", "--others", "--exclude-standard"];

    let mut delta = HashSet::new();
    delta.extend(git_lines(
        worktree,
        &[&diff[..], &[main_head.as_str()]].concat(),
    )?);
    delta.extend(git_lines(worktree, &untracked)?);
    delta.extend(git_lines(main, &[&diff[..], &["HEAD"]].concat())?);
    delta.extend(git_lines(main, &untracked)?);
    // The base walk never descends into these, so neither does the overlay.
    delta.retain(|path| {
        !path
            .split('/')
            .any(|part| crate::fs::ALWAYS_EXCLUDED_DIRS.contains(&part))
    });
    Some(delta)
}

/// The `content_indices` key for `main`: an existing key naming the same
/// directory, so a registered main checkout is not indexed a second time under
/// git's spelling of its path, or git's spelling when there is none.
pub(super) fn base_key(state: &crate::state::AppState, main: &Path) -> String {
    let canonical = main.canonicalize().unwrap_or_else(|_| main.to_path_buf());
    state
        .content_indices
        .iter()
        .map(|entry| entry.key().clone())
        .find(|key| Path::new(key).canonicalize().ok().as_deref() == Some(canonical.as_path()))
        .unwrap_or_else(|| main.to_string_lossy().into_owned())
}

/// Build the overlay index of `repo`, or `None` when `repo` is not a linked
/// worktree or git cannot compute the delta; the caller then builds a full
/// index.
///
/// `prior` is the overlay being refreshed. It skips the worktree resolution and
/// lends every embedding whose file has not moved.
///
/// Ensures the base, which may still be building. An overlay built over a
/// base that is not ready yet is not ready either; the base's build refreshes
/// it when it completes (`refresh_overlays`).
pub(super) fn build_for(
    state: &Arc<crate::state::AppState>,
    repo: &str,
    prior: Option<&ContentIndex>,
    throttle: Option<&IndexerThrottle>,
) -> Option<ContentIndex> {
    let (main, key) = match prior.and_then(|index| index.overlay.as_ref()) {
        Some(overlay) => (overlay.main_root.clone(), overlay.base_key.clone()),
        None => {
            let main = linked_main_checkout(Path::new(repo))?;
            let key = base_key(state, &main);
            (main, key)
        }
    };
    let delta = worktree_delta(Path::new(repo), &main)?;
    let base = super::ensure_index(state, &key);
    Some(build(
        PathBuf::from(repo),
        Overlay {
            base,
            base_key: key,
            main_root: main,
            shadowed: delta,
            avgdl: 0.0,
            base_built_at: Instant::now(),
        },
        prior,
        throttle,
    ))
}

/// Recompute a worktree overlay: the delta from git, then read and embed only
/// the files that moved since the last overlay. Falls back to a full index when
/// the worktree no longer resolves to a main checkout.
pub(super) fn refresh_overlay(
    state: &Arc<crate::state::AppState>,
    index: &parking_lot::RwLock<ContentIndex>,
    repo: &str,
    throttle: Option<&IndexerThrottle>,
) {
    let built = {
        let prior = index.read();
        build_for(state, repo, Some(&prior), throttle)
    };
    match built {
        Some(built) => *index.write() = built,
        None => {
            *index.write() = ContentIndex::build(PathBuf::from(repo), throttle, HashMap::new());
            tracing::info!(repo = %repo, "content index overlay replaced by a full index");
        }
    }
}

/// Schedule a refresh of every overlay whose base is `base_key` and moved since
/// that overlay was computed: a commit, checkout or edit in the main checkout
/// changes which files a worktree shadows.
pub(super) fn refresh_overlays(state: &Arc<crate::state::AppState>, base_key: &str) {
    let Some(base) = state
        .content_indices
        .get(base_key)
        .map(|entry| Arc::clone(entry.value()))
    else {
        return;
    };
    let behind: Vec<String> = state
        .content_indices
        .iter()
        .filter(|entry| {
            let index = entry.value().read();
            index.overlay.as_ref().is_some_and(|overlay| {
                overlay.base_key == base_key && (!index.ready || overlay.is_behind(&base))
            })
        })
        .map(|entry| entry.key().clone())
        .collect();
    for repo in behind {
        super::schedule_rebuild(state, &repo, false);
    }
}

/// The overlays that depend on `base_key`.
fn dependents_of(state: &crate::state::AppState, base_key: &str) -> Vec<String> {
    state
        .content_indices
        .iter()
        .filter(|entry| {
            entry
                .value()
                .read()
                .overlay
                .as_ref()
                .is_some_and(|overlay| overlay.base_key == base_key)
        })
        .map(|entry| entry.key().clone())
        .collect()
}

/// Release a repo's index, and the overlays of its worktrees with it: they hold
/// the base alive, so dropping only the base entry would keep its memory and
/// make the next `ensure_index` build a second copy.
pub(crate) fn release_index(state: &crate::state::AppState, repo_path: &str) {
    for dependent in dependents_of(state, repo_path) {
        state.content_indices.remove(&dependent);
    }
    state.content_indices.remove(repo_path);
}

/// Read and embed the shadowed paths that exist in the worktree.
fn build(
    root: PathBuf,
    mut overlay: Overlay,
    prior: Option<&ContentIndex>,
    throttle: Option<&IndexerThrottle>,
) -> ContentIndex {
    let root = root.canonicalize().unwrap_or(root);
    let (ready, avgdl, base_built_at) = {
        let base = overlay.base.read();
        (base.ready, base.engine.embedder.avgdl(), base.built_at)
    };
    overlay.avgdl = avgdl;
    overlay.base_built_at = base_built_at;
    let mut index = ContentIndex::empty(root.clone());
    if !ready {
        index.overlay = Some(overlay);
        return index;
    }

    expand_directories(&root, &mut overlay);

    // Reuse embeddings only for the same fitted avgdl, not an approximation.
    let prior = prior.filter(|p| {
        p.overlay
            .as_ref()
            .is_some_and(|o| o.avgdl.partial_cmp(&avgdl) == Some(std::cmp::Ordering::Equal))
    });
    let heap_before = crate::memory_report::malloc_bytes_in_use();
    let embedder = EmbedderBuilder::<u32, super::BuildTokenizer>::with_avgdl(avgdl).build();
    let mut scorer = Scorer::new();
    let mut paths: Vec<&String> = overlay.shadowed.iter().collect();
    paths.sort();

    for (processed, rel_path) in paths.into_iter().enumerate() {
        if let Some(t) = throttle
            && (processed + 1).is_multiple_of(THROTTLE_CHECKPOINT_INTERVAL)
        {
            t.checkpoint();
        }
        let absolute = root.join(rel_path);
        // Not following links, as the base walk does not: a deleted file, a
        // directory (submodule) or a symlink only shadows the base.
        let Ok(metadata) = std::fs::symlink_metadata(&absolute) else {
            continue;
        };
        if !metadata.is_file() || metadata.len() > MAX_FILE_SIZE {
            continue;
        }
        let stamp = file_stamp(&metadata);
        let reused = prior.and_then(|p| reusable(p, rel_path, stamp));
        let embedding = match reused {
            Some(Reuse::Text(embedding)) => embedding,
            Some(Reuse::Binary) => {
                index.known_binaries.insert(rel_path.clone(), stamp);
                continue;
            }
            None => match ContentIndex::indexable_text(&absolute, false) {
                Some(text) => embedder.embed(&format!("{rel_path}\n{text}")),
                None => {
                    index.known_binaries.insert(rel_path.clone(), stamp);
                    continue;
                }
            },
        };
        let id = index.entries.len();
        scorer.upsert(&(id as u32), embedding);
        index.path_to_idx.insert(rel_path.clone(), id);
        index.entries.push(Some(FileEntry {
            rel_path: rel_path.clone(),
            stamp,
        }));
    }

    index.engine = EmbeddingIndex {
        embedder,
        scorer,
        #[cfg(test)]
        build_cache: Arc::new(parking_lot::Mutex::new(None)),
        #[cfg(test)]
        build_document_tokenizations: 0,
    };
    index.engine_bytes = crate::memory_report::malloc_bytes_in_use()
        .zip(heap_before)
        .map_or(0, |(after, before)| after.saturating_sub(before) as usize);
    index.ready = true;
    index.built_at = Instant::now();
    index.last_used = AtomicU64::new(next_access_tick());
    index.overlay = Some(overlay);
    index
}

/// Replace each directory in the delta (a submodule whose commit moved) by its
/// files: the worktree's, walked with the base's rules, and every base path
/// below it, so a file present only in the main checkout's copy is hidden.
fn expand_directories(root: &Path, overlay: &mut Overlay) {
    let directories: HashSet<String> = overlay
        .shadowed
        .iter()
        .filter(|path| root.join(path).is_dir() || overlay.main_root.join(path).is_dir())
        .cloned()
        .collect();
    if directories.is_empty() {
        return;
    }
    for directory in &directories {
        let walked = ContentIndex::walker(&root.join(directory))
            .flatten()
            .filter(|entry| entry.file_type().is_some_and(|ft| ft.is_file()))
            .filter_map(|entry| {
                let rel = entry.path().strip_prefix(root).ok()?;
                Some(rel.to_string_lossy().replace('\\', "/"))
            })
            .collect::<Vec<_>>();
        overlay.shadowed.extend(walked);
    }
    let base = overlay.base.read();
    let below: Vec<String> = base
        .path_to_idx
        .keys()
        .chain(base.known_binaries.keys())
        .filter(|path| {
            path.match_indices('/')
                .any(|(at, _)| directories.contains(&path[..at]))
        })
        .cloned()
        .collect();
    drop(base);
    overlay.shadowed.extend(below);
}

enum Reuse {
    Text(bm25::Embedding<u32>),
    Binary,
}

/// What the prior overlay already knows about `rel_path` at `stamp`.
fn reusable(prior: &ContentIndex, rel_path: &str, stamp: FileStamp) -> Option<Reuse> {
    if prior.known_binaries.get(rel_path) == Some(&stamp) {
        return Some(Reuse::Binary);
    }
    let id = *prior.path_to_idx.get(rel_path)?;
    let entry = prior.entries.get(id)?.as_ref()?;
    (entry.stamp == stamp)
        .then(|| prior.engine.scorer.embedding(&(id as u32)).cloned())
        .flatten()
        .map(Reuse::Text)
}

#[cfg(test)]
#[path = "overlay_tests.rs"]
mod tests;
