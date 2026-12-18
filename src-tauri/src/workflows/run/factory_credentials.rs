//! Ephemeral factory credential bindings. Nothing here is a ledger value.
use super::neutral::NeutralStartRequest;
use serde::Deserialize;
#[cfg(not(feature = "desktop"))]
use std::path::PathBuf;
use std::{
    collections::{BTreeMap, HashMap},
    future::Future,
    pin::Pin,
    sync::Arc,
};

type TokenFuture<'a> = Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>>;
#[derive(Clone, Copy)]
pub(crate) enum CredentialKind {
    GitHub,
    OpenaiCodex,
}
impl CredentialKind {
    #[cfg(not(feature = "desktop"))]
    fn wire(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::OpenaiCodex => "openai-codex",
        }
    }
}
pub(crate) trait LeaseResolver: Send + Sync {
    fn resolve<'a>(
        &'a self,
        kind: CredentialKind,
        repository: &'a str,
        bearer: &'a str,
    ) -> TokenFuture<'a>;
}

// Deliberately neither Debug nor Serialize: bearer values must not enter logs or receipts.
#[derive(Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Registration {
    pub reference: String,
    pub bearer: String,
    pub request_id: String,
    pub project: String,
    pub repository: String,
    /// Node-owned metadata; expiry is enforced by resolution, not a local clock.
    pub expires_at_ms: i64,
}

#[derive(Default)]
struct Bindings {
    references: HashMap<String, Arc<Registration>>,
    runs: HashMap<String, String>,
}

#[derive(Default)]
pub(crate) struct FactoryCredentials {
    resolver: parking_lot::RwLock<Option<Arc<dyn LeaseResolver>>>,
    bindings: parking_lot::Mutex<Bindings>,
}

