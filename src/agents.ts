/** Supported agent types */
export type AgentType =
	| "claude"
	| "agy"
	| "opencode"
	| "codex"
	| "amp"
	| "cursor"
	| "goose"
	| "grok"
	| "droid"
	| "pi"
	| "ego"
	| "git"
	| "api";

/** Runtime array for validating backend strings against AgentType */
export const AGENT_TYPES: readonly AgentType[] = [
	"claude",
	"agy",
	"opencode",
	"codex",
	"amp",
	"cursor",
	"goose",
	"grok",
	"droid",
	"pi",
	"ego",
	"git",
	"api",
] as const;

/** Session discovery config for agents that persist sessions as local files */
export interface SessionDiscoveryConfig {
	/** Build a resume command for a discovered session ID */
	resumeWithId: (id: string) => string;
}

/** Agent configuration */
export interface AgentConfig {
	type: AgentType;
	name: string;
	binary: string;
	description: string;
	/** The CLI starts an interactive session seeded with a trailing positional prompt (`<cli> -- "<prompt>"`): its --help lists the prompt and it honours `--` as the end of options. */
	interactivePromptArg?: true;
	resumeCommand: string | null;
	/** Mobile Ctrl+Enter: native modified key, or a verified non-submitting newline fallback. */
	ctrlEnterSequence: string;
	/**
	 * Session file discovery config. When set, TUICommander will scan the agent's
	 * session storage directory to find the session ID for manually-launched agents.
	 * Null for agents with no local session storage (cloud-only, single-file, SQLite, etc.).
	 */
	sessionDiscovery: SessionDiscoveryConfig | null;
	spawnArgs: (prompt: string, options?: AgentSpawnOptions) => string[];
	outputFormat: "text" | "jsonl" | "markdown";
	/** Default headless command template. Used when user hasn't configured a custom one. */
	defaultHeadlessTemplate?: string;
	detectPatterns: {
		rateLimit: RegExp[];
		completion: RegExp[];
		error: RegExp[];
		prompt: RegExp[];
	};
}

/** Options for spawning an agent */
export interface AgentSpawnOptions {
	model?: string;
	printMode?: boolean;
	outputFormat?: string;
	cwd?: string;
}

