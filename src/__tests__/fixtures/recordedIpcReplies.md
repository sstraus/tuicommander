# Recorded IPC defaults

Captured on December 8, 2026 from the isolated `agent-test-w215-recorded`
instance (aarch64 macOS, 2.1.4) through the instance's Unix socket. The HTTP
routes share the command handlers with Tauri. The instance had no configured
upstreams, automations, or ego executable. The recorder disabled dictation.

| Command | Capture |
| --- | --- |
| `load_agents_config` | `GET /config/agents` |
| `get_config_defaults` | `GET /config/defaults` |
| `get_home_directory` | `GET /system/home-directory` |
| `load_mcp_upstreams` | `GET /mcp/upstreams` |
| `get_mcp_upstream_status` | `GET /mcp/upstream-status` |
| `story_capabilities` | `GET /stories/capabilities` |
| `acp_workspace_root` | `GET /acp/workspace` |
| `ego_perimeter` | `GET /ego/perimeter` (409, returned as a rejected native invocation) |
| `publish_plugin_keybinding_actions` | `POST /settings/action`, empty actions |
| `automation_list` | `POST /automations/action`, `{"input":{"action":"list"}}` |

Home/workspace paths are normalized to `/test-home`. Launch instruction text
was omitted from the defaults response; tests that assert its content must
register a scenario reply. The rest of the response fields are retained.
