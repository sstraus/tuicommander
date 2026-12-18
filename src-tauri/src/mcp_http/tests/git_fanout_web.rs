use std::{
    fmt::Write as _,
    net::SocketAddr,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tuic_ipc::paths::CanonicalPath as _;

use axum::{
    Json,
    extract::Request,
    http::{Method, StatusCode},
    middleware::{self, Next},
    response::IntoResponse,
};
use parking_lot::{Condvar, Mutex};
use serde::Serialize;
use tokio::net::TcpListener;

const REF_COUNT: usize = 1_024;

#[derive(Default)]
pub(crate) struct HelperCounts {
    requests: AtomicUsize,
    loader_attempts: AtomicUsize,
    completed: AtomicUsize,
    held: Mutex<bool>,
    released: Condvar,
}

#[derive(Serialize)]
struct HelperSnapshot {
    requests: usize,
    loader_attempts: usize,
    completed: usize,
}

impl HelperCounts {
    pub(crate) fn record_request(&self) {
        self.requests.fetch_add(1, Ordering::Relaxed);
    }

    pub(crate) fn record_load(&self) {
        let mut held = self.held.lock();
        self.loader_attempts.fetch_add(1, Ordering::Relaxed);
        assert!(
            !self
                .released
                .wait_while_for(&mut held, |held| *held, Duration::from_secs(12))
                .timed_out(),
            "fixture did not release the Git cache loader"
        );
    }

    fn set_held(&self, held: bool) {
        *self.held.lock() = held;
        if !held {
            self.released.notify_all();
        }
    }

    fn snapshot(&self) -> HelperSnapshot {
        HelperSnapshot {
            requests: self.requests.load(Ordering::Relaxed),
            loader_attempts: self.loader_attempts.load(Ordering::Relaxed),
            completed: self.completed.load(Ordering::Relaxed),
        }
    }
}

pub(crate) struct CacheProbe {
    path: String,
    pub(crate) branch_details: HelperCounts,
    pub(crate) merged_branches: HelperCounts,
    recent_completed: AtomicUsize,
}

impl CacheProbe {
    pub(crate) fn matches(&self, path: &str) -> bool {
        self.path == path
    }

    fn hold_loaders(&self, held: bool) {
        self.branch_details.set_held(held);
        self.merged_branches.set_held(held);
    }

    async fn observe(&self, request: Request, next: Next) -> axum::response::Response {
        let route = request.uri().path();
        let query = request.uri().query().unwrap_or_default();
        if request.method() == Method::POST && route == "/fixture/loaders" {
            match query {
                "hold" => self.hold_loaders(true),
                "release" => self.hold_loaders(false),
                _ => return StatusCode::BAD_REQUEST.into_response(),
            }
            return StatusCode::NO_CONTENT.into_response();
        }
        if request.method() != Method::GET {
            return StatusCode::NOT_FOUND.into_response();
        }
        let completed = match route {
            "/fixture/counts" => {
                return Json(serde_json::json!({
                    "branch_details": self.branch_details.snapshot(),
                    "merged_branches": self.merged_branches.snapshot(),
                    "recent_completed": self.recent_completed.load(Ordering::Relaxed),
                }))
                .into_response();
            }
            "/events" => return next.run(request).await,
            "/repo/branches-detail" => &self.branch_details.completed,
            "/repo/branches/merged" => &self.merged_branches.completed,
            "/repo/recent-branches" => &self.recent_completed,
            _ => return StatusCode::NOT_FOUND.into_response(),
        };
        if !url::form_urlencoded::parse(query.as_bytes())
            .any(|(key, value)| key == "path" && self.matches(&value))
        {
            return StatusCode::BAD_REQUEST.into_response();
        }
        let response = next.run(request).await;
        if response.status().is_success() {
            completed.fetch_add(1, Ordering::Relaxed);
        }
        response
    }
}

fn seed_refs(repo: &Path) {
    let git = || crate::git_cli::git_cmd(repo).timeout(Duration::from_secs(10));
    git().args(["init", "-b", "main"]).run().unwrap();
    for message in ["Base", "Main tip"] {
        git()
            .args([
                "-c",
                "user.name=Fixture Author",
                "-c",
                "user.email=test@example.test",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--allow-empty",
                "-m",
                message,
            ])
            .env("GIT_AUTHOR_DATE", "2020-01-01T00:00:00Z")
            .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z")
            .run()
            .unwrap();
    }
    let mut updates = String::new();
    for index in 0..REF_COUNT - 1 {
        writeln!(updates, "create refs/heads/fixture/{index:04} HEAD").unwrap();
    }
    git()
        .args(["update-ref", "--stdin"])
        .run_with_input(&updates)
        .unwrap();
    let count = git()
        .args(["for-each-ref", "--format=%(refname)", "refs/heads"])
        .run()
        .unwrap()
        .stdout
        .lines()
        .count();
    assert_eq!(count, REF_COUNT);
    println!("Seeded and independently counted {count} local Git refs.");
}

// Use the same repository generator and branch-detail loader as the browser
// fixture, but do not create a router, cache probe, or watcher for this sample.
#[test]
#[ignore = "Opt-in clone timing on the large Git fan-out fixture"]
fn clone_branch_details_from_large_git_fixture() {
    use std::{hint::black_box, time::Instant};

    let repo = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let path = repo.path().canonical_path().unwrap();
    seed_refs(&path);
    let branches = crate::git::get_branches_detail_impl(&path).unwrap();
    assert_eq!(branches.len(), REF_COUNT);
    let string_bytes: usize = branches
        .iter()
        .map(|branch| {
            branch.name.len()
                + [
                    &branch.upstream,
                    &branch.last_commit_date,
                    &branch.last_commit_message,
                    &branch.last_commit_author,
                    &branch.base_branch,
                ]
                .into_iter()
                .filter_map(|value| value.as_deref())
                .map(str::len)
                .sum::<usize>()
        })
        .sum();
    let branches = Arc::new(branches);
    for _ in 0..5 {
        drop(black_box(black_box(branches.as_ref()).clone()));
    }
    let mut samples = [Duration::ZERO; 40];
    for sample in &mut samples {
        let start = Instant::now();
        let copy = black_box(black_box(branches.as_ref()).clone());
        *sample = start.elapsed();
        drop(copy);
    }
    samples.sort_unstable();
    println!(
        "BranchDetail Vec clone: rows={}, samples={}, logical_string_bytes_per_clone={}, p50_us={:.3}, p95_us={:.3}",
        branches.len(),
        samples.len(),
        string_bytes,
        samples[19].as_secs_f64() * 1e6,
        samples[37].as_secs_f64() * 1e6,
    );
}

struct WatchGuard<'a> {
    path: &'a str,
    state: &'a Arc<crate::AppState>,
}

