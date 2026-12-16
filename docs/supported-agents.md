# Agents

Connect in Settings → Agents. Disconnect removes the hooks.

| Agent | Hooks go in | Notes | Tested with |
|---|---|---|---|
| Claude Code | `~/.claude/settings.json` | Also covers T3 Code, which leaves its own approval card to close by hand | 2.1.339 |
| Codex | `~/.codex/hooks.json` | Trust the hooks once: Settings → Hooks, or `/hooks`. Its questions stay in Codex | 0.178 |
| OpenCode 2 | `~/.config/opencode/plugins/agent-tower.js` | `opencode run` rejects anything left unanswered | 2.4.6 |
| Antigravity | `~/.gemini/config/hooks.json` | Sees every command, file write and MCP call | 2.38 |
| Cursor | `~/.cursor/hooks.json` | Sees every shell and MCP call | Not yet |
| GitHub Copilot | `~/.copilot/hooks/agent-tower.json` | Sees every shell, write, edit and fetch call | Not yet |

Without the app, from the command line (`--uninstall <path>` to undo):

```bash
cargo run -p towerd -- hooks claude --install ~/.claude/settings.json
```
