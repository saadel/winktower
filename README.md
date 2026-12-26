<p align="center"><img src="apps/mobile/assets/icon.png" width="112" alt="A control tower with a winking robot's head" /></p>

<h1 align="center">Winktower</h1>

<p align="center">See what your coding agents are doing and answer them, from the Mac menu bar or your phone.</p>

<p align="center">
  <a href="https://github.com/saadel/winktower/actions/workflows/ci.yml"><img src="https://github.com/saadel/winktower/actions/workflows/ci.yml/badge.svg" alt="CI status" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license" /></a>
</p>

<p align="center">
  <img src="docs/demo.gif" width="380" alt="Denying a command with a reason, then answering a question, in the Mac panel" />
  &nbsp;&nbsp;
  <img src="docs/phone.png" width="185" alt="The phone app with two requests waiting" />
</p>

Coding agents keep stopping to ask permission or a question, or finish while you look elsewhere.
Winktower shows every session in one place and collects their requests. No account, server or
analytics.

- See which agents are working, which finished and wait on you, and what they said last; get a
  notification when one finishes if you like
- Allow, deny with a reason, answer questions and approve plans
- Open Claude Code threads in Claude desktop
- Answer from your phone **in 10 seconds on Local Wi-Fi** by scanning a QR code (pinned self-signed TLS, no account or Tailscale required to try it). Add [Tailscale](https://tailscale.com) for zero-config access away from home; pair one phone with several computers (your Mac plus headless servers/VPS via `towerd`)
- Optional Face ID lock on the phone
- If Winktower isn't running, agents ask in their own window as usual

| Agent | Requests | Questions and plans | Working and finished |
|---|---|---|---|
| Claude Code | Yes | Yes | Yes |
| Codex | Yes, once you trust the hooks | No | Yes |
| OpenCode | Yes | No | Yes |
| Antigravity | Yes | No | No |
| Hermes | Yes | No | Yes |

More agents are on the way.

<p align="center">
  <img src="docs/agents.png" width="400" alt="The Mac panel listing four sessions: two working, one waiting for a reply, one done" />
</p>

## Install

```bash
brew tap saadel/winktower https://github.com/saadel/winktower
brew install saadel/winktower/winktower
winktower
```

Needs an Apple silicon Mac with macOS 13 or later. The app is
[built, signed and notarized on GitHub](.github/workflows/release.yml) from this code. To
build it yourself: clone this, install [Rust](https://rustup.rs) and run `scripts/bundle-mac.sh`.

Then **Connect** your agents in Settings → Agents. This adds hooks to each agent's settings and
saves a `.bak` copy; **Disconnect** removes them. To uninstall, disconnect, run
`brew uninstall winktower` and delete `~/Library/Application Support/Agent Tower`.

Phone app: [join the iPhone beta on TestFlight](https://testflight.apple.com/join/YQkqdFyn), or [build it yourself](apps/mobile/README.md)
(Android is untested). No Mac yet? It has sample requests to try.

### Quick Start: Pair on Wi-Fi in 10 Seconds

1. Open **Winktower → Settings → Devices** and click **Pair iPhone**.
2. Scan the QR code with your iPhone camera (or paste the pairing link into the app).
3. You're connected over **Local Wi-Fi** using **pinned self-signed TLS**—the certificate's SHA-256 fingerprint is transferred out-of-band inside the QR code, so there is no CA, no cloud relay, and no blind trust.

**Away from home?** Install [Tailscale](https://tailscale.com) on both devices and click **Turn on** under *Enable away-from-home access*. The phone prefers **Local Wi-Fi** when reachable and falls back seamlessly to **Tailscale**.

### Server / VPS (Linux)

Install the prebuilt binary from [Releases](https://github.com/saadel/winktower/releases)
(`x86_64` or `arm64`, starting with `v0.1.4`) into `~/.local/bin` (or run `cargo install --git https://github.com/saadel/winktower towerd`):

```bash
ARCH=$(uname -m | sed 's/aarch64/arm64/')
mkdir -p ~/.local/bin ~/.config/systemd/user
curl -fsSL "https://github.com/saadel/winktower/releases/latest/download/towerd-linux-${ARCH}.tar.gz" \
  | tar -xzf - -C ~/.local/bin towerd
```

Run it as a systemd user service so it stays up across reconnects and reboots:

```bash
curl -fsSL https://raw.githubusercontent.com/saadel/winktower/main/scripts/towerd.service \
  -o ~/.config/systemd/user/towerd.service
systemctl --user daemon-reload
systemctl --user enable --now towerd
loginctl enable-linger "$USER"   # keep running after logout (optional on desktops)
```

Connect your agents and pair your phone straight from the terminal (zero-install browser UI by default, or pass `--ios` for the native iOS app):

```bash
towerd connect --all      # or: towerd connect claude  |  towerd connect --status
towerd pair --qr          # browser QR (iOS/Android); add --ios for pinned-TLS app link
```

For a public VPS over Tailscale (recommended—edit `ExecStart` in `towerd.service` to add `--no-lan` to disable the LAN TLS port):

```bash
tailscale serve --bg http://127.0.0.1:47821
towerd pair --name vps
```

| Keys | |
|---|---|
| ⌘⇧Y | Open or close the panel, from anywhere (change it in Settings → Shortcuts) |
| ⌘Y / ⌘N | Allow / deny the oldest request |
| ⌥⌘Y | Allow, and don't ask again |
| ⌘E | Show the whole request |
| ⌘1 / ⌘2 | Now / History |
| ⌘Q | Quit |

## Security

Allowing a request lets an agent run commands on your computer.

- The server listens on `127.0.0.1` only and refuses web pages and unpaired devices. **Never expose
  its port to the internet.**
- Phones connect through Tailscale with revocable tokens. They ask for Face ID or the passcode before
  answering; you can turn that off.
- With a phone paired, notification text, including the start of the command, goes through Expo and
  Apple or Google. Without one, nothing leaves your computer.

Details: [SECURITY.md](SECURITY.md)

## Develop

Agent hooks call a local server (`127.0.0.1:47821`), which holds each request until you answer, or
for 10 minutes. `crates/tower-core` is the logic, `crates/towerd` runs it without a window (also on
Linux), `apps/bar` is the menu-bar app ([Rune](https://github.com/anomalyco/rune)) and
`apps/mobile` the phone app (Expo). [HTTP API](docs/api.md).

```bash
cargo test
cd apps/bar && cargo run -- --snap out.png --scene approvals --size 340x420
cd apps/mobile && npm ci && npm run typecheck && npm run lint
```

The old name, Agent Tower, survives in crates, hook files, bundle ids and the data folder so existing
pairings keep working.

## License

[MIT](LICENSE). Agent names and logos belong to their owners, who aren't involved in this project;
the drawings come from [Lobe Icons](https://github.com/lobehub/lobe-icons) (MIT).