/** Agent definitions */
export const AGENTS: Record<AgentType, AgentConfig> = {
	claude: {
		type: "claude",
		name: "Claude Code",
		binary: "claude",
		description: "Anthropic's Claude Code CLI",
		interactivePromptArg: true,
		defaultHeadlessTemplate:
			'claude --bare --print --output-format text --no-session-persistence --system-prompt "Output only the raw requested text. No explanations, no markdown fences, no commentary." -p "{prompt}"',
		resumeCommand: "claude --continue",
		ctrlEnterSequence: "\x1b[13;5u",
		sessionDiscovery: { resumeWithId: (id) => `claude --resume ${id}` },
		spawnArgs: (prompt, options = {}) => {
			const args: string[] = [];
			if (options.printMode) args.push("--print");
			if (options.outputFormat) args.push("--output-format", options.outputFormat);
			if (options.model) args.push("--model", options.model);
			args.push(prompt);
			return args;
		},
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /too many requests/i, /overloaded/i],
			completion: [/Done \(\d+ tool uses?/i, /completed successfully/i],
			error: [/error:/i, /failed:/i, /exception:/i],
			prompt: [/^\s*\d+[.)]\s+.+$/gm, /\[y\/n\]/i, /select an option/i],
		},
	},
	agy: {
		type: "agy",
		name: "Antigravity CLI",
		binary: "agy",
		description: "Google's Antigravity CLI (agy)",
		interactivePromptArg: true,
		defaultHeadlessTemplate: 'agy -p "{prompt}"',
		resumeCommand: "agy --continue",
		ctrlEnterSequence: "\x1b[13;5u",
		sessionDiscovery: { resumeWithId: (id) => `agy --conversation ${id}` },
		spawnArgs: (prompt, options = {}) => {
			const args: string[] = [];
			if (options.model) args.push("--model", options.model);
			args.push("-i", prompt);
			return args;
		},
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /quota exceeded/i, /RESOURCE_EXHAUSTED/i],
			completion: [/task completed/i, /done/i],
			error: [/error:/i, /failed:/i],
			prompt: [/^\s*\d+[.)]\s+.+$/gm],
		},
	},
	opencode: {
		type: "opencode",
		name: "OpenCode",
		binary: "opencode",
		description: "OpenAI-based coding assistant",
		defaultHeadlessTemplate: 'opencode "{prompt}"',
		resumeCommand: "opencode -c",
		ctrlEnterSequence: "\x1b[13;5u",
		sessionDiscovery: null, // sessions stored in SQLite DB — not yet supported
		spawnArgs: (prompt, options = {}) => {
			const args: string[] = [];
			if (options.model) args.push("--model", options.model);
			args.push(prompt);
			return args;
		},
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /too many requests/i],
			completion: [/completed/i],
			error: [/error:/i, /failed:/i],
			prompt: [/^\s*\d+[.)]\s+.+$/gm],
		},
	},
	codex: {
		type: "codex",
		name: "Codex CLI",
		binary: "codex",
		description: "OpenAI Codex CLI",
		interactivePromptArg: true,
		defaultHeadlessTemplate: 'codex "{prompt}"',
		resumeCommand: "codex resume --last",
		ctrlEnterSequence: "\n",
		sessionDiscovery: { resumeWithId: (id) => `codex resume ${id}` },
		spawnArgs: (prompt, options = {}) => {
			const args: string[] = [];
			if (options.model) args.push("--model", options.model);
			args.push(prompt);
			return args;
		},
		outputFormat: "jsonl",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /too many requests/i],
			completion: [/completed/i],
			error: [/error:/i, /failed:/i],
			prompt: [/^\s*\d+[.)]\s+.+$/gm],
		},
	},
	amp: {
		type: "amp",
		name: "Amp",
		binary: "amp",
		description: "Sourcegraph's AI coding agent",
		defaultHeadlessTemplate: 'amp "{prompt}"',
		resumeCommand: "amp threads continue",
		ctrlEnterSequence: "\n",
		sessionDiscovery: null, // cloud-only, no local session files
		spawnArgs: (prompt) => {
			return [prompt];
		},
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /too many requests/i, /overloaded/i],
			completion: [],
			error: [/error:/i, /failed:/i],
			prompt: [/Allow this command\?/i, /\[y\/n\/!\]/i, /\[y\/n\]/i],
		},
	},
	cursor: {
		type: "cursor",
		name: "Cursor Agent",
		binary: "cursor-agent",
		description: "Cursor's standalone coding agent CLI",
		defaultHeadlessTemplate: 'cursor-agent "{prompt}"',
		resumeCommand: "cursor-agent resume",
		ctrlEnterSequence: "\n",
		sessionDiscovery: null, // closed-source, storage path undocumented
		spawnArgs: (prompt) => {
			return [prompt];
		},
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/User Provided API Key Rate Limit Exceeded/i, /RateLimitError/, /429/],
			completion: [],
			error: [/error:/i, /failed:/i],
			prompt: [/\(Y\)es\/\(N\)o/],
		},
	},
	goose: {
		type: "goose",
		name: "Goose",
		binary: "goose",
		description: "Block's open-source AI coding agent",
		defaultHeadlessTemplate: 'goose run "{prompt}"',
		resumeCommand: "goose session --resume",
		ctrlEnterSequence: "\n",
		sessionDiscovery: { resumeWithId: (id) => `goose session --resume --name ${id}` },
		spawnArgs: (prompt, options = {}) => {
			// goose 1.49: `session` takes no positional prompt; `run -s -t` runs it, then stays interactive.
			const args: string[] = ["run", "-s"];
			if (options.model) args.push("--model", options.model);
			args.push("-t", prompt);
			return args;
		},
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /too many requests/i],
			completion: [],
			error: [/error:/i, /failed:/i],
			prompt: [/\[y\/n\]/i],
		},
	},
	grok: {
		type: "grok",
		name: "Grok",
		binary: "grok",
		description: "xAI's Grok coding CLI (Grok Build)",
		interactivePromptArg: true,
		defaultHeadlessTemplate: 'grok --single "{prompt}"',
		resumeCommand: "grok --continue",
		ctrlEnterSequence: "\n",
		sessionDiscovery: { resumeWithId: (id) => `grok --resume ${id}` },
		spawnArgs: (prompt, options = {}) => {
			const args: string[] = [];
			if (options.model) args.push("--model", options.model);
			args.push(prompt);
			return args;
		},
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /too many requests/i, /overloaded/i],
			completion: [],
			error: [/error:/i, /failed:/i],
			prompt: [/\[y\/n\]/i],
		},
	},
	droid: {
		type: "droid",
		name: "Droid",
		binary: "droid",
		description: "Factory's agent-native software development CLI",
		defaultHeadlessTemplate: 'droid "{prompt}"',
		resumeCommand: null,
		ctrlEnterSequence: "\x1b[13;5u",
		sessionDiscovery: null,
		spawnArgs: (prompt) => {
			return [prompt];
		},
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /too many requests/i],
			completion: [],
			error: [/error:/i, /failed:/i],
			prompt: [/\[y\/n\]/i],
		},
	},
	pi: {
		type: "pi",
		name: "pi",
		binary: "pi",
		description: "Earendil's pi coding agent",
		defaultHeadlessTemplate: 'pi --print "{prompt}"',
		resumeCommand: "pi --continue",
		ctrlEnterSequence: "\n",
		// Sessions live in ~/.pi/agent/sessions/<encoded-cwd>/ as `<ts>_<uuid7>.jsonl`, but
		// `--continue` already resumes the newest session for the cwd, which is what resume
		// needs. Disk discovery stays unwired until something requires a specific session id.
		sessionDiscovery: null,
		spawnArgs: (prompt, options = {}) => {
			const args: string[] = [];
			if (options.printMode) args.push("--print");
			if (options.model) args.push("--model", options.model);
			args.push(prompt);
			return args;
		},
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /too many requests/i, /overloaded/i],
			completion: [],
			error: [/error:/i, /failed:/i],
			prompt: [/\[y\/n\]/i],
		},
	},
	ego: {
		type: "ego",
		name: "ego",
		binary: "ego",
		// The terminal CLI only. The AI Chat ego runs over ACP and is not an AgentType.
		description: "ego coding agent (terminal CLI)",
		defaultHeadlessTemplate: 'ego run "{prompt}"',
		// `ego resume` with no id continues the latest session of this workspace.
		resumeCommand: "ego resume",
		ctrlEnterSequence: "\x1b[13;5u",
		sessionDiscovery: { resumeWithId: (id) => `ego resume ${id}` },
		spawnArgs: (prompt) => [prompt],
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [/rate.?limit/i, /429/, /too many requests/i],
			completion: [],
			error: [/error:/i, /failed:/i],
			prompt: [],
		},
	},
	git: {
		type: "git",
		name: "Git",
		binary: "git",
		description: "Background git operations (pull, push, fetch, stash)",
		resumeCommand: null,
		ctrlEnterSequence: "\x1b[13;5u",
		sessionDiscovery: null,
		spawnArgs: () => [],
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [],
			completion: [],
			error: [/error:/i, /failed:/i, /fatal:/i],
			prompt: [],
		},
	},
	api: {
		type: "api",
		name: "External API",
		binary: "",
		description: "Direct LLM API calls (no agent CLI needed)",
		defaultHeadlessTemplate: "",
		resumeCommand: null,
		ctrlEnterSequence: "\x1b[13;5u",
		sessionDiscovery: null,
		spawnArgs: () => [],
		outputFormat: "text",
		detectPatterns: {
			rateLimit: [],
			completion: [],
			error: [],
			prompt: [],
		},
	},
};

