# App Store Connect Submission Kit

Ready-to-paste copy and checklist for submitting **Winktower** (`dev.agenttower.mobile`, `ascAppId: 6847842274`) from TestFlight to the App Store.

## Listing Copy

- **Name:** `Winktower`
- **Subtitle (≤ 30 chars):** `Answer coding agents remotely`
- **Promotional Text (≤ 170 chars):**
  `Approve commands, answer agent questions, and check which coding sessions are working—from your iPhone, over your own Tailscale network. No account required.`
- **Primary Category:** `Developer Tools`
- **Secondary Category:** `Utilities`
- **Keywords (≤ 100 chars, comma-separated):**
  `coding,agents,claude,codex,opencode,terminal,developer,permissions,tailscale,approvals,ai`
- **Support URL:** `https://github.com/saadel/winktower/issues`
- **Marketing URL:** `https://github.com/saadel/winktower`
- **Privacy Policy URL:** `https://github.com/saadel/winktower/blob/main/PRIVACY.md`
  *(Be sure `PRIVACY.md` is pushed to `main` before submitting so the link resolves.)*

### Description

> See what your coding agents are doing and answer them from your phone.
>
> Coding agents frequently pause to ask permission, ask a question, or finish a turn while you're away from your desk. Winktower brings your sessions into one place so you can stay in the loop and respond in seconds.
>
> **What you can do**
> - View active, waiting, and finished sessions across your paired computers
> - Allow or deny permission requests (with an optional reason)
> - Answer agent questions and review full request details before approving
> - Get push notifications when an agent needs you or finishes a turn
> - Protect every answer with Face ID, Touch ID, or your device passcode (on by default)
> - Pair one phone with multiple computers (your Mac plus headless servers/VPS via `towerd`)
>
> **Private by design**
> - No Winktower account, analytics, or tracking
> - Connects directly to your own computer(s) over your Tailscale network
> - Revocable per-device tokens stored in the iOS Keychain (this device only)
> - Open source (MIT license): github.com/saadel/winktower
>
> **Supported agents**
> Claude Code, Codex, OpenCode, and Antigravity (via the Winktower Mac app or `towerd`).
>
> **No computer handy?**
> Tap **Try it with sample requests** on the first screen to explore the app immediately with in-memory demo data.

### What's New (1.0.0)

> Initial App Store release of Winktower for iPhone. View sessions, review and answer coding agent requests over Tailscale, pair multiple computers, and lock approvals with Face ID.

## App Review Notes

Paste into **App Review Information → Notes**:

> Winktower is a companion app for the open-source Winktower Mac menu-bar app and `towerd` Linux daemon (https://github.com/saadel/winktower). In normal use, the phone pairs with the user's own computer over their private Tailscale network (HTTPS, single-use 6-digit pairing code).
>
> **How to test without a paired computer:**
> 1. Launch Winktower.
> 2. On the first screen ("Pair a computer"), tap **"Try it with sample requests"** at the bottom.
> 3. This loads an in-memory demo with sample permission requests, a code edit diff, a question from an agent, and active sessions. Nothing is saved, sent over the network, or executed.
> 4. You can tap any request to view full details, allow/deny it (with a reason), answer the question, and inspect Settings.
>
> **Permissions used:**
> - **Face ID / Local Authentication:** optional lock before answering a request (on by default; can be toggled in Settings). In sample mode, devices without a passcode can still test answers.
> - **Notifications:** optional alerts when an agent requests permission, asks a question, or finishes a turn. Notification previews are sent via Expo Push / APNs and do not contain approval action buttons.
>
> No account or login credentials are required.

## App Privacy (Nutrition Label)

- **Data Used to Track You:** None
- **Data Linked to You:** None
- **Data Not Linked to You:**
  - Consider declaring **Device ID** (push token sent to the user's own paired computer for **App Functionality**) and **User Content** / **Other Data** only if you want to be conservative about the up-to-180-character push notification preview that transits Expo Push / APNs. Winktower itself operates no server and does not collect or store this data.
- **Third-Party SDKs / Analytics:** None (Expo Push / APNs only for user-requested notifications).

## Pre-Submission Checklist

- [ ] Commit and push `PRIVACY.md` to `main` so the Privacy Policy URL is live.
- [ ] Decide whether to keep `supportsTablet: true` in `apps/mobile/app.json`.
  - If `true`: verify iPad layout and upload required iPad screenshots in App Store Connect.
  - If iPhone-only for 1.0: set `"supportsTablet": false` before building.
- [ ] Upload current iPhone App Store screenshots (e.g. pairing/sample entry, requests list with agent cards, full request detail, question form, Settings).
- [ ] Confirm Age Rating, Content Rights, and Pricing (Free) in App Store Connect.
- [ ] Build & submit the latest commit to TestFlight/ASC:
  ```bash
  cd apps/mobile
  npx eas-cli@latest build --profile production -p ios --auto-submit
  ```
- [ ] Select the new build in App Store Connect, attach the listing copy and App Review Notes above, and submit for review.
