//! The child receives values only in its environment, never argv or a PTY.
use super::*;
use crate::AppState;
use std::sync::Arc;
use tokio::io::AsyncReadExt;

#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(deny_unknown_fields)]
struct Request {
    fields: Vec<Field>,
    reason: String,
}
#[derive(Deserialize, schemars::JsonSchema)]
#[schemars(inline)]
#[serde(deny_unknown_fields)]
struct Run {
    names: Vec<String>,
    argv: Vec<String>,
    cwd: String,
    reason: Option<String>,
}

#[derive(schemars::JsonSchema)]
#[schemars(tag = "action", rename_all = "snake_case")]
enum SecretAction {
    Request(Request),
    Run(Run),
    Remove { names: Vec<String> },
    Put(task::Put),
    List,
}

pub(super) fn input_requirements(schema: &serde_json::Value) -> String {
    crate::mcp_http::mcp_input_contract::action_schema_requirements::<SecretAction>(schema)
}

pub(super) fn input_schema() -> serde_json::Value {
    let mut schema = crate::mcp_http::mcp_input_contract::flat_action_schema::<SecretAction>(
        false,
        serde_json::json!({}),
        true,
    );
    // The existing validator checks flat field shapes; decode owns per-action errors.
    schema.as_object_mut().unwrap().remove("allOf");
    schema["properties"]["fields"]["items"]["properties"]["display"]["type"] =
        serde_json::json!("string");
    schema
}

impl SecretAction {
    fn decode(args: &serde_json::Value) -> Result<Self, String> {
        let selector = args["action"].as_str();
        if selector == Some("remove") {
            // Legacy remove only consumes names, even if other known fields are present.
            return Vec::<String>::deserialize(&args["names"])
                .map(|names| Self::Remove { names })
                .map_err(|_| "Invalid secret names".into());
        }
        let mut payload = args.clone();
        if let Some(fields) = payload.as_object_mut() {
            fields.remove("action");
        }
        match selector {
            Some("put") => serde_json::from_value(payload).map(Self::Put).map_err(|error| {
                invalid_schema("task secret schema", "put takes names, values, scope and ttl", &error)
            }),
            Some("request") => serde_json::from_value(payload).map(Self::Request).map_err(|error| {
                invalid_schema(
                    "secret request schema",
                    "request takes fields and reason; each field has name, kind and an optional display",
                    &error,
                )
            }),
            Some("run") => serde_json::from_value(payload).map(Self::Run).map_err(|error| invalid_run(&error)),
            Some("list") if payload.as_object().is_some_and(serde_json::Map::is_empty) => Ok(Self::List),
            Some("list") => Err("Invalid secret list: list takes no other field".into()),
            _ => Err("Secret actions: list, request, run, remove, put".into()),
        }
    }
}

/// Names the field serde refused. Only a field name from serde's
/// missing/unknown-field errors is echoed, never a value.
fn refused_field(error: &serde_json::Error) -> String {
    let message = error.to_string();
    ["missing field `", "unknown field `"]
        .iter()
        .find_map(|prefix| message.strip_prefix(prefix))
        .and_then(|rest| rest.split('`').next())
        .map(|f| format!(" (field `{f}`)"))
        .unwrap_or_default()
}

fn invalid_schema(what: &str, accepted: &str, error: &serde_json::Error) -> String {
    format!("Invalid {what}{}: {accepted}", refused_field(error))
}

fn invalid_run(error: &serde_json::Error) -> String {
    invalid_schema(
        "secret command",
        "run takes names, argv, cwd and an optional reason; \
         e.g. argv [\"curl\", \"--variable\", \"%API_TOKEN\", \"--expand-header\", \
         \"Authorization: token {{API_TOKEN}}\", \"https://host/api\"] with names [\"API_TOKEN\"]",
        error,
    )
}

