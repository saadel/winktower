# Winktower mobile

Answer your coding agents' permission requests from your phone. The Mac's tray app stays in
charge; this is a remote control for it. iOS and Android (Expo, expo-router).

**No Mac at hand?** Press *Try it with sample requests* on the first screen. It's a pretend Mac in
the phone's memory (`src/sample.ts`): nothing is saved, sent or run.

## Set up

On the Mac, open Winktower → Settings → Devices. It checks Tailscale and shows the next step:
install it, turn it on, or let your phone reach this Mac. Then press *Pair a phone* and scan the code
with the phone's camera. The phone needs Tailscale too, signed in to the same account.

Codes work once, last 5 minutes and die after 5 wrong guesses.

By hand, "let your phone reach this Mac" is `tailscale serve --bg http://127.0.0.1:47821`, which makes
it `https://<mac>.<tailnet>.ts.net` for your tailnet only. Undo it with `tailscale serve --https=443 off`.
**Never** use `tailscale funnel` (public internet) or `tailscale serve --tcp` /
`--tls-terminated-tcp` (raw forwarding makes remote requests look local and skips authentication).

A server or other headless machine runs `towerd` instead of the app. With `towerd serve` running
and the same `tailscale serve` line done there, `towerd pair` prints a code and a QR code to scan.

One phone can pair with several computers, say your Mac and a VPS. It shows every one's requests
and sessions together, each labelled with its computer's name. Settings unpairs them one by one.

To list or revoke devices on a headless machine, run `towerd devices` or `towerd revoke <id>`. (With curl, the token lives in `~/.local/share/agent-tower` on Linux:)

```bash
AUTH="Authorization: Bearer $(cat ~/Library/Application\ Support/Agent\ Tower/api-token)"
curl -s -H "$AUTH" http://127.0.0.1:47821/api/devices
curl -s -X DELETE -H "$AUTH" http://127.0.0.1:47821/api/devices/<id>   # revoke
```

## Build

Push and Face ID need your own build; Expo Go can do neither fully.

First make the project yours. In `app.json`, remove `owner` and `extra.eas`, and change
`ios.bundleIdentifier` and `android.package` to ids of your own. In `eas.json`, remove `submit`.

```bash
npm install
npx eas-cli@latest login
npx eas-cli@latest init                                   # writes the project id push needs
npx eas-cli@latest build --profile development -p ios     # dev client; then: npx expo start
npx eas-cli@latest build --profile preview -p ios         # standalone internal build
```

Use `-p android` for Android (push there also needs
[FCM credentials](https://docs.expo.dev/push-notifications/fcm-credentials/)). iOS internal
builds need an Apple Developer account and a registered device (`eas device:create`).

TestFlight (build numbers count up on EAS; the first submit asks for your Apple ID and creates
the App Store Connect app, then add its `ascAppId` to `submit.production.ios` in `eas.json`):

```bash
npx eas-cli@latest build --profile production -p ios --auto-submit
```

Icons and splash come from `apps/bar/assets/AppIcon.svg`: `scripts/mobile-icons.sh`.

Checks: `npm run typecheck && npm run lint`.

## Links

| Link | Opens |
|---|---|
| `winktower://pair?url=<https url>&code=<code>` | Pairing form, filled in. Nothing is sent until you press Pair. |
| `winktower://approval/<id>` | One request (what tapping a push does). Never answers it. |

## Security model

Approving a request runs a command on your Mac, so a device token is as sensitive as SSH access.

- **Network:** the tower listens on `127.0.0.1` only. `tailscale serve` is the only way in.
- **Auth:** every remote request needs a per-device bearer token; only `POST /api/pair` doesn't.
  The Mac stores a SHA-256 of it (`devices.json`, owner-only); the phone keeps it in the
  Keychain/Keystore, this device only. Remote devices can't post hooks or start a pairing.
- **Revoke:** Settings → Devices on the Mac (takes effect at once, open streams included), or
  *Unpair* on the phone.
- **Unlock:** Face ID / Touch ID / passcode before Allow, Allow always, Deny and Ask (on by
  default). This is a check in the app against someone holding your unlocked phone; the Mac
  trusts the token.
- **Push:** the title and the first 180 characters of the command, question or the agent's closing
  message pass through Expo and
  Apple/Google, and can show on the lock screen (iOS: Settings → Notifications → Show Previews →
  When Unlocked). There are no answer buttons on the notification.
- **On the Mac:** local scripts need the token in `api-token` (owner-only) too. Programs running
  as you can read that file, so it doesn't protect against malware already on the Mac.