impl Drop for WatchGuard<'_> {
    fn drop(&mut self) {
        crate::repo_watcher::stop_watching(self.path, self.state);
    }
}

async fn await_watcher<'a>(path: &'a str, state: &'a Arc<crate::AppState>) -> WatchGuard<'a> {
    let mut readiness = state.event_bus.subscribe_shared();
    crate::repo_watcher::start_watching(path, state).unwrap();
    let watch = WatchGuard { path, state };
    crate::git_cli::git_cmd(Path::new(path))
        .args(["update-ref", "refs/heads/fixture/0000", "HEAD^"])
        .timeout(Duration::from_secs(10))
        .run()
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let event = readiness.recv().await.expect("watcher readiness subscription");
            if matches!(
                &event.event,
                crate::state::AppEvent::RepoChanged { repo_path, kind }
                    if repo_path == path && matches!(kind, crate::repo_watcher::RepoChangeKind::GitState)
            ) {
                break;
            }
        }
    })
    .await
    .expect("Git watcher did not deliver the setup GitState event");
    watch
}

// Catches: stale branch rows after a watcher event, duplicate cache loads
// during measured helper overlap, or reloading an explicitly primed value.
#[tokio::test]
#[ignore = "Opt-in Git fan-out fixture: requires local Vitest and Node EventSource"]
async fn repo_changed_refreshes_mounted_web_branches() {
    let repo = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
    let repo_path = repo.path().canonical_path().unwrap();
    let path = repo_path.to_str().unwrap();
    seed_refs(&repo_path);

    let probe = Arc::new(CacheProbe {
        path: path.to_owned(),
        branch_details: HelperCounts::default(),
        merged_branches: HelperCounts::default(),
        recent_completed: AtomicUsize::default(),
    });
    let mut state = crate::state::tests_support::make_test_app_state();
    state.git_cache.fanout_probe = Some(probe.clone());
    let state = Arc::new(state);
    // The setup event and its cache invalidation precede the HTTP listener.
    let watch = await_watcher(path, &state).await;

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let middleware_probe = probe.clone();
    let app = super::build_router(state.clone(), true, false).layer(middleware::from_fn(
        move |request: Request, next: Next| {
            let probe = middleware_probe.clone();
            async move { probe.observe(request, next).await }
        },
    ));
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
    });
    let project = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let child = tokio::time::timeout(
        Duration::from_secs(55),
        tuic_ipc::process::background_tokio_command("node")
            .args([
                "node_modules/vitest/vitest.mjs",
                "run",
                "--config",
                "vitest.git-fanout.config.ts",
            ])
            .current_dir(project)
            .env("NODE_OPTIONS", "--experimental-eventsource")
            .env("TUIC_GIT_FANOUT_ORIGIN", origin)
            .env("TUIC_GIT_FANOUT_REPO", path)
            .kill_on_drop(true)
            .output(),
    )
    .await;

    probe.hold_loaders(false);
    drop(watch);
    server.abort();
    let _ = server.await;
    let output = child.expect("Vitest did not exit").expect("start Vitest");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stdout}\n{stderr}");
    print!("{stdout}");
}
