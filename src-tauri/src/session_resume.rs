//! Resume selection and profile-root verification shared by restoration and suspension.
use std::collections::HashMap;

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ResumeRequest {
    pub agent_type: String,
    pub cwd: Option<String>,
    pub tuic_session: Option<String>,
    pub agent_session_id: Option<String>,
    pub launch_command: Option<String>,
    /// The bridge variables that the PTY of a managed child will hold. `None` for a tab
    /// without a parent.
    #[serde(skip)]
    pub child_bridge_env: Option<Vec<&'static str>>,
    /// Another agent started it. Also true when the parent is only a placeholder or is not
    /// known, because the caller had no identity; such a child gets no bridge variables.
    #[serde(skip)]
    pub spawned_child: bool,
}

impl ResumeRequest {
    /// `parent` comes from `recorded_pty_parent`, never from the client.
    pub(crate) fn with_parent(mut self, state: &crate::AppState, parent: Option<String>) -> Self {
        self.spawned_child |= parent.is_some()
            || self
                .tuic_session
                .as_deref()
                .is_some_and(|identity| state.spawned_agents.contains(identity));
        let parent =
            parent.filter(|parent| !crate::mcp_http::mcp_transport::is_pending_parent(parent));
        self.child_bridge_env = parent.map(|_| {
            crate::agent_mcp::BRIDGE_ENV_VARS
                .into_iter()
                .filter(|name| match *name {
                    // `bind_pty_identity` sets these in every PTY.
                    "TUIC_SESSION" | "TUIC_CONFIG_DIR" => true,
                    "TUIC_SOCKET" if has_bound_socket(state) => true,
                    _ => std::env::var_os(name).is_some(),
                })
                .collect()
        });
        self
    }
}

#[cfg(unix)]
fn has_bound_socket(state: &crate::AppState) -> bool {
    !state.bound_socket_path.read().as_os_str().is_empty()
}

#[cfg(not(unix))]
fn has_bound_socket(_state: &crate::AppState) -> bool {
    false
}

/// The TUIC options that the spawn of an ego child adds, as shell words.
fn resumed_ego_child_args(
    binary: &str,
    args: Vec<String>,
    trust: bool,
    bridge_env: &[&str],
) -> Vec<String> {
    let dir = crate::config::config_dir().join("agent-hooks");
    let before = args.len();
    match crate::agent_hook_launch::managed_ego_launch_args(
        binary,
        args.clone(),
        trust,
        &dir,
        bridge_env,
    ) {
        Ok(mut result) => {
            // The options follow the `resume` verb. The other words are already shell words.
            let added = result.len() - before;
            for arg in result.iter_mut().skip(1).take(added) {
                *arg = crate::agent_session::quote_if_needed(arg);
            }
            result
        }
        Err(error) => {
            tracing::warn!(%error, "Cannot write the ego MCP server file: the resumed child gets no TUICommander MCP server");
            args
        }
    }
}

#[derive(serde::Serialize)]
pub(crate) struct ResumeResolution {
    pub cmd: Option<String>,
    pub verified: bool,
}

