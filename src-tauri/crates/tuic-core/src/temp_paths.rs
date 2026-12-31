//! Temporary locations shared by repository repair and orphan cleanup.

use std::path::{Component, Path, PathBuf};
use tuic_ipc::paths::CanonicalPath as _;

/// OS-configured temporary directories and the scratch roots used by TUIC tooling.
pub fn recognized_temp_roots() -> Vec<PathBuf> {
    let mut roots = vec![std::env::temp_dir()];
    for key in ["TMPDIR", "TMP", "TEMP"] {
        if let Some(root) = std::env::var_os(key).filter(|value| !value.is_empty()) {
            roots.push(PathBuf::from(root));
        }
    }
    if cfg!(unix) {
        roots.extend(
            [
                "/tmp",
                "/private/tmp",
                "/var/folders",
                "/private/var/folders",
            ]
            .map(PathBuf::from),
        );
    }
    roots
}

fn normalized(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                result.pop();
            }
            other => result.push(other.as_os_str()),
        }
    }
    result
}

/// Resolve existing ancestors too: a missing checkout below a symlink into a
/// temporary root must not become eligible for registration cleanup.
fn resolved(path: &Path) -> PathBuf {
    let mut ancestor = path;
    let mut suffix = Vec::new();
    loop {
        if let Ok(mut canonical) = ancestor.canonicalize_verbatim() {
            for component in suffix.iter().rev() {
                canonical.push(component);
            }
            return normalized(&canonical);
        }
        let Some(name) = ancestor.file_name() else {
            return normalized(path);
        };
        suffix.push(name);
        let Some(parent) = ancestor.parent() else {
            return normalized(path);
        };
        ancestor = parent;
    }
}

/// Match components, not string prefixes, in both registered and resolved forms.
/// A symlink out of a scratch directory is still a temporary registration.
pub fn is_under_temp_roots(path: &Path, roots: &[PathBuf]) -> bool {
    if roots.is_empty() {
        return false;
    }
    let lexical = normalized(path);
    let canonical = resolved(path);
    roots.iter().filter(|root| root.is_absolute()).any(|root| {
        let root_lexical = normalized(root);
        let root_canonical = resolved(root);
        lexical.starts_with(&root_lexical) || canonical.starts_with(&root_canonical)
    })
}

/// Roots of *persistent* test fixtures that sit under a temp root but must classify as
/// persistent.
///
/// Tests of orphan cleanup and registration repair need a checkout the classifier treats
/// as persistent, but the only writable scratch an agent sandbox offers is under
/// `$TMPDIR`, which is a recognised temp root. The fixture root
/// (`tuic_test_support::non_temporary_fixture_root_path`, below the per-run test root)
/// is therefore exempted. Computed once and never created here: the classifier resolves
/// it like any other root. Empty unless the `test-support` feature is on, which the app
/// and `tuic-git` enable for their test builds, so production classification is exactly
/// [`recognized_temp_roots`].
#[cfg(feature = "test-support")]
pub fn persistent_fixture_roots() -> &'static [PathBuf] {
    static ROOTS: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
    ROOTS.get_or_init(|| vec![tuic_test_support::non_temporary_fixture_root_path()])
}

#[cfg(not(feature = "test-support"))]
pub fn persistent_fixture_roots() -> &'static [PathBuf] {
    &[]
}

/// The classifier with both root lists injected, so a loop computes them once.
pub fn is_temporary_path_in(
    path: &Path,
    temp_roots: &[PathBuf],
    fixture_roots: &[PathBuf],
) -> bool {
    is_under_temp_roots(path, temp_roots) && !is_under_temp_roots(path, fixture_roots)
}

pub fn is_temporary_path(path: &Path) -> bool {
    is_temporary_path_in(path, &recognized_temp_roots(), persistent_fixture_roots())
}