/// TTL revokes new injection only; masks survive until session teardown.
fn schedule_expiry(
    state: &Arc<AppState>,
    scope: String,
    (status, generation, deadline): task::PutOutcome,
) -> serde_json::Value {
    let state = Arc::downgrade(state);
    tokio::spawn(async move {
        tokio::time::sleep_until(deadline).await;
        if let Some(state) = state.upgrade() {
            state.secrets.expire_scope(&scope, generation);
        }
    });
    serde_json::json!(status)
}

/// `local` is false for a request from another machine: it can use no saved key.
pub(crate) async fn handle_secret(
    state: &Arc<AppState>,
    args: &serde_json::Value,
    mcp_session_id: Option<&str>,
    local: bool,
) -> serde_json::Value {
    tracing::info!(source = "secrets", "Secret tool dispatched");
    let result = match SecretAction::decode(args) {
        Ok(SecretAction::List) => Ok(blocking(vault::list)),
        Ok(SecretAction::Put(put)) => {
            let scope = put.scope.clone();
            state
                .secrets
                .put(put)
                .map(|outcome| schedule_expiry(state, scope, outcome))
        }
        Ok(SecretAction::Request(request)) => match Form::request(request.fields, request.reason) {
            Ok(form) => forms::ask(state, form).await.and_then(|status| {
                serde_json::to_value(status).map_err(|_| "Could not encode secret status".into())
            }),
            Err(error) => Err(error),
        },
        Ok(SecretAction::Run(run)) => execute(state, run, mcp_session_id, local).await,
        Ok(SecretAction::Remove { names }) => {
            state.secrets.remove(&names);
            Ok(serde_json::json!({"names": names, "status": "removed"}))
        }
        Err(error) => Err(error),
    };
    match &result {
        Ok(_) => tracing::info!(source = "secrets", "Secret tool completed"),
        Err(error) => tracing::warn!(source = "secrets", %error, "Secret tool failed"),
    }
    result.unwrap_or_else(|error| serde_json::json!({"error": error}))
}

