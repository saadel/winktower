<p align="center"><img src="apps/mobile/assets/icon.png" width="112" alt="A control tower with a winking robot's head" /></p>

<h1 align="center">Winktower</h1>

<p align="center"><strong>See what your coding agents are doing and answer them from your menu bar, terminal, or any phone.</strong></p>

<p align="center"><a href="https://saadel.dev/winktower">saadel.dev/winktower</a></p>

<p align="center">
  <a href="https://github.com/saadel/winktower/releases/latest"><img src="https://img.shields.io/github/v/release/saadel/winktower" alt="Latest release" /></a>
  <a href="https://github.com/saadel/winktower/actions/workflows/ci.yml"><img src="https://github.com/saadel/winktower/actions/workflows/ci.yml/badge.svg" alt="CI status" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license" /></a>
</p>

<p align="center">
  <img src="docs/demo.gif" width="380" alt="Denying a command with a reason, then answering a question, in the Mac panel" />
  &nbsp;&nbsp;
  <img src="docs/phone.png" width="185" alt="The phone app with two requests waiting" />
</p>

Coding agents stop to ask permission, ask a question, or finish while you look elsewhere.
Winktower puts **7 supported agents** in one local hub: your Mac menu bar, terminal, or any phone
browser (PWA with lock-screen push alerts) or native iOS app. No account, relay server, or
analytics.

## Supported Agents (7)

| Agent | Permissions | Questions | Plans | Sessions |
|---|:---:|:---:|:---:|:---:|
| **Claude Code** | ✓ | ✓ | ✓ | ✓ |
| **Codex** | ✓ *(trust hooks once)* | — | — | ✓ |
| **OpenCode** | ✓ | — | — | ✓ |
| **Cursor** | ✓ | — | — | ✓ |
| **GitHub Copilot CLI** | ✓ | — | — | ✓ |
| **Antigravity** | ✓ | — | — | — |
| **Hermes** | ✓ | — | — | ✓ |

If Winktower isn't running, agents fall back to their own terminal prompt as usual.

<p align="center">
  <img src="docs/agents.png" width="400" alt="The Mac panel listing four sessions: two working, one waiting for a reply, one done" />
</p>

## Quickstart

Zero-friction loop on any machine: **install → `towerd connect --all` → `towerd pair --qr` → `towerd test`**.

### macOS