// Retain shell spelling (including escaped quotes) while finding argv boundaries.
fn tokens(command: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut quote = None;
    let mut chars = command.chars();
    while let Some(ch) = chars.next() {
        if !cfg!(windows) && ch == '\\' && quote != Some('\'') {
            current.push(ch);
            if let Some(next) = chars.next() {
                current.push(next);
            }
        } else if matches!(ch, '\'' | '"') && (quote.is_none() || quote == Some(ch)) {
            quote = if quote.is_some() { None } else { Some(ch) };
            current.push(ch);
        } else if ch.is_whitespace() && quote.is_none() {
            if !current.is_empty() {
                result.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}

fn unquote(value: &str) -> String {
    let mut result = String::new();
    let mut quote = None;
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if cfg!(windows) && ch == '"' && quote == Some('"') && chars.peek() == Some(&'"') {
            chars.next();
            result.push('"');
        } else if matches!(ch, '\'' | '"') && (quote.is_none() || quote == Some(ch)) {
            quote = if quote.is_some() { None } else { Some(ch) };
        } else if !cfg!(windows)
            && ch == '\\'
            && quote != Some('\'')
            && (quote.is_none()
                || chars
                    .peek()
                    .is_some_and(|next| matches!(next, '\\' | '"' | '$' | '`' | '\n')))
        {
            if let Some(next) = chars.next() {
                result.push(next);
            }
        } else if cfg!(windows) && ch == '^' {
            // prompt::shell_quote escapes cmd metacharacters with a caret.
            if let Some(next) = chars.next() {
                result.push(next);
            }
        } else {
            result.push(ch);
        }
    }
    result
}

/// Retained terminal commands contain shell words, while the launch builder
/// consumes argv. Both resume and terminal preparation use this boundary.
pub(crate) fn prepare_shell_launch_args(agent: &str, binary: &str, args: &[String]) -> Vec<String> {
    // Named launches pass through the shell shim, which owns hook injection.
    // Keep its instance-local settings path out of shell input and history.
    if cfg!(unix) && agent == "claude" && binary == "claude" {
        return args.to_vec();
    }
    if agent == "claude" {
        let argv = args.iter().map(|arg| unquote(arg)).collect::<Vec<_>>();
        let prepared = crate::agent_hook_launch::build_agent_launch_args(agent, binary, &argv);
        // Claude augmentation only appends settings. Preserve the caller's shell
        // words (including variable expansion); quote only the injected argv.
        let mut result = args.to_vec();
        result.extend(
            prepared[args.len()..]
                .iter()
                .map(|arg| crate::prompt::shell_quote(arg)),
        );
        result
    } else {
        crate::agent_hook_launch::build_agent_launch_args(agent, binary, args)
    }
}

pub(crate) fn resolve(request: &ResumeRequest) -> ResumeResolution {
    let agent = request.agent_type.as_str();
    let config = crate::config::load_agents_config();
    let run = config.agents.get(agent).and_then(|settings| {
        settings
            .run_configs
            .iter()
            .find(|run| run.is_default)
            .or(settings.run_configs.first())
    });
    let launch = request.launch_command.as_deref().map(tokens);
    // Nobody can tell which configuration started a child without a saved command, and
    // another one can skip permission questions. It gets the plain program (#3919-41bf).
    let unknown_child = launch.is_none() && request.spawned_child;
    let run = run.filter(|_| !unknown_child);
    if launch.is_none() {
        tracing::info!(
            agent,
            tuic_session = request.tuic_session.as_deref(),
            run_config = run.map(|run| run.name.as_str()),
            "No saved launch command: the resume uses this run configuration, or the plain program"
        );
    }
    let mut argv = launch.clone().unwrap_or_else(|| {
        run.map(|run| {
            let mut argv = tokens(&run.command);
            argv.extend(run.args.clone());
            argv
        })
        .unwrap_or_else(|| {
            vec![if agent == "cursor" {
                "cursor-agent".into()
            } else {
                agent.to_owned()
            }]
        })
    });
    let prefix = argv
        .iter()
        .take_while(|token| {
            token.split_once('=').is_some_and(|(key, _)| {
                !key.is_empty()
                    && key.chars().enumerate().all(|(i, ch)| {
                        ch == '_' || ch.is_ascii_alphabetic() || (i > 0 && ch.is_ascii_digit())
                    })
            })
        })
        .count();
    // A command that TUIC saved at launch names the configuration that started the agent.
    let started_by = argv[..prefix].iter().find_map(|token| {
        let (key, value) = token.split_once('=')?;
        (key == crate::agent_session::RUN_CONFIG_VAR).then(|| unquote(value))
    });
    let env_source = match &started_by {
        None => run,
        Some(name) => {
            let named = config
                .agents
                .get(agent)
                .and_then(|settings| settings.run_configs.iter().find(|run| run.name == *name))
                .or_else(|| config.named_run_config(name).map(|(_, run)| run));
            if named.is_none() && !name.is_empty() {
                tracing::warn!(
                    agent,
                    run_config = name.as_str(),
                    "The run configuration of a resumed agent is gone: it starts without its environment"
                );
            }
            named
        }
    };
    let mut env: HashMap<String, String> =
        env_source.map(|run| run.env.clone()).unwrap_or_default();
    for token in &argv[..prefix] {
        if let Some((key, value)) = token.split_once('=') {
            env.insert(key.into(), unquote(value));
        }
    }
    if launch.is_some() && prefix == 0 {
        env = config
            .agents
            .get(agent)
            .and_then(|settings| {
                settings.run_configs.iter().find(|run| {
                    [vec![run.command.clone()], run.args.clone()]
                        .concat()
                        .join(" ")
                        == request.launch_command.as_deref().unwrap_or_default()
                })
            })
            .map(|run| run.env.clone())
            .unwrap_or_default();
    }
    let discovery = matches!(agent, "claude" | "agy" | "codex" | "grok" | "ego" | "goose");
    let id = request.agent_session_id.as_deref().or_else(|| {
        (agent == "goose")
            .then_some(request.tuic_session.as_deref())
            .flatten()
    });
    let mut verified = false;
    if discovery && let (Some(id), Some(cwd)) = (id, request.cwd.as_deref()) {
        if !crate::agent_session::verify_agent_session(
            agent.into(),
            id.into(),
            cwd.into(),
            None,
            env.clone(),
        ) {
            return ResumeResolution {
                cmd: None,
                verified: false,
            };
        }
        verified = true;
    }
    let flags = match (agent, id) {
        ("claude", Some(id)) | ("grok", Some(id)) => {
            vec!["--resume".into(), crate::prompt::shell_quote(id)]
        }
        ("agy", Some(id)) => vec!["--conversation".into(), crate::prompt::shell_quote(id)],
        ("codex", Some(id)) | ("ego", Some(id)) => {
            vec!["resume".into(), crate::prompt::shell_quote(id)]
        }
        ("goose", Some(id)) => vec![
            "session".into(),
            "--resume".into(),
            "--name".into(),
            crate::prompt::shell_quote(id),
        ],
        // The newest conversation of the folder can belong to another tab, so the user
        // picks: Claude, Codex and ego open their list. Grok and agy have no command for
        // a list of the folder and start without a conversation. TUIC never knows the
        // conversation of Cursor, pi, OpenCode or Amp: these continue their latest one.
        ("claude", _) => vec!["--resume".into()],
        ("codex" | "ego" | "cursor", _) => vec!["resume".into()],
        ("grok" | "agy", _) => vec![],
        ("pi", _) => vec!["--continue".into()],
        ("goose", _) => vec!["session".into(), "--resume".into()],
        ("opencode", _) => vec!["-c".into()],
        ("amp", _) => vec!["threads".into(), "continue".into()],
        _ => {
            return ResumeResolution {
                cmd: None,
                verified: false,
            };
        }
    };
    if argv.len() <= prefix {
        return ResumeResolution {
            cmd: None,
            verified: false,
        };
    }
    if argv
        .last()
        .is_some_and(|arg| unquote(arg).starts_with("<untrusted-content source=\"work item\">"))
    {
        argv.pop();
        if argv.last().is_some_and(|arg| arg == "--") {
            argv.pop();
        }
    }
    // Discovery no longer saves the task of a managed child in its launch command, but
    // tabs and records from older versions reach this point with it.
    argv.retain(|arg| !unquote(arg).starts_with(crate::launch_service::spawn::MANAGED_BRIEF_OPEN));
    // Discovery rebuilds launch commands without old session selectors or task briefs.
    let mut args = flags;
    args.extend(argv.iter().skip(prefix + 1).cloned());
    // OpenCode 2.5.1 rejects `opencode -c mini`: the subcommand stays first.
    if agent == "opencode"
        && args.get(1).map(String::as_str) == Some(crate::agent_hook_launch::OPENCODE_MINI_COMMAND)
    {
        args.swap(0, 1);
    }
    let binary = unquote(&argv[prefix]);
    // Older builds saved the console helper and its handle instead of the agent.
    #[cfg(windows)]
    if crate::pty::windows_console_host(&binary) {
        return ResumeResolution {
            cmd: None,
            verified: false,
        };
    }
    let args = match &request.child_bridge_env {
        Some(bridge_env) if agent == "ego" => {
            // Security decision (Boss, 2026-12-28, #3822-d1e1): trust covers only the known
            // conversation of the child, in the folder where it already ran.
            let trust = config
                .agents
                .get(agent)
                .and_then(|settings| settings.skip_trust_dialog)
                .unwrap_or(true)
                && request
                    .agent_session_id
                    .as_deref()
                    .zip(request.cwd.as_deref())
                    .is_some_and(|(id, cwd)| {
                        crate::agent_session::ego_session_ran_in(id, cwd, &env)
                    });
            resumed_ego_child_args(&binary, args, trust, bridge_env)
        }
        _ => args,
    };
    let args = prepare_shell_launch_args(agent, &binary, &args);
    let mut command: Vec<String> = env
        .iter()
        .map(|(key, value)| format!("{key}={}", crate::prompt::shell_quote(value)))
        .collect();
    command.sort();
    command.push(argv[prefix].clone());
    command.extend(args);
    ResumeResolution {
        cmd: Some(command.join(" ")),
        verified,
    }
}

/// Adapt a resume command to the Windows shell that receives it. PowerShell parses a quoted
/// executable as a string unless invoked with `&`. Neither PowerShell nor cmd accepts
/// `KEY=value` before a program, so such a command runs in a child PowerShell.
#[cfg(any(windows, test))]
pub(crate) fn for_shell(shell: &str, command: String) -> String {
    let parts = crate::windows_launch::split_shell_command(shell);
    let program = parts[0]
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let powershell = matches!(
        program.as_str(),
        "powershell.exe" | "powershell" | "pwsh.exe" | "pwsh"
    );
    if powershell || matches!(program.as_str(), "cmd.exe" | "cmd") {
        let (env, launch) = shell_launch(&command);
        if !env.is_empty() {
            return scoped_powershell_launch(env, &launch);
        }
    }
    if powershell && command.starts_with(['\'', '"']) {
        format!("& {command}")
    } else {
        command
    }
}

/// One line for cmd and PowerShell, in the same envelope as `scopedLaunchCommand` in
/// `src/utils/agentLaunchCommand.ts`: the encoding keeps the values out of the parser of the
/// tab's shell, and the variables end with the child instead of staying in the tab. Windows
/// PowerShell resolves a program without a path, under its own execution policy.
#[cfg(any(windows, test))]
fn scoped_powershell_launch(env: HashMap<String, String>, launch: &str) -> String {
    use base64::Engine;
    // PowerShell also closes a single-quoted string at a typographic quote.
    let quote = |value: &str| {
        let mut out = String::from("'");
        for ch in value.chars() {
            if matches!(ch, '\'' | '\u{2018}'..='\u{201b}') {
                out.push(ch);
            }
            out.push(ch);
        }
        out.push('\'');
        out
    };
    let mut script: Vec<String> = env
        .iter()
        .map(|(key, value)| format!("$env:{key} = {}", quote(value)))
        .collect();
    script.sort();
    let argv: Vec<String> = tokens(launch)
        .iter()
        .map(|word| quote(&unquote(word)))
        .collect();
    script.push(format!("& {}", argv.join(" ")));
    let bytes: Vec<u8> = script
        .join("; ")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    format!(
        "powershell.exe -NoProfile -EncodedCommand {}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    )
}

/// Apply environment prefixes as process environment on every host shell.
pub(crate) fn shell_launch(command: &str) -> (HashMap<String, String>, String) {
    let argv = tokens(command);
    let mut env = HashMap::new();
    let mut cut = 0;
    for token in &argv {
        let Some((key, value)) = token.split_once('=') else {
            break;
        };
        if key.is_empty()
            || !key.chars().enumerate().all(|(i, ch)| {
                ch == '_' || ch.is_ascii_alphabetic() || (i > 0 && ch.is_ascii_digit())
            })
        {
            break;
        }
        env.insert(key.into(), unquote(value));
        cut += 1;
    }
    (env, argv[cut..].join(" "))
}

#[cfg(test)]
#[path = "session_resume_tests.rs"]
mod tests;
