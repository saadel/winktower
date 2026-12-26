# HTTP API

Listens on `127.0.0.1:47821` (HTTP, for local hooks and `tailscale serve`) and, when enabled, on
`0.0.0.0:47822` (HTTPS with a persisted self-signed TLS certificate, SANs covering the LAN IP,
Tailscale IP, and `.local` hostname). Every `/api` route needs `Authorization: Bearer <token>`
(401 otherwise), except `POST /api/pair` and `POST /pair/exchange`, which take a single-use
pairing secret. Hooks and `/health` need no token. The tray app talks to the core directly and
needs none.

- **Local** (loopback `Host`, no proxy headers): the token in
  `~/Library/Application Support/Agent Tower/api-token`, created on first start, owner-only.
  `towerd` prints curl commands that read it.
- **Remote** (over pinned LAN TLS or `tailscale serve`, `Host` must match `*.ts.net` or a detected
  LAN IP/hostname): a device token. Hooks, pairing requests and debug routes are refused (403), and
  the local token doesn't work.
- Any other `Host` gets 403, which also blocks DNS rebinding.

| Route | |
|---|---|
| `POST /hooks/{agent}` | Local. Agent hooks (`claude`, `codex`, `opencode`, `antigravity`, `hermes`). Returns at once, or holds a permission request until decided. |
| `GET /api/state` | `{ sessions, approvals, history }`; approvals carry `always_label`. Phones get an empty `history` |
| `POST /api/approvals/{id}` | `{"behavior":"allow"}`, `"allow_always"`, `"ask"`, `{"behavior":"deny","message":"…"}`, or for a question `{"behavior":"answer","answers":{"<question>":"<label, label or text>"}}`. 404 if no longer pending or a question is left open |
| `GET /api/events` | Server-sent events: `changed` (full snapshot), `approval_requested` and `finished` |
| `GET /api/info` | Local token only. `{name, lan, lan_enabled, fp}` |
| `POST /api/pair/ephemeral` | Local token only. `{name?, ts?}` → `{token, expires_at, uri, name, ts, lan, fp}` (single-use, 3-min TTL) |
| `POST /pair/exchange` | `{tok, name?}` → `{device_id, token, name}`. `409 Conflict` if already redeemed, `410 Gone` if expired, `401 Unauthorized` if invalid |
| `POST /api/pair/request` | Local token only (legacy). `{name?}` → `{pairing_code, expires_at}` |
| `POST /api/pair` | Legacy 6-digit flow. `{pairing_code, name}` → `{device_id, token}` |
| `GET /api/devices` | Paired devices |
| `DELETE /api/devices/{id}` | Revoke: with the local token, or a device itself |
| `POST /api/devices/{id}/push-token` | A device only: `{expo_push_token}` (empty to stop) |
| `POST /api/devices/{id}/notify` | A device only: `{requests, questions, finished}`, each true or false |

The token stops other users, browsers and sandboxed apps. It can't stop a program running as
you: that can read the token file, or edit your agents' settings directly.
