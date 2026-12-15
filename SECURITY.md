# Security

**Allowing a request is running a command.** Whoever can answer for you can run code on your computer.

- The server listens on `127.0.0.1` only. Phones reach it through `tailscale serve`, inside your own
  tailnet. Never use `tailscale funnel`, port forwarding, or raw TCP forwarding: that last one makes
  remote requests look local.
- Every request to the API needs a token. Each phone has its own, made by a code that works once and
  expires after 5 minutes; remove a phone in Settings → Devices.
- The phone asks for Face ID, Touch ID or the passcode before it answers. Notifications have no
  Allow button.
- Notifications pass through Expo and Apple or Google, and include the start of the command or message.
- It can't protect you from a program already running as you, which can read the same files you can.

## Report a problem

Use **Report a vulnerability** on this repository's Security tab, not a public issue.
