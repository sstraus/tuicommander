//! Transport-independent launch input validation.
pub(crate) const MAX_TERMINAL_DIMENSION: u16 = 500;

/// Validate terminal dimensions (rows/cols) are within sane bounds.
pub(crate) fn validate_terminal_size(rows: u16, cols: u16) -> Result<(), String> {
    if rows == 0 || rows > MAX_TERMINAL_DIMENSION {
        return Err(format!(
            "rows must be between 1 and {MAX_TERMINAL_DIMENSION}, got {rows}"
        ));
    }
    if cols == 0 || cols > MAX_TERMINAL_DIMENSION {
        return Err(format!(
            "cols must be between 1 and {MAX_TERMINAL_DIMENSION}, got {cols}"
        ));
    }
    Ok(())
}

/// Core path validation logic shared by HTTP and MCP handlers.
/// Rejects empty paths, null bytes, relative traversals, and non-absolute paths.
///
/// This is a syntactic filter, not a canonical one: it does not resolve
/// symlinks or `.` segments, and the `..` check is a substring match (so
/// paths containing `..` in legitimate filenames are also rejected). Callers
/// that must enforce a containment boundary (e.g. "within a registered
/// repo") are responsible for that check themselves — see
/// `fs_routes::is_within_repo_roots`.
pub(crate) fn validate_path_string(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("path is required".to_string());
    }
    if path.contains("..") || path.contains('\0') {
        return Err("Path traversal is not allowed".to_string());
    }
    if !crate::fs::is_absolute_on_any_platform(path) {
        return Err("Path must be absolute".to_string());
    }
    Ok(())
}
