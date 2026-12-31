//! The only place that canonicalizes a path. Clippy `disallowed-methods`
//! rejects `std::fs::canonicalize` and `Path::canonicalize` everywhere else.
//!
//! On Windows the std functions return a verbatim `\\?\C:\…` path. Git, shells
//! and most tools cannot use that spelling (`git worktree add` fails with
//! "could not create leading directories of '//?/C:/…'"). Use
//! [`canonical_path`]: it returns the plain `C:\…` spelling and keeps the
//! verbatim form only when the plain one would name a different file (a
//! reserved device name or a path over the legacy length limit). On every
//! other platform the two functions are identical.

use std::io;
use std::path::{Path, PathBuf};

/// Canonicalize without the Windows verbatim prefix. Use this one.
pub fn canonical_path(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// Convert an already resolved or stored path for an external program, without a
/// second filesystem lookup. Keep the original spelling for persisted identity keys.
pub fn program_path(resolved: &Path) -> &Path {
    dunce::simplified(resolved)
}

/// `std::fs::canonicalize` unchanged: a `\\?\` path on Windows. Production code
/// that stores or compares this spelling keeps it; never pass the result to git,
/// a shell or the user.
#[allow(clippy::disallowed_methods)]
pub fn canonicalize_verbatim(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

/// Method forms of the two functions above.
pub trait CanonicalPath {
    fn canonical_path(&self) -> io::Result<PathBuf>;
    fn canonicalize_verbatim(&self) -> io::Result<PathBuf>;
}

impl CanonicalPath for Path {
    fn canonical_path(&self) -> io::Result<PathBuf> {
        canonical_path(self)
    }

    fn canonicalize_verbatim(&self) -> io::Result<PathBuf> {
        canonicalize_verbatim(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_path_never_has_the_verbatim_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let canonical = dir.path().canonical_path().unwrap();
        assert!(!canonical.to_string_lossy().starts_with(r"\\?\"));
        assert!(canonical.is_absolute());
        assert_eq!(canonical.canonical_path().unwrap(), canonical);
    }
}