impl FactoryCredentials {
    #[cfg(not(feature = "desktop"))]
    pub(crate) fn configure(&self, socket: PathBuf) -> Result<(), String> {
        if !socket.is_absolute() {
            return Err("factory credential socket must be an absolute node-installed path".into());
        }
        *self.resolver.write() = Some(Arc::new(NodeResolver(socket)));
        Ok(())
    }
    pub(crate) fn enabled(&self) -> bool {
        self.resolver.read().is_some()
    }
    pub(crate) fn register(&self, registration: Registration) -> Result<(), String> {
        if !self.enabled() {
            return Err("factory credentials are not enabled".into());
        }
        if registration.reference.len() != 48
            || !registration.reference.starts_with("fbl1_")
            || !registration.reference[5..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !registration.bearer.starts_with("fb1_")
            || !(5..=512).contains(&registration.bearer.len())
            || registration.bearer.chars().any(char::is_control)
            || registration.request_id.is_empty()
            || registration.request_id.len() > 1024
            || !std::path::Path::new(&registration.project).is_absolute()
            || crate::workflows::github_trigger::repository(&registration.repository)?
                != registration.repository
        {
            return Err("invalid bounded factory credential registration".into());
        }
        let mut bindings = self.bindings.lock();
        if let Some(previous) = bindings.references.get(&registration.reference) {
            return if **previous == registration {
                Ok(())
            } else {
                Err("factory credential reference cannot be replaced".into())
            };
        }
        bindings
            .references
            .insert(registration.reference.clone(), Arc::new(registration));
        Ok(())
    }
    pub(crate) fn settled(&self, run: &str) {
        let mut bindings = self.bindings.lock();
        if let Some(reference) = bindings.runs.remove(run) {
            bindings.references.remove(&reference);
        }
    }
    pub(crate) fn admit(
        &self,
        reference: Option<&str>,
        request: &NeutralStartRequest,
    ) -> Result<(), String> {
        if !self.enabled() {
            return if reference.is_none() {
                Ok(())
            } else {
                Err("factory credential reference supplied in desktop mode".into())
            };
        }
        let bindings = self.bindings.lock();
        let entry = reference
            .and_then(|r| bindings.references.get(r))
            .ok_or("factory start requires a live registered credential reference")?;
        if entry.project != request.publication.project || entry.request_id != request.request_id {
            return Err("factory credential registration differs from the start".into());
        }
        Ok(())
    }
    pub(crate) fn bind(
        &self,
        reference: Option<&str>,
        request: &NeutralStartRequest,
        run: &str,
    ) -> Result<(), String> {
        self.admit(reference, request)?;
        let Some(reference) = reference else {
            return Ok(());
        };
        let mut bindings = self.bindings.lock();
        if bindings
            .runs
            .get(run)
            .is_some_and(|existing| existing != reference)
        {
            return Err("factory run credential binding cannot be replaced".into());
        }
        if bindings
            .runs
            .iter()
            .any(|(id, bound)| id != run && bound == reference)
        {
            return Err("factory credential reference is already bound to another run".into());
        }
        if !bindings.references.contains_key(reference) {
            return Err("factory credential reference is unavailable".into());
        }
        bindings.runs.insert(run.into(), reference.into());
        Ok(())
    }
    pub(crate) async fn token(
        &self,
        run: &str,
        repository: &str,
    ) -> Result<Option<String>, String> {
        self.resolve(run, Some(repository), CredentialKind::GitHub)
            .await
    }

    /// Launch-only: never cache or copy this environment into run state.
    pub(crate) async fn connection_env(
        &self,
        run: &str,
    ) -> Result<Option<BTreeMap<String, String>>, String> {
        self.resolve(run, None, CredentialKind::OpenaiCodex)
            .await
            .map(|token| {
                token.map(|token| BTreeMap::from([("OPENAI_CODEX_ACCESS_TOKEN".into(), token)]))
            })
            // Resolver errors are untrusted and may contain response/credential bytes.
            .map_err(|_| "workflow subscription credential is unavailable".into())
    }

    async fn resolve(
        &self,
        run: &str,
        repository: Option<&str>,
        kind: CredentialKind,
    ) -> Result<Option<String>, String> {
        let Some(resolver) = self.resolver.read().clone() else {
            return Ok(None);
        };
        let entry = {
            let bindings = self.bindings.lock();
            bindings
                .runs
                .get(run)
                .and_then(|reference| bindings.references.get(reference))
                .cloned()
                .ok_or("factory run credential binding is unavailable")?
        };
        if repository.is_some_and(|repository| entry.repository != repository) {
            return Err("factory credential repository differs".into());
        }
        let token = resolver
            .resolve(kind, &entry.repository, &entry.bearer)
            .await?;
        let bindings = self.bindings.lock();
        if !bindings
            .runs
            .get(run)
            .and_then(|reference| bindings.references.get(reference))
            .is_some_and(|current| Arc::ptr_eq(current, &entry))
        {
            return Err("factory run credential binding is unavailable".into());
        }
        if token.is_empty() || token.len() > 8192 || token.chars().any(char::is_whitespace) {
            return Err("node credential response is invalid".into());
        }
        Ok(Some(token))
    }
}

#[cfg(not(feature = "desktop"))]
struct NodeResolver(PathBuf);
#[cfg(not(feature = "desktop"))]
impl LeaseResolver for NodeResolver {
    fn resolve<'a>(
        &'a self,
        kind: CredentialKind,
        repository: &'a str,
        bearer: &'a str,
    ) -> TokenFuture<'a> {
        Box::pin(async move {
            #[cfg(unix)]
            {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                // This is the node's local control socket, not an outbound provider request.
                let result = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                    let mut stream = tokio::net::UnixStream::connect(&self.0).await
                        .map_err(|_| "node credential socket is unavailable")?;
                    let body = serde_json::to_vec(&serde_json::json!({"kind":kind.wire(), "repository":repository,"bearer":bearer}))
                        .map_err(|_| "node credential request is invalid")?;
                    let header = format!("POST /credential HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",body.len());
                    stream.write_all(header.as_bytes()).await.map_err(|_| "node credential request failed")?;
                    stream.write_all(&body).await.map_err(|_| "node credential request failed")?;
                    let mut response = Vec::new();
                    stream.take(32769).read_to_end(&mut response).await.map_err(|_| "node credential response failed")?;
                    if response.len() > 32768 { return Err("node credential response exceeds bound"); }
                    let boundary = response.windows(4).position(|w| w == b"\r\n\r\n").ok_or("node credential response is malformed")?;
                    let header = std::str::from_utf8(&response[..boundary]).map_err(|_| "node credential response is malformed")?;
                    if boundary > 8192 || !header.lines().next().is_some_and(|line| line == "HTTP/1.1 200 OK" || line == "HTTP/1.0 200 OK")
                        || header.to_ascii_lowercase().contains("transfer-encoding:")
                    { return Err("node denied factory credentials or returned an unsupported response"); }
                    #[derive(Deserialize)]
                    #[serde(deny_unknown_fields)]
                    struct Response { token: String }
                    let response: Response = serde_json::from_slice(&response[boundary+4..]).map_err(|_| "node credential response is invalid")?;
                    Ok(response.token)
                }).await;
                result
                    .map_err(|_| "node credential resolution timed out".to_owned())?
                    .map_err(str::to_owned)
            }
            #[cfg(not(unix))]
            {
                let _ = (kind, repository, bearer);
                Err("factory node credential sockets require Unix".into())
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workflows::neutral_api::{model::NeutralAction, neutral_action};
    use crate::workflows::run::{
        native_github::{GitHubAction, GitHubRequest},
        native_test_support::Fixture,
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    struct Resolver {
        revoked: AtomicBool,
    }
    impl LeaseResolver for Resolver {
        fn resolve<'a>(&'a self, _: CredentialKind, _: &'a str, _: &'a str) -> TokenFuture<'a> {
            Box::pin(async move {
                if self.revoked.load(Ordering::Acquire) {
                    Err("lease revoked".into())
                } else {
                    Ok("factory-token-fixture".into())
                }
            })
        }
    }

