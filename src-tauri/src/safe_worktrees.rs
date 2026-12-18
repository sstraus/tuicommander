//! Repository-scoped preview and confirmed batch over the single-worktree removal flow.

use std::{path::Path, sync::Arc};
use tuic_ipc::paths::CanonicalPath as _;

use serde::{Deserialize, Serialize};

use crate::{state::AppState, worktree as wt, worktree_policy as policy};

#[derive(Serialize)]
struct Row {
    workspace_id: String,
    branch: String,
    path: String,
    reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    fingerprint: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Selection {
    workspace_id: String,
    fingerprint: String,
}

#[derive(Default, Serialize)]
pub(crate) struct Report {
    candidates: Vec<Row>,
    kept: Vec<Row>,
    removed: Vec<Row>,
    failed: Vec<Row>,
}

#[cfg(feature = "desktop")]
impl Report {
    fn confirmation_paths(&self, selected: &[Selection]) -> Result<Vec<String>, String> {
        selected
            .iter()
            .map(|choice| {
                self.candidates
                    .iter()
                    .find(|row| {
                        row.workspace_id == choice.workspace_id
                            && row.fingerprint.as_deref() == Some(choice.fingerprint.as_str())
                    })
                    .map(|row| row.path.clone())
                    .ok_or_else(|| {
                        format!(
                            "Checkout {} changed; preview the worktrees again",
                            choice.workspace_id
                        )
                    })
            })
            .collect()
    }
}

fn removal_blocker(
    preview: &wt::WorktreeRemovalPreview,
    commits_outside_trunk: Result<usize, String>,
    lease: Result<bool, String>,
) -> Option<String> {
    let status = &preview.lifecycle;
    if status.commit_status != wt::WorkspaceCommitStatus::Merged {
        return Some("Branch is not merged into trunk".into());
    }
    if !preview.live_sessions.is_empty() {
        return Some("A terminal or agent is open in this checkout".into());
    }
    if status.dirty_files.is_some_and(|count| count > 0)
        || preview.untracked_files.is_some_and(|count| count > 0)
    {
        return Some("Checkout has modified or untracked files".into());
    }
    if !preview.cleanup_decision.eligible {
        return Some(preview.cleanup_decision.detail.clone());
    }
    match commits_outside_trunk {
        Ok(0) => {}
        Ok(count) => return Some(format!("{count} commits are not on trunk or its upstream")),
        Err(error) => return Some(error),
    }
    match lease {
        Ok(false) => None,
        Ok(true) => Some("Kept by the shared cleanup policy".into()),
        Err(error) => Some(error),
    }
}

fn inspect(
    state: &Arc<AppState>,
    repo: &Path,
    id: &str,
    workspace: &wt::WorkspaceWorktree,
    main: bool,
) -> (Row, bool) {
    let mut row = Row {
        workspace_id: id.into(),
        branch: workspace.branch.clone(),
        path: workspace.path.clone(),
        reason: String::new(),
        fingerprint: None,
    };
    if main {
        row.reason = "Main checkout".into();
        return (row, false);
    }
    let preview = wt::inspect_worktree_removal(state, repo, id);
    let checkout = Path::new(&workspace.path);
    let checkout = checkout
        .canonicalize_verbatim()
        .unwrap_or_else(|_| checkout.to_path_buf());
    let acp_open = state.acp.checkout_session_paths().into_iter().any(|cwd| {
        cwd.canonicalize_verbatim()
            .unwrap_or(cwd)
            .starts_with(&checkout)
    });
    let merged = preview.lifecycle.commit_status == wt::WorkspaceCommitStatus::Merged;
    let blocker = if merged && acp_open {
        Some("An agent conversation is open in this checkout".into())
    } else if merged && preview.cleanup_decision.eligible {
        removal_blocker(
            &preview,
            preview
                .lifecycle
                .tip
                .as_deref()
                .ok_or_else(|| "Checkout tip is unknown".into())
                .and_then(|tip| wt::commits_outside_trunk(repo, tip)),
            policy::is_kept(&repo.to_string_lossy(), &workspace.path),
        )
        .or_else(|| wt::safe_checkout_preview_guard(repo, &workspace.path).err())
    } else {
        removal_blocker(&preview, Ok(0), Ok(false))
    };
    if let Some(reason) = blocker {
        row.reason = reason;
    } else {
        let stamp = preview
            .lifecycle
            .dirty_fingerprint
            .as_deref()
            .ok_or_else(|| "Checkout state is unknown".to_string())
            .and_then(|fingerprint| wt::safe_checkout_stamp(repo, &workspace.path, fingerprint));
        match stamp {
            Ok(stamp) => {
                row.reason = "Merged into trunk; clean, inactive, and no unique commits".into();
                row.fingerprint = Some(stamp);
            }
            Err(error) => row.reason = error,
        }
    }
    (row, merged)
}

pub(crate) async fn run(
    state: Arc<AppState>,
    repo_path: String,
    selected: Option<Vec<Selection>>,
) -> Result<Report, String> {
    tokio::task::spawn_blocking(move || {
        let requested_repo = Path::new(&repo_path);
        let repo = tuic_git::git::canonical_repo_root(requested_repo);
        let canonical = repo.to_str().ok_or("Repository path is not UTF-8")?;
        let inventory = wt::get_worktree_paths_raw(canonical)?;
        let mut report = Report::default();
        if let Some(selected) = selected {
            let script = wt::resolve_archive_script(canonical);
            for choice in selected {
                let id = choice.workspace_id;
                let effect = policy::keep_effect_guard();
                // Re-resolve the id after earlier removals and check each selection again.
                let Ok(workspace) = wt::resolve_removable_workspace(&repo, &id) else {
                    report.failed.push(Row {
                        branch: inventory
                            .get(&id)
                            .map_or_else(|| id.clone(), |wt| wt.branch.clone()),
                        path: inventory
                            .get(&id)
                            .map_or_else(String::new, |wt| wt.path.clone()),
                        workspace_id: id,
                        reason: "Worktree is no longer available".into(),
                        fingerprint: None,
                    });
                    continue;
                };
                let _effect = match effect {
                    Ok(effect) => effect,
                    Err(reason) => {
                        report.failed.push(Row {
                            workspace_id: id,
                            branch: workspace.branch,
                            path: workspace.path,
                            reason,
                            fingerprint: None,
                        });
                        continue;
                    }
                };
                let (mut row, _) = inspect(
                    &state,
                    &repo,
                    &id,
                    &workspace,
                    is_main(&repo, &workspace.path),
                );
                if row.fingerprint.as_deref() != Some(choice.fingerprint.as_str()) {
                    if row.fingerprint.take().is_some() {
                        row.reason = "Checkout changed since confirmation".into();
                    }
                    report.failed.push(row);
                    continue;
                }
                row.fingerprint = None;
                match wt::retain_finished_checkout(
                    &state,
                    canonical,
                    &id,
                    true,
                    script.as_deref(),
                    false,
                    Some(&choice.fingerprint),
                )
                .and_then(|outcome| {
                    outcome.ok_or_else(|| "Checkout is no longer safe to archive".into())
                }) {
                    Ok(outcome) => {
                        wt::drop_label_of_deleted_branch(canonical, &outcome);
                        state.notify_worktree_removed(crate::state::WorktreeRemovedPayload {
                            repo_path: repo_path.clone(),
                            workspace_id: id,
                            branch: outcome.branch,
                        });
                        row.reason = outcome
                            .branch_delete_warning
                            .unwrap_or_else(|| "Removed".into());
                        report.removed.push(row);
                    }
                    Err(error) => {
                        row.reason = error;
                        report.failed.push(row);
                    }
                }
            }
        } else {
            for (id, workspace) in inventory {
                let (row, merged) = inspect(
                    &state,
                    &repo,
                    &id,
                    &workspace,
                    is_main(&repo, &workspace.path),
                );
                if row.fingerprint.is_some() {
                    report.candidates.push(row);
                } else if merged {
                    report.kept.push(row);
                }
            }
            report.candidates.sort_by(|a, b| a.branch.cmp(&b.branch));
            report.kept.sort_by(|a, b| a.branch.cmp(&b.branch));
        }
        Ok(report)
    })
    .await
    .map_err(|error| error.to_string())?
}

fn is_main(repo: &Path, checkout: &str) -> bool {
    Path::new(checkout) == repo
        || tuic_ipc::paths::canonicalize_verbatim(checkout).is_ok_and(|path| path == repo)
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn safe_worktrees(
    state: tauri::State<'_, Arc<AppState>>,
    repo_path: String,
) -> Result<Report, String> {
    run(Arc::clone(&state), repo_path, None).await
}

#[cfg(feature = "desktop")]
#[tauri::command]
pub(crate) async fn remove_safe_worktrees(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<AppState>>,
    repo_path: String,
    selected: Vec<Selection>,
) -> Result<Option<Report>, String> {
    use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

    if selected.is_empty() {
        return Ok(None);
    }
    let state = Arc::clone(&state);
    let preview = run(state.clone(), repo_path.clone(), None).await?;
    let paths = preview.confirmation_paths(&selected)?;
    let (respond, answer) = tokio::sync::oneshot::channel();
    window
        .dialog()
        .message(format!(
            "Archive these merged worktrees? Each checkout is checked again before removal.\n\n{}",
            paths.join("\n")
        ))
        .title("Remove merged worktrees")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Archive".into(),
            "Cancel".into(),
        ))
        .parent(&window)
        .show(move |confirmed| {
            let _ = respond.send(confirmed);
        });
    if answer.await.unwrap_or(false) {
        run(state, repo_path, Some(selected)).await.map(Some)
    } else {
        Ok(None)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{git_cli::git_cmd, state::tests_support};
    use tuic_git::test_fixtures::{setup_test_repo, worktree_with};

    // Catches accepting dirty, live, main, kept or non-trunk checkouts, and a
    // stale selection aborting another selected worktree's normal archive.
    #[tokio::test]
    async fn safe_worktrees_recheck_each_selected_checkout() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(config.path().to_path_buf());
        let repo = setup_test_repo();
        let root = repo.path();
        let path = root
            .canonical_path()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let git = |args: &[&str]| git_cmd(root).args(args.iter().copied()).run().unwrap();
        git(&["branch", "-M", "main"]);
        let mut checkouts = std::collections::BTreeMap::new();
        for branch in ["safe", "stale", "dirty", "live", "kept", "unique"] {
            let checkout = worktree_with(root, branch, false);
            std::fs::write(checkout.join(format!("{branch}.txt")), branch).unwrap();
            git_cmd(&checkout).args(["add", "."]).run().unwrap();
            git_cmd(&checkout)
                .args(["commit", "-m", branch])
                .run()
                .unwrap();
            if branch != "unique" {
                git(&["merge", "--no-edit", branch]);
            }
            checkouts.insert(branch, checkout);
        }
        // Badge proof also accepts the main checkout's current HEAD. This must
        // not let a commit that is absent from trunk become a candidate.
        git(&["switch", "-c", "not-trunk", "unique"]);
        std::fs::write(checkouts["dirty"].join("untracked.txt"), "not committed").unwrap();
        policy::keep(
            &path,
            &checkouts["kept"]
                .canonical_path()
                .unwrap()
                .to_string_lossy(),
            None,
            60_000,
            true,
        )
        .unwrap();
        let state = Arc::new(tests_support::make_test_app_state());
        tests_support::insert_dummy_session(&state, "live-terminal");
        state
            .session_maps
            .sessions
            .get("live-terminal")
            .unwrap()
            .lock()
            .cwd = Some(checkouts["live"].to_string_lossy().into_owned());
        let report = run(state.clone(), path.clone(), None).await.unwrap();
        assert_eq!(
            report
                .candidates
                .iter()
                .map(|row| row.branch.as_str())
                .collect::<Vec<_>>(),
            ["safe", "stale"]
        );
        for (branch, reason) in [
            ("dirty", "untracked"),
            ("live", "terminal"),
            ("kept", "policy"),
            ("unique", "not on trunk"),
        ] {
            assert!(
                report
                    .kept
                    .iter()
                    .any(|row| row.branch == branch && row.reason.contains(reason)),
                "missing {branch}: {reason}; {}",
                serde_json::to_string(&report).unwrap()
            );
        }
        assert!(!report.kept.iter().any(|row| row.path == path));
        std::fs::write(checkouts["stale"].join("late.txt"), "new work").unwrap();
        let mut selected = report
            .candidates
            .into_iter()
            .rev()
            .map(|row| Selection {
                workspace_id: row.workspace_id,
                fingerprint: row.fingerprint.unwrap(),
            })
            .collect::<Vec<_>>();
        selected.insert(
            0,
            Selection {
                workspace_id: "not-trunk".into(),
                fingerprint: "not-authorized".into(),
            },
        );
        let result = run(state, path, Some(selected)).await.unwrap();
        assert!(
            result
                .failed
                .iter()
                .any(|row| row.reason == "Main checkout")
        );
        assert!(result.failed.iter().any(|row| row.branch == "stale"));
        assert_eq!(result.removed[0].branch, "safe");
        assert!(!checkouts["safe"].exists());
        assert!(checkouts["stale"].join("late.txt").is_file());
    }

