<p align="center"><img src="apps/mobile/assets/icon.png" width="112" alt="A control tower with a winking robot's head" /></p>

<h1 align="center">Winktower</h1>

<p align="center">Answer your coding agents from the menu bar or your phone.</p>

<p align="center">
  <img src="docs/panel.png" width="340" alt="The Mac panel with two requests waiting" />
  &nbsp;&nbsp;
  <img src="docs/phone.png" width="240" alt="The phone app with two requests waiting" />
</p>

Coding agents stop and ask: may I run this, may I edit that, which option do you want? Winktower
gathers those questions in one place, so you can answer without hunting for the right terminal.

- **Allow, deny, or say what to do instead.** Your reason goes back to the agent.
- **Answer questions and approve plans** from Claude Code.
- **See who is working**, who is done, and who is waiting for you.
- **From your phone too**, behind Face ID, over your own private network. No account, no relay.
- **If Winktower isn't running, nothing breaks:** agents ask in their own window, as usual.

| Agent | |
|---|---|
| Claude Code, Codex, OpenCode, Antigravity | Tested with the real agent |
| Cursor, GitHub Copilot | Not yet |

## Install

There is no ready-made download yet. You need macOS 13 or later and [Rust](https://rustup.rs).

```bash
./scripts/bundle-mac.sh
open apps/bar/target/release/Winktower.app
```

Then open Settings → Agents and press **Connect**. For the phone app, see
[apps/mobile](apps/mobile/README.md).

## Shortcuts

| Keys | |
|---|---|
| ⌘⇧Y | Open or close the panel, from anywhere |
| ⌘Y / ⌘N | Allow / deny the oldest request |
| ⌥⌘Y | Allow, and don't ask again |
| ⌘E | Show the whole request |
| ⌘1 / ⌘2 | Now / History |

## Security

Allowing a request lets an agent run commands on your computer. Winktower listens on this machine
only; a paired phone reaches it through [Tailscale](https://tailscale.com). **Never expose its port
to the internet.** More in [SECURITY.md](SECURITY.md).

## How it works

```
 your agents ──hooks──► tower-core on 127.0.0.1:47821 ──► menu-bar app
                        (holds each request open        └──► phone, through Tailscale
                         until someone answers)
```

| Path | |
|---|---|
| `crates/tower-core` | The logic: one adapter per agent, the live state, the HTTP server, pairing, push |
| `crates/towerd` | The same without a window, for servers |
| `apps/bar` | Mac menu-bar app, drawn natively with [Rune](https://github.com/anomalyco/rune) |
| `apps/mobile` | Phone app (Expo) |

Details: [agents](docs/agents.md) · [HTTP API](docs/api.md)

```bash
cargo test                                            # core
cd apps/bar && cargo run -- --snap out.png --scene approvals --size 340x420   # draw a screen to a file
cd apps/mobile && npm ci && npm run typecheck && npm run lint
```

The project was first called Agent Tower. Crates, hook files, bundle ids and the data folder keep
that name, so existing pairings and connections go on working.

## Next

- A signed download for Mac
- A QR code for pairing
- Jump from a session to its terminal
- Windows and Linux

## License

[MIT](LICENSE). Agent logos belong to their owners; the drawings come from
[Lobe Icons](https://github.com/lobehub/lobe-icons) (MIT).
