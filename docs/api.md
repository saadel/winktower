# HTTP API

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