/** Run configuration for an agent (matches Rust AgentRunConfig) */
export interface AgentRunConfig {
	name: string;
	command: string;
	args: string[];
	model?: string;
	when_to_use?: string;
	env: Record<string, string>;
	is_default: boolean;
}

/** Per-agent settings (matches Rust AgentSettings) */
export type EgoPermissionMode = "plan" | "default" | "edits" | "auto" | "yolo";
export type EgoSandbox = "ro" | "workspace";

export interface AgentSettingsConfig {
	/** Persisted migration marker; removing bypass from args must remain effective. */
	codex_bypass_migrated?: boolean;
	run_configs: AgentRunConfig[];
	/** Minutes before an idle managed child closes; zero disables it. */
	idle_close_minutes?: number;
	auto_retry_on_error?: boolean;
	headless_template?: string;
	/** Environment feature flags — key→value pairs injected into every spawn of this agent */
	env_flags?: Record<string, string>;
	/** Per-agent override: show intent as tab title. Undefined = use agent-aware default. */
	intent_tab_title?: boolean;
	/** Per-agent override: show suggested follow-ups. Undefined = use global default. */
	suggest_followups?: boolean;
	/**
	 * Opt-in: drive busy/idle/awaiting from the agent's native hooks instead of
	 * output heuristics. Enabling installs hooks into the agent's settings file;
	 * disabling removes only TUIC's entries. Undefined/false = heuristics (default).
	 */
	hook_instrumentation?: boolean;
	/** Launch-scoped native status signals. Undefined means enabled. */
	native_status_signals?: boolean;
	/** Prevent alternate screen when a verified agent control exists. Undefined means enabled. */
	prevent_alt_screen?: boolean;
	/** Accept the startup trust picker for managed MCP spawns. Undefined means enabled. */
	skip_trust_dialog?: boolean;
	ego_mode?: EgoPermissionMode;
	ego_sandbox?: EgoSandbox;
	/** User additions appended after generated modules and global additions. */
	launch_instructions?: string;
	launch_modules?: Record<string, boolean>;
	launch_instructions_disabled?: boolean;
}