Requires an Apple silicon Mac running macOS 13 or later. Signed and notarized in
[CI](.github/workflows/release.yml) (or grab the tarball from
[Releases](https://github.com/saadel/winktower/releases)):

```bash
brew tap saadel/winktower https://github.com/saadel/winktower
brew install saadel/winktower/winktower
winktower
```

Open **Settings → Agents** and click **Connect** next to the agents you use (saves a `.bak` copy
of each settings file; **Disconnect** removes our entries cleanly). To build from source: install
[Rust](https://rustup.rs) and run `scripts/bundle-mac.sh`.

### Linux / VPS

Downloads the latest `x86_64` or `arm64` binary into `~/.local/bin/towerd` and installs the
[systemd user service](scripts/towerd.service):

```bash
curl -fsSL https://raw.githubusercontent.com/saadel/winktower/main/scripts/install.sh | sh
towerd connect --all    # wire Claude Code, Codex, OpenCode, Cursor, Copilot, Antigravity, Hermes
towerd pair --qr        # prints a terminal QR code (Browser PWA or --ios)
towerd watch            # answer approvals interactively right in SSH/tmux
towerd test             # sends a simulated approval so you can test Allow/Deny end-to-end
towerd doctor           # verifies daemon, network, devices, hooks, and systemd
```

Prefer building from source? Run `cargo install --git https://github.com/saadel/winktower towerd`.
For a public VPS, use Tailscale and add `--no-lan` to `ExecStart` in
`~/.config/systemd/user/towerd.service`:

```bash
tailscale serve --bg http://127.0.0.1:47821
towerd pair --qr
```

### Windows

Downloads `towerd-windows-x86_64.zip` into `%LOCALAPPDATA%\winktower\bin` and adds it to your
user `PATH`:

```powershell
irm https://raw.githubusercontent.com/saadel/winktower/main/scripts/install.ps1 | iex
Start-Process -WindowStyle Hidden towerd -ArgumentList serve
towerd connect --all    # wire your coding agents
towerd pair --qr        # prints a terminal QR code for your phone
towerd watch            # answer approvals interactively in PowerShell
towerd test             # sends a simulated approval request
```

## Phone Pairing

Open **Settings → Devices** on Mac (or run `towerd pair --qr` on Linux/Windows) and pick a mode:

| Mode | Best for | How it works |
|---|---|---|
| **Browser** *(zero-install PWA)* | iOS or Android, no app install | Scan the QR → accept the local cert warning once → tap **Connect**. Install to Home Screen for standalone mode, sound chime, and **self-hosted VAPID Web Push** lock-screen alerts. |
| **iOS App** *(TestFlight)* | Native iOS, Face ID lock | [Join TestFlight](https://testflight.apple.com/join/YQkqdFyn) → scan the `winktower://pair` QR with Camera. Uses **pinned self-signed TLS** (`fp` SHA-256 verified out-of-band). |

High-risk commands (`rm -rf`, `sudo`, `git push --force`, `DROP TABLE`, `.env`, `~/.ssh`) carry a
subtle warning badge in the panel and browser PWA, and their Deny drawer includes one-tap chips
(*Explain first*, *Dry run only*, *Ask before editing*) for fast triage.

**Away from home?** Install [Tailscale](https://tailscale.com) on your computer and phone for
CA-trusted HTTPS with zero browser certificate warning; the iOS app prefers Local Wi-Fi when
reachable and falls back to Tailscale automatically.

## Auto-Approve Guardrails (`rules.toml`)

Winktower can silently auto-approve safe commands and auto-deny forbidden actions before pinging your menu bar or phone, using `~/.config/winktower/rules.toml` (hot-reloaded on save):

```bash
towerd policy init                       # write a starter rules.toml
towerd policy mode guardrail             # ask | guardrail | strict
towerd policy test "rm -rf ./build"      # dry-run a command against active rules
```

- **`ask`** *(default when no file exists)*: prompt on every unmatched request.
- **`guardrail`**: auto-approve `normal` risk commands; prompt on `medium`/`high` risk (`rm -rf`, `sudo`, `git push --force`, `DROP TABLE`, `.env`, `~/.ssh`) and interactive questions/plans.
- **`strict`**: only auto-approve explicit `allow` rules.

Ordered `[[rule]]` entries match `agent`, `tool` (glob), `cmd` (prefix or `"re:<regex>"`), and `path` (glob like `**/.env*` or `~/.ssh/**`), with an optional `reason` sent back on auto-deny. Auto-resolved requests still appear in History as **Auto-allowed** / **Auto-denied**.

## Keyboard Shortcuts (Mac)

| Keys | Action |
|---|---|
| `⌘⇧Y` | Open or close the panel globally (configurable in Settings → Shortcuts) |
| `⌘Y` / `⌘N` | Allow / deny the oldest request |
| `⌥⌘Y` | Allow, and don't ask again |
| `⌘E` | Show the full request |
| `⌘1` / `⌘2` | Now / History |
| `⌘Q` | Quit |

## Security & Privacy

- **100% local:** no accounts, cloud relays, or telemetry. Hooks talk to `127.0.0.1:47821` only.
- **Strict host & auth checks:** rejects unknown `Host` headers (DNS rebinding protection) and
  requires a bearer token or `HttpOnly; SameSite=Strict` session cookie for every `/api` route.
- **Pinned TLS on LAN:** each host generates a persistent self-signed cert (`0600`). Native iOS
  pins its SHA-256 fingerprint from the QR code; never expose port `47821` or `47822` to the internet.
- **Single-use pairing tokens:** QR links expire after 3 minutes and can only be redeemed once;
  the browser flow requires a `POST` tap on **Connect** so link previewers can't burn tokens.
- **Self-hosted Web Push:** browser PWA notifications are signed with your own persisted P-256
  VAPID keypair (`vapid-key.pem`, `0600`), with no third-party push relay. Only if you enable push in the
  native iOS app does notification text pass through Expo and Apple/Google.

Details: [SECURITY.md](SECURITY.md) · [PRIVACY.md](PRIVACY.md)

## Develop

`crates/tower-core` holds the core server, store, hook adapters, TLS/pairing, VAPID Web Push, and
embedded PWA; `crates/towerd` is the headless CLI/daemon; `apps/bar` is the Mac menu-bar app
([Rune](https://github.com/anomalyco/rune)); `apps/mobile` is the Expo phone app.
See [HTTP API](docs/api.md).

```bash
cargo test --workspace
cd apps/bar && cargo run -- --snap out.png --scene approvals --size 340x420
cd apps/mobile && npm ci && npm run typecheck && npm run lint
```

The original name, Agent Tower, survives in crate names, hook filenames, bundle IDs, and the data
folder so existing pairings keep working.

## License

[MIT](LICENSE). Agent names and logos belong to their owners, who aren't involved in this project;
icons come from [Lobe Icons](https://github.com/lobehub/lobe-icons) (MIT).
