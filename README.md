# Winktower

<!-- Was "Agent Tower"; crates, hook files, bundle ids and the data folder keep that name. -->

See every coding agent you're running, wherever it runs, and approve its
permission requests from one place: a menu-bar dropdown, a hotkey, and notifications.
Native GPU UI on [Rune](https://github.com/anomalyco/rune): no webview, ~36 MB RSS.

```
 Claude Code ──http hook──┐
 (terminal, T3 Code, …)   │      ┌─────────────── tower-core ───────────────┐
                          ├────► │ adapters → Store (sessions, approvals)   │ ──► menu-bar dropdown / notifications
 Codex ──curl hook────────┘      │ HTTP on 127.0.0.1:47821                  │ ──► /api/* for scripts & other UIs
                                 └──────────────────────────────────────────┘
```

Permission requests are **held open**: the agent's hook waits while you decide in
the dropdown. Allow / Deny goes straight back to the agent. "Ask in agent" (or a
timeout after 590 s) hands the request back to the agent's own prompt.

## Layout

| Path | What it is |
|---|---|
| `crates/tower-core` | Event model, per-agent adapters, the store, the HTTP server, hook installer. All the logic lives here. |
| `crates/towerd` | Headless daemon + `hooks` subcommand (install / uninstall / print config). |
| `apps/mobile` | Phone companion (Expo): see and answer requests away from the desk. [Setup](apps/mobile/README.md). |
| `apps/bar` | Menu-bar app on Rune (its own Cargo workspace: Rune needs `[patch.crates-io]`). Embeds tower-core; status item with the pending count, dropdown under it, notifications with Allow / Deny. |
| `scripts/bundle-mac.sh` | Release build wrapped in `Winktower.app` (needed for notifications). |

Keys: **⌘⇧Y** anywhere toggles the dropdown, **⌘Y** allows the oldest request, **⌘E** shows it in full, **⌥⌘Y** allows
it and applies what the agent offered for "don't ask again" (a rule, a directory, or
accept-edits for the session), **⌘N** denies with an optional typed
reason that goes back to the agent, **Esc** closes, **⌘1/⌘2** switch between Now and History, **⌘,** opens Settings.

- **History:** every answered request with its outcome (allowed, denied, sent to agent, timed
  out, withdrawn), saved to `~/Library/Application Support/Agent Tower/history.json` (last 200).
- **Questions and plans** (Claude Code): pick answers to what Claude asks and send them with ⌘Y, or
  approve its plan. Typing your own answer works on the phone; on the Mac, answer in Claude Code.
- **Right-click** the menu-bar icon for Settings and Quit.
- **Settings** (its own window): when a request arrives, open the panel / notify / badge only;
  notification sound; light / dark / system; launch at login (bundled app); keep or clear
  history; one-click Connect for Claude Code hooks in `~/.claude/settings.json`.

## Phone

The tray app stays the authority; the phone is a remote control for it, over
[Tailscale](apps/mobile/README.md). Run `tailscale serve --bg http://127.0.0.1:47821`, pair from
Settings → Devices. Each phone chooses its notifications: requests, questions, agent finished. Answering asks for Face ID,
Touch ID or the passcode, and History shows which device answered. Never expose the port any
other way (no `funnel`, no raw TCP forwarding).

## Run it

```bash
./scripts/bundle-mac.sh && open "apps/bar/target/release/Winktower.app"   # menu-bar app
(cd apps/bar && cargo run)          # same, unbundled (no notifications)
cargo run -p towerd                 # or headless, logs approvals with curl commands to answer them
```

Point Claude Code at it, for one project or for everything:

```bash
cargo run -p towerd -- hooks claude --install ./.claude/settings.json
cargo run -p towerd -- hooks claude --install ~/.claude/settings.json
```

Undo with `--uninstall <same path>`. Install is idempotent, keeps your other
hooks, and writes a `.json.bak` first. Leave out `--install` to just print the config.

UI work without agents: headless snapshots of mock scenes (approvals, approvals-light, sessions, empty):

```bash
cd apps/bar && cargo run -- --snap out.png --scene approvals --size 340x420
```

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
Codex skips new hooks until you trust them once in `/hooks`. Patch cards list the files touched.
Not tested in a live Codex (not installed here); the exact hook command was run against the app
with a documented `PermissionRequest` payload, and the deny reached Codex's output format.

## HTTP API

Listens on `127.0.0.1:47821` only. Every `/api` route needs `Authorization: Bearer <token>`
(401 otherwise), except `POST /api/pair`, which takes a pairing code. Hooks and `/health` need no
token. The tray app talks to the core directly and needs none.

- **Local** (loopback `Host`, no proxy headers): the token in
  `~/Library/Application Support/Agent Tower/api-token`, created on first start, owner-only.
  `towerd` prints curl commands that read it.
- **Remote** (through `tailscale serve`, `Host` must be `*.ts.net`): a device token. Hooks,
  pairing requests and debug routes are refused (403), and the local token doesn't work.
- Any other `Host` gets 403, which also blocks DNS rebinding.

| Route | |
|---|---|
| `POST /hooks/{agent}` | Local. Agent hooks (`claude`, `codex`, `opencode`, `cursor`, `copilot`, `antigravity`). Returns at once, or holds a permission request until decided. |
| `GET /api/state` | `{ sessions, approvals, history }`; approvals carry `always_label`. Phones get an empty `history` |
| `POST /api/approvals/{id}` | `{"behavior":"allow"}`, `"allow_always"`, `"ask"`, `{"behavior":"deny","message":"…"}`, or for a question `{"behavior":"answer","answers":{"<question>":"<label, label or text>"}}`. 404 if no longer pending or a question is left open |
| `GET /api/events` | Server-sent events: `changed` (full snapshot), `approval_requested` and `finished` |
| `POST /api/pair/request` | Local token only. `{name?}` → `{pairing_code, expires_at}` |
| `POST /api/pair` | `{pairing_code, name}` → `{device_id, token}` |
| `GET /api/devices` | Paired devices |
| `DELETE /api/devices/{id}` | Revoke: with the local token, or a device itself |
| `POST /api/devices/{id}/push-token` | A device only: `{expo_push_token}` (empty to stop) |
| `POST /api/devices/{id}/notify` | A device only: `{requests, questions, finished}`, each true or false |

The token stops other users, browsers and sandboxed apps. It can't stop a program running as
you: that can read the token file, or edit your agents' settings directly.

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
- OpenCode 2.4.6: a real `shell` request (`opencode run`) was held and allowed from the panel.
- Claude "Don't ask again": the suggested session permissions were applied; the next edit didn't ask.
- Rune dropdown: a real `claude -p` Bash request was allowed from the dropdown.
- Release `.app`: about 250 ms from a warm launch to the server answering, ~36 MB RSS.
- T3 Code launching Claude: hooks fire and the hook's answer wins, but T3 leaves a
  stale approval card behind that has to be closed by hand.

## Next steps

- [ ] QR code for pairing; hosted relay as an alternative to Tailscale
- [ ] "Always allow" → Claude `updatedPermissions` (suggestions arrive in the payload)
- [ ] Antigravity adapter (`PreToolUse` with `force_ask` fallback; raise its 30 s timeout)
- [ ] Jump to the agent's terminal / T3 thread from a session row
- [ ] Real `.icns`, launch at login, signed/notarized release
- [ ] Windows/Linux: Rune's tray works there; placement and notifications untested
