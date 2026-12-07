//! Display-only descriptions shared by launch adapters.
#[derive(Debug, PartialEq)]
pub(crate) enum PtyDescriptionUpdate {
    Unchanged,
    Set(Option<String>),
}

pub(crate) const INFERRED_PTY_DESCRIPTION_MAX_CHARS: usize = 160;

/// Resolve the description for a newly orchestrated PTY. Callers with a rich
/// orchestration surface can set or clear it explicitly; callers whose spawn
/// schema only carries a task prompt still get a compact, display-only summary.
/// This never changes the prompt delivered to the child.
pub(crate) fn resolve_spawn_pty_description(
    update: PtyDescriptionUpdate,
    prompt: &str,
) -> Option<String> {
    match update {
        PtyDescriptionUpdate::Set(description) => description,
        PtyDescriptionUpdate::Unchanged => {
            let collapsed = prompt.split_whitespace().collect::<Vec<_>>().join(" ");
            if collapsed.is_empty() {
                return None;
            }

            let mut chars = collapsed.chars();
            let prefix: String = chars
                .by_ref()
                .take(INFERRED_PTY_DESCRIPTION_MAX_CHARS)
                .collect();
            if chars.next().is_none() {
                Some(prefix)
            } else {
                let mut truncated: String = prefix
                    .chars()
                    .take(INFERRED_PTY_DESCRIPTION_MAX_CHARS - 1)
                    .collect();
                truncated.push('…');
                Some(truncated)
            }
        }
    }
}