async fn execute(
    state: &Arc<AppState>,
    run: Run,
    mcp_session_id: Option<&str>,
    local: bool,
) -> Result<serde_json::Value, String> {
    policy::validate_argv(&run.argv)?;
    if run.names.is_empty() || run.names.len() > 16 || run.names.iter().any(|n| !valid_name(n)) {
        return Err("Invalid secret names".into());
    }
    let cwd = tuic_ipc::paths::canonicalize_verbatim(&run.cwd)
        .map_err(|_| "Invalid working directory")?;
    if !cwd.is_dir() {
        return Err("Working directory is not a directory".into());
    }
    // The store is read only for a name that no form filled in this process.
    let saved = state.secrets.not_held(&run.names);
    if !local && !saved.is_empty() {
        return Ok(serde_json::json!({"names": run.names, "status": "local_only"}));
    }
    let mut keys = match blocking(|| vault::named(&saved)) {
        Ok(keys) => keys,
        Err(refusal) => return Ok(refusal.reply(&run.names)),
    };
    let program = resolve_program(&run.argv[0])?;
    let mut resolved_argv = run.argv.clone();
    resolved_argv[0] = program.to_string_lossy().into_owned();
    policy::validate_argv(&resolved_argv)?;
    let directory = cwd.to_string_lossy().into_owned();
    let held: Vec<String> = run
        .names
        .iter()
        .filter(|name| !saved.contains(name))
        .cloned()
        .collect();
    // Saving a key approved its use. A form value needs consent for the whole
    // command, also when the command uses saved keys too.
    // An approval grants precisely this argv. Fixed absolute executable paths
    // prevent a later PATH change from silently selecting a different program.
    let allowed = held.is_empty()
        || state
            .secrets
            .allowed(&resolved_argv, &run.names, &directory);
    if !allowed {
        let fields = run
            .names
            .iter()
            .map(|name| Field {
                name: name.clone(),
                kind: FieldKind::Password,
                display: None,
            })
            .collect();
        let mut form = Form::request(fields, run.reason.clone().unwrap_or_default())?;
        form.argv = Some(resolved_argv.clone());
        form.cwd = Some(directory.clone());
        let status = forms::ask(state, form).await?;
        if status.status != "approved" {
            return Ok(serde_json::json!({"names": run.names, "status": "declined"}));
        }
        // The answer can take minutes; a key deleted meanwhile counts.
        keys = match blocking(|| vault::named(&saved)) {
            Ok(keys) => keys,
            Err(refusal) => return Ok(refusal.reply(&run.names)),
        };
    }
    let Ok(mut environment) = state.secrets.environment(&held) else {
        return Ok(serde_json::json!({"names": run.names, "status": "missing"}));
    };
    let provider = provider_op::OpProvider(provider_op::CommandOpRunner::new(
        "op",
        &[],
        tuic_ipc::SECRET_PROVIDER_TIMEOUT,
    ));
    let resolved = blocking(|| {
        keys.iter()
            .map(|(name, entry)| Ok((name.clone(), entry.source.resolve(&provider)?)))
            .collect::<Result<Vec<_>, provider::ProviderError>>()
    });
    let resolved = match resolved {
        Ok(resolved) => resolved,
        Err(error) => {
            return Ok(serde_json::json!({
                "names": run.names,
                "status": "key_unavailable",
                "hint": error.to_string(),
            }));
        }
    };
    environment.extend(resolved.into_iter().map(|(name, value)| {
        let value = FormValue {
            value,
            kind: FieldKind::Password,
        };
        (name, value)
    }));
    if !keys.is_empty() {
        let session = crate::mcp_http::mcp_transport_ancillary::resolve_mcp_origin_session(
            state,
            mcp_session_id,
        );
        let path = state.data_dir.join(crate::db::TUIC_DB);
        let needles = needles(&environment);
        blocking(|| {
            vault_uses::record(
                &path,
                keys.keys(),
                session.as_deref(),
                &resolved_argv,
                &directory,
                &needles,
            )
        })
        .map_err(|error| {
            tracing::warn!(source = "secrets", %error, "Register of key uses was not written");
            "The register of key uses cannot be written; the command did not start"
        })?;
    }
    run_child(&resolved_argv, &cwd, &environment).await
}

fn needles(environment: &BTreeMap<String, FormValue>) -> Vec<Zeroizing<String>> {
    environment
        .values()
        .flat_map(FormValue::mask_representations)
        .collect()
}

fn resolve_program(program: &str) -> Result<std::path::PathBuf, String> {
    let path = std::path::Path::new(program);
    if path.is_absolute() {
        return tuic_ipc::paths::canonicalize_verbatim(path)
            .map_err(|_| "Program was not found".into());
    }
    if program.contains(['/', '\\']) {
        return Err("Program must be an absolute path or executable name".into());
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return Err("PATH is unavailable; use an absolute program path".into());
    };
    for dir in std::env::split_paths(&paths).filter(|p| p.is_absolute()) {
        #[cfg(windows)]
        let candidates = [dir.join(program), dir.join(format!("{program}.exe"))];
        #[cfg(not(windows))]
        let candidates = [dir.join(program)];
        for candidate in candidates {
            if candidate.is_file() {
                return tuic_ipc::paths::canonicalize_verbatim(candidate)
                    .map_err(|_| "Program was not found".into());
            }
        }
    }
    Err("Program was not found".into())
}

pub(super) async fn run_child(
    argv: &[String],
    cwd: &std::path::Path,
    environment: &BTreeMap<String, FormValue>,
) -> Result<serde_json::Value, String> {
    run_child_within(argv, cwd, environment, tuic_ipc::SECRET_CHILD_TIMEOUT).await
}

