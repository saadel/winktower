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

Coding agents keep stopping to ask permission or a question. Winktower collects those requests in
one place. No account, server or analytics.

- Allow, deny with a reason, answer questions and approve plans
- See who is working, done or waiting; open Claude Code threads in Claude desktop
- Answer from your phone over your own [Tailscale](https://tailscale.com) network, with an optional
  Face ID lock
- If Winktower isn't running, agents ask in their own window as usual

| Agent | Requests | Questions and plans |
|---|---|---|
| Claude Code | Yes | Yes |
| Codex | Yes, once you trust the hooks | No |
| OpenCode 2, Antigravity | Yes | No |

More agents are on the way.

## Install

```bash
brew tap saadel/winktower https://github.com/saadel/winktower
brew install saadel/winktower/winktower
winktower
```

Needs macOS 13 or later (tested on Apple silicon). Homebrew builds the app on your Mac: allow
10 to 20 minutes and about 2.5 GB for build tools, which `brew autoremove` can clear afterwards. Without Homebrew: clone this, install [Rust](https://rustup.rs) and run
`scripts/bundle-mac.sh`.

Then **Connect** your agents in Settings → Agents. This adds hooks to each agent's settings and
saves a `.bak` copy; **Disconnect** removes them. To uninstall, disconnect, run
`brew uninstall winktower` and delete `~/Library/Application Support/Agent Tower`.

Phone app (iPhone; Android is untested): [build it yourself](apps/mobile/README.md).

| Keys | |
|---|---|
| ⌘⇧Y | Open or close the panel, from anywhere |
| ⌘Y / ⌘N | Allow / deny the oldest request |
| ⌥⌘Y | Allow, and don't ask again |
| ⌘E | Show the whole request |
| ⌘1 / ⌘2 | Now / History |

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
