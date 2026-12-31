# Bot tool permission contract

An ACP permission request is automatically allowed only when all these facts hold:

- The connection was launched for the named bot.
- The current saved bot mode is Auto (reviewed), and the bot is not deleted.
- The program guarantees that the structured MCP server identity names the session entry installed by TUICommander.
- The effective native tool and its retained object-shaped arguments are known; input validity is checked by the server before dispatch. `call_tool`, action slices and every member of `batch` are classified before allowing the request.
- No effective call changes permission settings or answers an approval.
- The request offers an allow-once option. No remembered approval is created.

Otherwise the existing user question remains. Ordinary connections have no bot policy. The policy reads the saved bot for every call, not the launch snapshot. Tool execution still runs every existing refusal, caller check and confirmation gate.

## Identity

Bot connections retain the established names: `tuicommander`, or `tuicommander_bot`
for Codex. There is no random alias or attachment registry.

- ego states server/tool in `it.straus.ego/mcpTool`; the retained input supplies arguments. Its ACP admission creates an isolated registry from the supplied session servers, without merging user or project servers. Auto (reviewed) can therefore use the rule with the fixed name when the connection has its MCP-over-ACP host installed. Other transports ask.
- Claude states the server in `claudeCode.mcpServer.name` and the tool in its structured name. Adapter 0.118.1 places ACP entries after client options, but also loads user, project and local SDK settings. Replacement of every same-named configured server is not proven. Claude requests retain their normal permission path.
- Codex states server/tool/arguments in the tool input. Adapter 2.16.1 preserves independently configured servers on name conflicts. Codex requests retain their normal permission path.
- Other programs without a proven session-entry identity ask. Titles are never parsed.

ego's lazy `mcp` catalogue can leave `{action: "call", tool_name, arguments}`
in the streamed input while its permission metadata identifies the prepared
member. The bot rule unwraps that source-defined envelope only when its target
matches the metadata tool. The configured server must still match, the wrapper
fields must identify an object-shaped input, and every effective native call must
pass the same policy. Missing retained input is unknown, not an empty argument
object, and retains the user question. Explicit empty objects remain known input.
The normalized permission card keeps the original envelope and all arguments.

Names containing `__` are upstream identities before any native action-slice
parsing, matching the tool router. A native-looking prefix does not grant native
permission to an upstream call, directly or inside a wrapper or batch.

Normalization remains available in all modes and ordinary chats. Argument properties
named `server` or `tool` do not override the program's authoritative metadata or hide
any permission-card arguments.

## Permission changes

The policy asks for settings writes (`set`, `reset`, `patch`, `perform`), repository `set_settings` and `orphan_cleanup_answer`, workflow delivery/publication grants and standing-grant edits, and workflow approval answers. Settings writes are uncertain at this boundary because their effect depends on current stored values; the existing settings policy still determines whether a confirmation is required. Reads remain native calls. `ui confirm` is also native: it opens the existing human dialog and cannot answer that dialog itself. This conservative classification does not treat credentials or terminal access as permission changes.

| Effective native call | Decision |
| --- | --- |
| `search_tools`, `get_tool_schema` | Allow object-shaped discovery requests; the server validates their fields |
| `settings` `describe`, `get`, `refresh` | Allow |
| `settings` `set`, `reset`, `patch`, `perform`, `publish_plugin_keybinding_actions` | Ask; mutating settings are uncertain at this boundary |
| `repo` `set_settings`, `orphan_cleanup_answer` | Ask |
| `agent spawn`, or `agent launch` under `spawn`, with nonempty `capabilities`, `env` or `args`, an explicit `binary_path`, or `agent_type` resolving to a saved run configuration | Ask; child authority or a saved run configuration is not proven to remain within the bot's authority |
| Plain `agent spawn` or `agent launch` without those overrides, including a task-secret `scope` or a known literal program with no saved-config match | Allow |
| `workflow` `neutral`, with `input.action` = `delivery_limit`, `save_trigger_binding`, `enable_trigger_binding`, `publish` | Ask; these can alter grants or active capabilities |
| `workflow` `neutral`, with `input.action` = `answer`, `operator_answer` | Ask; includes the bot's own and other bots' approvals |
| `story` `set_backend`, `approve_connector` | Ask; existing owner-only refusals remain |
| Other catalogue-native calls, including terminals, credentials and `ui confirm` | Allow; malformed inputs receive the existing server validation error before dispatch, not a human permission question |
| Upstream or unknown tools, unparseable effective-call wrappers or non-object arguments, mixed batches | Ask |

An explicit `agent_type` uses the spawn resolver: saved names take priority, then
literal programs. This includes the saved default selected for literal Codex.
Unreadable or malformed saved configuration, or an unknown program, asks. The
permission check does not repair or replace malformed configuration.

Native execution validates the complete input before dispatch. An unknown action or missing field returns `invalid_arguments` with `effect: not_started`; automatic permission does not make the input executable. The owner-only `delivery_publication` action is absent from the tool schema and remains rejected. Existing owner gates remain unchanged.

The settings family covers capability and MCP-server changes. A bot-mode edit cannot
become a native-tool rule decision: all mutating settings calls ask, and the next
permission request reloads the bot's saved mode.

## Evidence

Every automatic decision emits a structured `bots` log record with bot id, effective tool identity and the `auto_native_tool` rule. The ACP settlement has no human answer source. No arguments or credentials are logged.

## Review publication

Review and merge covers both `native.publication.github` review actions and the installed `installed.github.pull_request.review` publisher, including comments about missing verification evidence, only after the existing live bot, project, selected workflow binding and revision, pull request and head checks pass. Turning the grant off takes effect on the next write. A question that was open before the grant applied keeps waiting for its answer, and a yes starts that write. Other repositories, workflows, heads and ordinary sessions retain their questions.

The workflow policy reloads the initiating session from the retained run row;
inspection JSON intentionally omits that private attribution. Publication reloads
the bot and its grant. No inference from a missing inspection field or a global
bot lookup assigns authority to an ordinary run.