    /// A factory run bound to a live lease on a worker that has no account token.
    pub(super) fn live_factory_run(
        f: &Fixture,
        letter: char,
    ) -> super::super::neutral_execution::NeutralExecution {
        f.state.workflow_runtime.attach_owner(f.owner.clone());
        *f.owner.state.lock() = Arc::downgrade(&f.state);
        let path = f.context.workspace_path();
        super::super::check::git_output(
            path,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/owner/repo.git",
            ],
        )
        .unwrap();
        let request = GitHubRequest {
            source_intent: None,
            account: crate::github_account::GitHubAccount::GITHUB_COM_ID.into(),
            repository: "owner/repo".into(),
            commit: super::super::check::git_output(path, &["rev-parse", "HEAD"]).unwrap(),
            tree: super::super::check::git_output(path, &["rev-parse", "HEAD^{tree}"]).unwrap(),
            action: GitHubAction::MarkReady { number: 3 },
        };
        let run = f.start(
            "publication.github",
            serde_json::to_value(&request).unwrap(),
        );
        let credentials = &f.state.workflow_runtime.factory_credentials;
        *credentials.resolver.write() = Some(Arc::new(Resolver {
            revoked: AtomicBool::new(false),
        }));
        let reference = format!("fbl1_{}", letter.to_string().repeat(43));
        credentials
            .register(Registration {
                reference: reference.clone(),
                bearer: "fb1_factory-fixture-bearer".into(),
                request_id: run.run.request.request_id.clone(),
                project: path.to_string_lossy().into(),
                repository: "owner/repo".into(),
                expires_at_ms: super::super::store::now_ms() + 60000,
            })
            .unwrap();
        neutral_action(
            &f.state,
            path.to_str().unwrap(),
            NeutralAction::StartFactory {
                request: run.run.request.clone(),
                credential_reference: reference,
            },
            Some(super::super::NativeCaller::Agent("trusted".into())),
        )
        .unwrap();
        // A factory worker has no repository account token to fall back to.
        f.state
            .github
            .disconnected
            .store(true, std::sync::atomic::Ordering::Relaxed);
        run
    }

    // Catches: a factory GraphQL write (MarkReady) that ignores the resolved
    // lease token and goes through the ambient github.com account chain
    // (runtime token, then env/gh/keyring candidates on 401), because
    // graphql_with_retry drops a prefetched token for the default account.
    #[tokio::test]
    async fn factory_graphql_write_sends_the_lease_token_not_the_ambient_account_chain() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().into());
        let f = Fixture::new();
        let run = live_factory_run(&f, 'g');
        // Close the GraphQL bucket of the account: a call that really sends
        // the lease token is refused unsent, so the test stays offline.
        let mut server = mockito::Server::new_async().await;
        server
            .mock("POST", "/graphql")
            .with_status(429)
            .with_header("retry-after", "60")
            .create_async()
            .await;
        let account = crate::github::github_com_account(&f.state);
        let _ = crate::github::graphql_request(
            &f.state,
            &account,
            crate::provider_gateway::contracts::Origin::interactive("test"),
            "token",
            &format!("{}/graphql", server.url()),
            "query { viewer { login } }",
            &serde_json::json!({}),
        )
        .await;
        let api = crate::github_pr_api::RepoApi::workflow(
            &f.state,
            f.context.workspace_path().to_str().unwrap(),
            crate::provider_gateway::contracts::Origin::interactive("test.factory_credentials"),
            &run.run.id,
        )
        .await
        .unwrap();
        use crate::github_pr_api::PrApi;
        let error = api
            .graphql("mutation { fixture }", serde_json::json!({}))
            .await
            .unwrap_err();
        assert!(
            error.starts_with("rate-limit:"),
            "a factory GraphQL write must use the lease token, not the account chain: {error}"
        );
    }

    // Catches: factory-mode GitHub access that still resolves the repository
    // account token (publication recovery, issue read/triage/handoff call
    // RepoApi::resolve), the fallback that factory mode must not have.
    #[tokio::test]
    async fn factory_mode_never_hands_out_the_repository_account_token() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().into());
        let f = Fixture::new();
        live_factory_run(&f, 'r');
        f.state
            .github
            .disconnected
            .store(false, std::sync::atomic::Ordering::Relaxed);
        *f.state.github.token.write() = Some("ambient-must-not-be-used".into());
        let resolved = crate::github_pr_api::RepoApi::resolve(
            &f.state,
            f.context.workspace_path().to_str().unwrap(),
            crate::provider_gateway::contracts::Origin::interactive("test.factory_credentials"),
        )
        .await;
        if let Ok(api) = resolved {
            assert_ne!(
                api.write_token().await.unwrap(),
                "ambient-must-not-be-used",
                "factory mode resolved the repository account token"
            );
        }
    }

    // Catches settled runs retaining their bearer registration indefinitely.
    #[tokio::test]
    async fn terminal_run_without_unsettled_effects_releases_its_registration() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().into());
        let f = Fixture::new();
        let run = live_factory_run(&f, 's');
        let credentials = &f.state.workflow_runtime.factory_credentials;
        assert_eq!(
            credentials.token(&run.run.id, "owner/repo").await.unwrap(),
            Some("factory-token-fixture".into())
        );
        let snapshot = f.owner.store.neutral_execution(&run.run.id).unwrap();
        let terminal = f
            .owner
            .neutral_command(
                &run.run.id,
                "cancel-before-effects",
                snapshot.sequence,
                super::super::neutral_execution::NeutralExecutionCommand::Cancel,
            )
            .unwrap();
        assert_eq!(
            terminal.status,
            super::super::neutral_execution::NeutralStatus::Cancelled
        );
        assert!(credentials.token(&run.run.id, "owner/repo").await.is_err());
        assert!(
            credentials
                .admit(Some(&format!("fbl1_{}", "s".repeat(43))), &run.run.request)
                .is_err()
        );
    }

    // Catches ambient fallback after node refusal, durable credential material,
    // rebinding after restart, and worker-local source starts.
    #[tokio::test]
    async fn node_refusal_fences_native_write_without_retaining_credentials_or_starting_triggers() {
        let config = tempfile::tempdir_in(crate::test_support::test_temp_root()).unwrap();
        let _guard = crate::config::set_config_dir_override(config.path().into());
        let f = Fixture::new();
        f.state.workflow_runtime.attach_owner(f.owner.clone());
        *f.owner.state.lock() = Arc::downgrade(&f.state);
        let path = f.context.workspace_path();
        super::super::check::git_output(
            path,
            &[
                "remote",
                "add",
                "origin",
                "https://github.com/owner/repo.git",
            ],
        )
        .unwrap();
        let request = GitHubRequest {
            source_intent: None,
            account: crate::github_account::GitHubAccount::GITHUB_COM_ID.into(),
            repository: "owner/repo".into(),
            commit: super::super::check::git_output(path, &["rev-parse", "HEAD"]).unwrap(),
            tree: super::super::check::git_output(path, &["rev-parse", "HEAD^{tree}"]).unwrap(),
            action: GitHubAction::MarkReady { number: 3 },
        };
        let run = f.start(
            "publication.github",
            serde_json::to_value(&request).unwrap(),
        );
        let reference = format!("fbl1_{}", "a".repeat(43));
        let bearer = "fb1_factory-fixture-bearer";
        let resolver = Arc::new(Resolver {
            revoked: AtomicBool::new(false),
        });
        let credentials = &f.state.workflow_runtime.factory_credentials;
        assert_eq!(
            credentials.token(&run.run.id, "owner/repo").await.unwrap(),
            None,
            "desktop mode leaves account credential selection unchanged"
        );
        *f.state.github.token.write() = Some("ambient-must-not-be-used".into());
        let desktop = crate::github_pr_api::RepoApi::workflow(
            &f.state,
            path.to_str().unwrap(),
            crate::provider_gateway::contracts::Origin::interactive("test.factory_credentials"),
            &run.run.id,
        )
        .await
        .unwrap();
        assert_eq!(
            desktop.write_token().await.unwrap(),
            "ambient-must-not-be-used"
        );
        assert!(desktop.workflow_run.is_none());
        *credentials.resolver.write() = Some(resolver.clone());
        credentials
            .register(Registration {
                reference: reference.clone(),
                bearer: bearer.into(),
                request_id: run.run.request.request_id.clone(),
                project: path.to_string_lossy().into(),
                repository: "owner/repo".into(),
                expires_at_ms: super::super::store::now_ms() + 60000,
            })
            .unwrap();
        assert!(credentials.admit(None, &run.run.request).is_err());
        neutral_action(
            &f.state,
            path.to_str().unwrap(),
            NeutralAction::StartFactory {
                request: run.run.request.clone(),
                credential_reference: reference.clone(),
            },
            Some(super::super::NativeCaller::Agent("trusted".into())),
        )
        .unwrap();
        *f.state.github.token.write() = Some("ambient-must-not-be-used".into());
        let api = crate::github_pr_api::RepoApi::workflow(
            &f.state,
            path.to_str().unwrap(),
            crate::provider_gateway::contracts::Origin::interactive("test.factory_credentials"),
            &run.run.id,
        )
        .await
        .unwrap();
        assert_eq!(api.write_token().await.unwrap(), "factory-token-fixture");
        resolver.revoked.store(true, Ordering::Release);
        assert_eq!(api.write_token().await.unwrap_err(), "lease revoked");
        use crate::github_pr_api::PrApi;
        assert_eq!(
            api.graphql("mutation { fixture }", serde_json::json!({}))
                .await
                .unwrap_err(),
            "lease revoked",
            "a held API must re-resolve before a GraphQL mutation"
        );
        let waiting = f.dispatch(&run).await;
        let approved = f.approve(&waiting);
        let completed = f.dispatch(&approved).await;
        let observed = serde_json::to_string(&completed.effects).unwrap();
        assert!(observed.contains("lease revoked"), "{observed}");
        let connection = rusqlite::Connection::open(f.owner.store.database_path()).unwrap();
        let persisted: String = connection
            .query_row(
                "SELECT group_concat(event_json) FROM neutral_workflow_events",
                [],
                |row| row.get(0),
            )
            .unwrap();
        for forbidden in [reference.as_str(), bearer, "factory-token-fixture"] {
            assert!(
                !persisted.contains(forbidden),
                "credential material entered the ledger"
            );
        }
        let terminal = f.owner.store.neutral_execution(&run.run.id).unwrap();
        assert_ne!(
            terminal.status,
            super::super::neutral_execution::NeutralStatus::Running
        );
        assert!(terminal.effects.values().all(|effect| effect.settled()));
        assert!(
            credentials
                .admit(Some(&reference), &run.run.request)
                .is_err(),
            "a definite node refusal settles without retaining the registration"
        );
        let restarted = FactoryCredentials::default();
        *restarted.resolver.write() = Some(resolver);
        assert!(restarted.token(&run.run.id, "owner/repo").await.is_err());

        let trigger = super::super::neutral_trigger_fixture::fixture();
        let binding = trigger.enable(trigger.draft.clone(), 0);
        *trigger.owner.state.lock() = Arc::downgrade(&f.state);
        f.state.workflow_runtime.set_workflow_triggers(false);
        let count = || {
            let db = rusqlite::Connection::open(trigger.owner.store.database_path()).unwrap();
            db.query_row("SELECT count(*) FROM neutral_workflow_runs", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap()
        };
        let before = count();
        let event = super::super::neutral_trigger_fixture::event();
        let request = super::super::neutral_triggers::trigger_request(
            &trigger.workflows,
            &trigger.catalog,
            &trigger.handlers,
            "/project",
            &binding,
            &event,
        )
        .unwrap();
        let refusal = trigger
            .owner
            .start_trigger(
                &trigger.workflows,
                &trigger.catalog,
                &trigger.handlers,
                &request,
            )
            .unwrap_err();
        assert!(refusal.contains("--no-workflow-triggers"), "{refusal}");
        let admitted = trigger
            .owner
            .admit_trigger(
                &trigger.workflows,
                &trigger.catalog,
                &trigger.handlers,
                "/project",
                super::super::neutral_trigger_fixture::event(),
            )
            .unwrap();
        assert_eq!(
            admitted.len(),
            1,
            "the enabled binding retains its pending intent"
        );
        assert!(admitted.iter().all(|admission| admission.run_id.is_none()));
        assert!(
            admitted
                .iter()
                .all(|admission| admission.disposition == "pending")
        );
        assert_eq!(
            count(),
            before,
            "enabled binding must not start a worker-local run"
        );
    }
}

#[cfg(all(test, unix, not(feature = "desktop")))]
#[path = "factory_connection_env_tests.rs"]
mod connection_env_tests;