/** Install state of an agent's TUIC hooks (mirrors Rust `InstallState::as_str`). */
export type AgentHookState = "installed" | "outdated" | "reviewRequired" | "notInstalled" | "unsupported";

/** Full agents config (matches Rust AgentsConfig) */
export interface AgentsConfig {
	launch_additions_migrated?: boolean;
	hibernate_idle_minutes?: number;
	abandoned_shell_hours?: number;
	hibernate_scope?: "background_only" | "always";
	agents: Record<string, AgentSettingsConfig>;
	/** Which agent CLI to use for headless prompt execution when no agent is in the active terminal */
	headless_agent?: HeadlessAgentChoice;
	/** Run configuration name that workflow Agent steps launch with */
	workflow_profile?: string;
	/** User additions appended after generated modules for every agent. */
	launch_instructions?: string;
	launch_modules?: Record<string, boolean>;
	launch_instructions_disabled?: boolean;
}

/** A headless agent: a plain agent type, or `<agent>:<run config name>`
 * (parsed by `useSmartPrompts.executeHeadless`). Rust stores it as a string. */
export type HeadlessAgentChoice = AgentType | `${AgentType}:${string}`;

/** The picker value as a headless agent choice, or null for "not configured"
 * and for anything that does not name a known agent. */
export function toHeadlessAgentChoice(value: string): HeadlessAgentChoice | null {
	const sep = value.indexOf(":");
	const agent = sep < 0 ? value : value.slice(0, sep);
	if (!AGENT_TYPES.includes(agent as AgentType)) return null;
	if (sep >= 0 && sep === value.length - 1) return null;
	return value as HeadlessAgentChoice;
}