    pub(crate) fn merged_checkout() -> (tempfile::TempDir, std::path::PathBuf, String) {
        let repo = setup_test_repo();
        let git = |args: &[&str]| {
            git_cmd(repo.path())
                .args(args.iter().copied())
                .run()
                .unwrap()
        };
        git(&["branch", "-M", "main"]);
        let checkout = worktree_with(repo.path(), "safe", true);
        git(&["merge", "--no-edit", "safe"]);
        let path = repo
            .path()
            .canonical_path()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        (repo, checkout, path)
    }

    async fn selection(state: &Arc<AppState>, path: &str) -> Selection {
        let row = run(state.clone(), path.into(), None)
            .await
            .unwrap()
            .candidates
            .pop()
            .unwrap();
        Selection {
            workspace_id: row.workspace_id,
            fingerprint: row.fingerprint.unwrap(),
        }
    }

    #[tokio::test]
    async fn safe_worktrees_refuse_recreated_registration_at_new_path() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(config.path().into());
        let (repo, checkout, path) = merged_checkout();
        let state = Arc::new(tests_support::make_test_app_state());
        let old = selection(&state, &path).await;
        let replacement = checkout.with_file_name("replacement");
        git_cmd(repo.path())
            .args(["worktree", "remove", checkout.to_str().unwrap()])
            .run()
            .unwrap();
        git_cmd(repo.path())
            .args(["worktree", "add", replacement.to_str().unwrap(), "safe"])
            .run()
            .unwrap();
        let report = run(state, path, Some(vec![old])).await.unwrap();
        assert_eq!(
            report.failed[0].reason,
            "Checkout changed since confirmation"
        );
        assert!(replacement.is_dir());
    }

    #[tokio::test]
    async fn safe_worktrees_refuse_edits_hidden_after_preview_by_index_flags() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(config.path().into());
        let (_repo, checkout, path) = merged_checkout();
        let state = Arc::new(tests_support::make_test_app_state());
        let tracked = git_cmd(&checkout).args(["ls-files"]).run().unwrap().stdout;
        let tracked = tracked.lines().next().unwrap();
        for flag in ["--assume-unchanged", "--skip-worktree"] {
            let choice = selection(&state, &path).await;
            git_cmd(&checkout)
                .args(["update-index", flag, tracked])
                .run()
                .unwrap();
            std::fs::write(checkout.join(tracked), b"uncommitted edit").unwrap();
            let report = run(state.clone(), path.clone(), Some(vec![choice]))
                .await
                .unwrap();
            assert!(report.failed[0].reason.contains("index flags"));
            assert_eq!(
                std::fs::read(checkout.join(tracked)).unwrap(),
                b"uncommitted edit"
            );
            git_cmd(&checkout)
                .args(["update-index", &format!("--no-{}", &flag[2..]), tracked])
                .run()
                .unwrap();
            git_cmd(&checkout).args(["restore", tracked]).run().unwrap();
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn safe_worktrees_honor_keep_set_via_repo_alias_after_preview() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(config.path().into());
        let (repo, checkout, path) = merged_checkout();
        let alias = config.path().join("alias");
        std::os::unix::fs::symlink(repo.path(), &alias).unwrap();
        let state = Arc::new(tests_support::make_test_app_state());
        let approved = selection(&state, &path).await;
        assert!(
            policy::workspace_cleanup_keep_impl(
                &state,
                alias.to_str().unwrap(),
                "safe",
                Some(true)
            )
            .unwrap()
        );
        let report = run(state, path, Some(vec![approved])).await.unwrap();
        assert!(report.failed[0].reason.contains("shared cleanup policy"));
        assert!(checkout.is_dir());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[tokio::test]
    async fn safe_worktrees_keep_terminal_that_changed_directory_after_launch() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(config.path().into());
        let (_repo, checkout, path) = merged_checkout();
        let state = Arc::new(tests_support::make_test_app_state());
        let selected = selection(&state, &path).await;
        let ready = config.path().join("entered");
        let mut command = portable_pty::CommandBuilder::new("/bin/sh");
        command.args(["-c", "cd \"$1\" && touch \"$2\" && read -r line", "sh"]);
        command.arg(&checkout);
        command.arg(&ready);
        command.cwd(&path);
        let (terminal, child) = crate::pty::spawn_pty_pair_with_retry(
            portable_pty::PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            || command,
        )
        .unwrap();
        let writer = terminal.master.take_writer().unwrap();
        state.session_maps.sessions.insert(
            "cd-terminal".into(),
            parking_lot::Mutex::new(crate::state::PtySession {
                launch_receipt: None,
                writer: Arc::new(parking_lot::Mutex::new(writer)),
                master: terminal.master,
                _child: child,
                paused: Default::default(),
                worktree: None,
                initial_cwd: Some(path.clone()),
                cwd: Some(path.clone()),
                display_name: None,
                display_name_is_custom: false,
                display_name_from_spawn: false,
                is_remote: false,
                shell: "/bin/sh".into(),
            }),
        );
        let entered = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !ready.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        })
        .await;
        let result = if entered.is_ok() {
            Some(run(state.clone(), path, Some(vec![selected])).await)
        } else {
            None
        };
        let (_, session) = state.session_maps.sessions.remove("cd-terminal").unwrap();
        let mut child = session.into_inner()._child;
        let _ = child.kill();
        let _ = child.wait();
        let report = result.expect("PTY shell never entered checkout").unwrap();
        assert!(report.removed.is_empty());
        assert!(report.failed[0].reason.contains("terminal"));
        assert!(checkout.is_dir());
    }

    #[test]
    fn confirmed_archive_keeps_checkout_when_hook_rewinds_trunk() {
        let (repo, checkout, _) = merged_checkout();
        let stamp = wt::safe_checkout_stamp(
            repo.path(),
            checkout.to_str().unwrap(),
            &wt::dirty_fingerprint_at(&checkout).unwrap().0,
        )
        .unwrap();
        let update = "git update-ref refs/heads/main HEAD~1";
        let result =
            wt::archive_worktree_confirmed(repo.path(), "safe", Some(update), &stamp, |_| Ok(()));
        assert_eq!(result.unwrap_err(), "Checkout has commits not on trunk");
        assert!(checkout.is_dir());
    }

    #[tokio::test]
    async fn safe_worktrees_refuse_terminal_owned_by_another_host() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _config = crate::config::set_config_dir_override(config.path().into());
        let (_repo, checkout, path) = merged_checkout();
        let state = Arc::new(tests_support::make_test_app_state());
        let selected = selection(&state, &path).await;
        let (shell, flag) = crate::test_support::host_shell();
        let mut command = portable_pty::CommandBuilder::new(shell);
        command.args([flag, &tuic_test_support::wait_for_stdin_script()]);
        command.cwd(&checkout);
        let (_terminal, mut child) = crate::pty::spawn_pty_pair_with_retry(
            portable_pty::PtySize {
                rows: 24,
                cols: 80,
                pixel_width: 0,
                pixel_height: 0,
            },
            || command,
        )
        .unwrap();
        // Independent admission, with no row in the archiving host's session map.
        let report = run(state, path, Some(vec![selected])).await.unwrap();
        let _ = child.kill();
        let _ = child.wait();
        assert!(report.failed[0].reason.contains("terminal or agent"));
        assert!(checkout.is_dir());
    }
}