async fn run_child_within(
    argv: &[String],
    cwd: &std::path::Path,
    environment: &BTreeMap<String, FormValue>,
    timeout: std::time::Duration,
) -> Result<serde_json::Value, String> {
    use std::process::Stdio;
    let mut command = tuic_ipc::process::background_tokio_command(&argv[0]);
    command.env_clear();
    for name in [
        "PATH",
        "HOME",
        "USERPROFILE",
        "SystemRoot",
        "TMPDIR",
        "TMP",
        "TEMP",
        "LANG",
        "LC_ALL",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command
        .args(&argv[1..])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (name, value) in environment {
        command.env(name, value.as_str());
    }
    #[cfg(unix)]
    {
        // Detach from the host controlling terminal: /dev/tty must not bypass
        // the captured stdout/stderr path into a terminal ring or tcap stream.
        unsafe {
            command.pre_exec(|| {
                // SAFETY: setsid is async-signal-safe and uses no Rust locks or allocations.
                if libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    let mut child = command
        .spawn()
        .map_err(|_| "Secret command could not start")?;
    let pid = child.id();
    let stdout = child.stdout.take().ok_or("Missing child stdout")?;
    let stderr = child.stderr.take().ok_or("Missing child stderr")?;
    let capture = async {
        tokio::try_join!(read_capped(stdout), read_capped(stderr), async {
            child
                .wait()
                .await
                .map_err(|_| "Secret command wait failed".to_string())
        })
    };
    let captured = tokio::time::timeout(timeout, capture).await;
    let (stdout, stderr, status) = match captured {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => {
            kill_group(pid);
            let _ = child.kill().await;
            return Err(error);
        }
        Err(_) => {
            kill_group(pid);
            let _ = child.kill().await;
            return Err("Secret command timed out; output withheld".into());
        }
    };
    let needles = needles(environment);
    Ok(
        serde_json::json!({"status": "completed", "exit_code": status.code(), "stdout": mask::mask_bytes(&stdout, &needles), "stderr": mask::mask_bytes(&stderr, &needles)}),
    )
}

/// The child is its own session and group leader (setsid): signal the whole group so
/// descendants holding the capture pipes die with it (review #152).
fn kill_group(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid {
        // SAFETY: plain signal delivery to a process group id we created.
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

async fn read_capped(
    reader: impl tokio::io::AsyncRead + Unpin,
) -> Result<Zeroizing<Vec<u8>>, String> {
    const CAP: usize = 1024 * 1024;
    let mut bytes = Zeroizing::new(Vec::new());
    reader
        .take((CAP + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| "Secret output capture failed")?;
    if bytes.len() > CAP {
        return Err("Secret output limit exceeded; output withheld".into());
    }
    Ok(bytes)
}

#[cfg(all(test, unix))]
mod child_timeout_tests {
    use super::*;

    fn alive(pid: i32) -> bool {
        // SAFETY: signal 0 only probes for existence.
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// Catches (review #152): the timeout killing only the direct child, so a
    /// descendant it started keeps running with the injected secrets.
    #[tokio::test]
    async fn a_timed_out_command_takes_its_descendants_down_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let pid_file = dir.path().join("grandchild.pid");
        let script = format!("sleep 60 & echo $! > '{}'; wait", pid_file.display());
        let argv = vec!["/bin/sh".to_owned(), "-c".to_owned(), script];

        let outcome = run_child_within(
            &argv,
            dir.path(),
            &BTreeMap::new(),
            std::time::Duration::from_secs(2),
        )
        .await;
        assert!(outcome.unwrap_err().contains("timed out"));

        let grandchild: i32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut gone = false;
        for _ in 0..50 {
            if !alive(grandchild) {
                gone = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        if !gone {
            // SAFETY: clean up the leaked sleep so the test run leaves nothing behind.
            unsafe { libc::kill(grandchild, libc::SIGKILL) };
        }
        assert!(gone, "the descendant survived the timeout");
    }
}
