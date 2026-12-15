# Agents

Connect in Settings → Agents, or from the command line as below.

Point Claude Code at it, for one project or for everything:

```bash
cargo run -p towerd -- hooks claude --install ./.claude/settings.json
cargo run -p towerd -- hooks claude --install ~/.claude/settings.json
```

Undo with `--uninstall <same path>`. Install is idempotent, keeps your other
hooks, and writes a `.json.bak` first. Leave out `--install` to just print the config.

OpenCode (2.x): Settings → Agents → Connect, or `cargo run -p towerd -- hooks opencode --install default`.
It writes a plugin to `~/.config/opencode/plugins/agent-tower.js` that hooks
`ctx.permission.hook("evaluate")`: only requests that would prompt you are sent; deny reasons
reach the agent. Note `opencode run` (non-interactive) auto-rejects anything that isn't answered.

T3 Code: runs Claude Code with your user settings, so the Claude hook covers it. T3 still shows
its own approval card after the hook has answered; clicking it just clears it (nothing runs).

Cursor (untested live): Settings → Agents → Connect merges `beforeShellExecution` and
`beforeMCPExecution` command hooks into `~/.cursor/hooks.json`. They fire for every shell and MCP
call, not only the ones Cursor would ask about; "hand back" answers `ask` so Cursor decides.

GitHub Copilot (CLI and VS Code agent, untested live): Connect writes
`~/.copilot/hooks/agent-tower.json`, a Claude-format `PreToolUse` hook for `Bash|Write|Edit|WebFetch`.
It also fires before Copilot's own rules; "hand back" returns `{}` to Copilot's normal flow.
Both pipe through curl and fall back to the agent's own prompt when Winktower isn't running.

Antigravity (App, CLI, IDE): Connect adds an `agent-tower` entry to `~/.gemini/config/hooks.json`,
a `PreToolUse` hook for `run_command`, file writes/edits and MCP calls. Allow answers `auto_approve`,
hand back answers `allow` (Antigravity's default policy decides). Verified live in Antigravity 2.38:
a real `run_command` was denied with a reason the agent saw, then allowed.

Codex: Connect merges `curl` command hooks into `~/.codex/hooks.json` (`$CODEX_HOME` if set).
Only `PermissionRequest` waits, so Winktower sees what Codex would ask about, not every call.
Codex skips new hooks until you trust them once: Settings → Hooks in the app, `/hooks` in the
terminal. Patch cards list the files touched. Codex's own questions aren't sent to hooks, so they
stay in Codex.

## What's been verified

- `cargo test`: adapters, install/uninstall, hold → decide → respond, timeout → ask, Host check,
  pairing limits, remote auth and revocation, push payload (against a local stand-in).
- Phone app on an iPhone 16 Pro over a real tailnet: push, Face ID, allow, and deny with a reason.
  Android: bundle only.
- Claude Code 2.1.339: `PermissionRequest` fires for `AskUserQuestion` and takes the answers (picked,
  several, typed); `ExitPlanMode` ignores a bare allow and needs its input sent back. Checked in
  stream-json host mode, not in the terminal UI.
- Live with Claude Code 2.1.337 (`claude -p`): a real `PermissionRequest` was held,
  **allowed** (the command ran) and **denied** (Claude got the custom message, nothing ran).
  With the app stopped, Claude ran normally and printed a one-line hook connection warning.
- Antigravity 2.38: `run_command` denied with a reason, then allowed, from Winktower.
- Codex 0.178 (the engine inside the ChatGPT app, driven through its app server): a command allowed,
  a command denied with a reason Codex repeated, a patch allowed, and a request handed back, which
  Codex then asked itself. Then live after Connect and trusting the hooks in the app: one command
  allowed on the Mac, one denied with a reason from the iPhone.
- OpenCode 2.4.6: a real `shell` request (`opencode run`) was held and allowed from the panel.
- Claude "Don't ask again": the suggested session permissions were applied; the next edit didn't ask.
- Rune dropdown: a real `claude -p` Bash request was allowed from the dropdown.
- Release `.app`: about 250 ms from a warm launch to the server answering, ~36 MB RSS.
- T3 Code launching Claude: hooks fire and the hook's answer wins, but T3 leaves a
  stale approval card behind that has to be closed by hand.