/** Agents kept at basic support: busy state is unreliable and no vendor account is available to test. */
export const LIMITED_SUPPORT_AGENTS: readonly AgentType[] = ["amp", "cursor", "droid"];

/** The label Settings shows for them; docs/user-guide/ai-agents.md quotes it (checked by a test). */
export const LIMITED_SUPPORT_LABEL = "limited support, need more tests";

/** Which agents support MCP configuration */
export const MCP_SUPPORT: Record<AgentType, boolean> = {
	claude: true,
	agy: true,
	opencode: true,
	codex: true,
	amp: true,
	cursor: true,
	goose: true,
	grok: true,
	droid: true,
	// pi speaks MCP only through the pi-mcp-adapter extension. Launch-time
	// auto-install waits for the adapter's ~/.pi/agent/mcp.json; Install here is
	// explicit, so it writes the file.
	pi: true,
	// ego registers MCP servers with its own `ego mcp add`; TUIC writes no config for it.
	ego: false,
	git: false,
	api: false,
};

/**
 * Agent adapters for hook state instrumentation. Availability is host-specific:
 * Settings must also read get_agent_hook_state on the owning machine; native
 * Windows reports unsupported regardless of these adapter declarations.
 * Claude/Antigravity/Grok/Codex use settings-hooks; OpenCode uses a code-extension plugin.
 */
export const HOOK_SUPPORT: Record<AgentType, boolean> = {
	claude: true,
	agy: true,
	opencode: true,
	codex: true,
	amp: false,
	cursor: false,
	goose: false,
	grok: true,
	droid: false,
	// Pi uses one marked extension and paired modal promises.
	pi: true,
	// ego reports state natively over OSC 7770 — there is no hook to install.
	ego: false,
	git: false,
	api: false,
};

/** Agent display info for UI */
export const AGENT_DISPLAY: Record<AgentType, { icon: string; color: string; foreground: string }> = {
	claude: { icon: "C", color: "#d97706", foreground: "var(--identity-on-light)" },
	agy: { icon: "G", color: "#4285f4", foreground: "var(--identity-on-light)" },
	opencode: { icon: "O", color: "#10a37f", foreground: "var(--identity-on-light)" },
	codex: { icon: "X", color: "#ffffff", foreground: "var(--identity-on-light)" },
	amp: { icon: "A", color: "#ff5543", foreground: "var(--identity-on-light)" },
	cursor: { icon: "C", color: "#000000", foreground: "var(--identity-on-dark)" },
	goose: { icon: "G", color: "#f59e0b", foreground: "var(--identity-on-light)" },
	grok: { icon: "G", color: "#1a1a1a", foreground: "var(--identity-on-dark)" },
	droid: { icon: "D", color: "#f97316", foreground: "var(--identity-on-light)" },
	pi: { icon: "π", color: "#c4a7e7", foreground: "var(--identity-on-light)" },
	ego: { icon: "ɛ", color: "#38bdf8", foreground: "var(--identity-on-light)" },
	git: { icon: "G", color: "#f05032", foreground: "var(--identity-on-light)" },
	api: { icon: "⚡", color: "#06b6d4", foreground: "var(--identity-on-light)" },
};

/** Preserve the actual modified key for an unknown foreground program. Never
 * downgrade an unverified key to CR: that can execute a shell command. Registry
 * choices are covered by mobile/__tests__/fixtures/agent-key-fixture.json. */
export function getCtrlEnterSequence(agentType?: string | null): string {
	return agentType && Object.hasOwn(AGENTS, agentType)
		? AGENTS[agentType as AgentType].ctrlEnterSequence
		: "\x1b[13;5u";
}
