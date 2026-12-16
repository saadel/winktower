<p align="center"><img src="apps/mobile/assets/icon.png" width="112" alt="A control tower with a winking robot's head" /></p>

<h1 align="center">Winktower</h1>

<p align="center">Answer your coding agents from the Mac menu bar or your phone.</p>

<p align="center">
  <a href="https://github.com/saadel/winktower/actions/workflows/ci.yml"><img src="https://github.com/saadel/winktower/actions/workflows/ci.yml/badge.svg" alt="CI status" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license" /></a>
</p>

<p align="center">
  <img src="docs/demo.gif" width="380" alt="Denying a command with a reason, then answering a question, in the Mac panel" />
  &nbsp;&nbsp;
  <img src="docs/phone.png" width="185" alt="The phone app with two requests waiting" />
</p>

Coding agents stop and ask: may I run this, may I edit that, which option do you want? With a few
of them running, one is always waiting in a window you aren't looking at. Winktower puts those
questions in one place.

- **Allow, deny, or say what to do instead.** Your reason goes back to the agent.
- **Answer questions and approve plans** from Claude Code.
- **See who is working**, who is done, and who is waiting for you.
- **From your phone too**, behind Face ID, over your own [Tailscale](https://tailscale.com) network.
- **If Winktower isn't running, nothing breaks:** agents ask in their own window, as usual.

There is no Winktower account, server or analytics.

## Agents

| Agent | Requests | Questions and plans |
|---|---|---|
| Claude Code | Yes | Yes |
| Codex | Yes, after you trust the hooks once in Codex | No |
| OpenCode 2 | Yes | No |
| Antigravity | Yes | No |
| Cursor, GitHub Copilot | Not yet | Not yet |

Each "Yes" was tried with the real agent: [versions, and what exactly was tested](docs/supported-agents.md).

## Install

macOS 13 or later. Developed and tested on Apple silicon. There is no ready-made download yet, so
you need [Rust](https://rustup.rs) and Apple's command line tools (`xcode-select --install`). The
first build takes several minutes.

```bash
git clone https://github.com/saadel/winktower.git
cd winktower
./scripts/bundle-mac.sh
open apps/bar/target/release/Winktower.app
```

Then open Settings → Agents and press **Connect**. If the agent needs anything else from you, such as
trusting the hooks in Codex, Winktower shows the step.

**What Connect changes:** it adds hooks to that agent's own settings, such as
`~/.claude/settings.json`. Your other settings stay, and a `.bak` copy is saved next to the file.
**Disconnect** takes the hooks out again. To uninstall, disconnect your agents, delete the app, and
delete `~/Library/Application Support/Agent Tower`.

**Phone app:** iPhone, and Android (builds, but not yet tried on a device). For now you build it
yourself, with your own Expo account, and an Apple Developer account for iPhone:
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

Allowing a request lets an agent run commands on your computer, so:

- The server listens on `127.0.0.1` only, and refuses web pages and unpaired devices.
- Phones reach it through Tailscale, each with its own token that you can revoke.
- The phone asks for Face ID or the passcode before it answers. Its notifications can't answer.
- The Mac's notifications offer **Allow** only when they show the whole request.

**What leaves your computer:** with the phone app paired, notification text goes through Expo and
Apple or Google. That includes the start of the command. Without a paired phone, nothing does.

**Never expose its port to the internet.** Limits and details: [SECURITY.md](SECURITY.md).

## How it works

```
 your agents ──hooks──► tower-core on 127.0.0.1:47821 ──► menu-bar app
                        (holds each request open        └──► phone, through Tailscale
                         until someone answers)
```

Agents already have hooks: commands they run before doing something. Winktower's hook is one `curl`
call (a small plugin in OpenCode). The server keeps that call open until you answer. If nobody does
within 10 minutes, or the server isn't there, the agent asks you itself.

| Path | |
|---|---|
| `crates/tower-core` | The logic: one adapter per agent, the live state, the HTTP server, pairing, push |
| `crates/towerd` | The same without a window, for servers |
| `apps/bar` | Mac menu-bar app, drawn natively with [Rune](https://github.com/anomalyco/rune) |
| `apps/mobile` | Phone app (Expo) |

Details: [agents](docs/supported-agents.md) · [HTTP API](docs/api.md)

## Questions

**Claude Code has Remote Control. Why this?** If you only use Claude, try
[Remote Control](https://code.claude.com/docs/en/remote-control) first: it shows the whole
conversation, which Winktower doesn't. Winktower is for several agents at once, for answering from
the menu bar, and for keeping sessions off someone else's server.

**Why not skip permissions?** You can, and in a sandbox that's often right. This is for the times
you want to look first. "Don't ask again" passes on the rule the agent suggests, so you get asked less.

**Can it start an agent or send it a new prompt?** No. It only answers what agents ask.

**Windows or Linux?** `towerd`, the version without a window, builds and passes its tests on Linux. The menu-bar app is for Mac only.

## Develop

```bash
cargo test                                            # core
cd apps/bar && cargo run -- --snap out.png --scene approvals --size 340x420   # draw a screen to a file
cd apps/mobile && npm ci && npm run typecheck && npm run lint
```

Bug reports are most useful with the agent's name and version, since hooks change between releases.

The project was first called Agent Tower. Crates, hook files, bundle ids and the data folder keep
that name, so existing pairings and connections go on working.

## Next

- A signed download for Mac
- A public TestFlight link
- Jump from a session to its terminal

## License

[MIT](LICENSE). Agent names and logos belong to their owners, who aren't involved in this project;
the drawings come from [Lobe Icons](https://github.com/lobehub/lobe-icons) (MIT).
