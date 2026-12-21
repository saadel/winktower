# Privacy Policy

**Last updated:** December 21, 2026

Winktower is an open-source companion app that lets you review and answer permission requests and questions from coding agents running on your own computer(s).

## No accounts, analytics, or tracking

- Winktower has **no user accounts** and no Winktower-operated backend server.
- We do **not** collect analytics, telemetry, crash reports, or advertising identifiers.
- We do **not** track you across apps or websites, and we do **not** sell or share your data with advertisers or data brokers.

## Data stored on your phone

When you pair your phone with a computer, the following is stored **locally on your device only**:

- Your computer's Tailscale address (e.g. `https://<computer>.<tailnet>.ts.net`).
- A per-device authentication token, stored in the iOS Keychain (or Android Keystore) with `WHEN_UNLOCKED_THIS_DEVICE_ONLY` protection. It is never synced to iCloud or restored to another phone.
- Your preference for the Face ID / Touch ID / passcode lock ("Unlock to answer"), stored locally.

You can remove this data at any time by tapping **Unpair** in Settings on the phone, or revoking the device in Winktower on your computer.

## Network connections

- The app connects directly to the computer(s) you pair with over your own [Tailscale](https://tailscale.com) network.
- Approval requests, session status, and your answers flow directly between your phone and your computer(s). They do not pass through any Winktower server.

## Push notifications

If you enable notifications and pair with a computer:

- Your phone registers an Expo push token with the computer(s) you paired with.
- When an agent needs your attention (or finishes, if enabled), your computer sends a notification containing the **title and up to the first 180 characters** of the command, question, or closing message.
- That notification payload passes through [Expo's push notification service](https://expo.dev) and Apple Push Notification service (APNs) or Google Firebase Cloud Messaging (FCM) to reach your device.
- Notifications contain no answer buttons and cannot approve commands on their own.

You can disable notification categories in Winktower's Settings, or turn off notifications completely in your device's Settings app.

## Biometric unlock

When "Unlock to answer" is enabled (on by default), Face ID, Touch ID, or your device passcode is checked entirely by the operating system on your device. Winktower never receives or stores your biometric data.

## Sample mode

Tapping **Try it with sample requests** runs entirely in your phone's memory. Nothing is saved, sent over the network, or executed.

## Data retention and deletion

Because Winktower operates no central servers, we hold no copy of your data. To delete all data stored by the app, unpair each computer in Settings and uninstall the app. To revoke a phone's access on your computer, remove it in Winktower's **Settings → Devices** (or run `towerd revoke <id>` on a headless server).

## Changes to this policy

Updates to this policy will be committed to this repository.

## Contact

For privacy questions, open an issue at [github.com/saadel/winktower/issues](https://github.com/saadel/winktower/issues).
