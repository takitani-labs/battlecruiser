# Battlecruiser Android Privacy Policy

Last updated: December 30, 2026

Battlecruiser for Android (`com.takitanilabs.battlecruiser`) is an open-source client that connects your phone directly to the `battlecruiserd` daemon running on your own computer over your private Tailscale network. Takitani Labs does not operate relay servers, accounts, analytics, advertising, or crash-reporting backends for this app.

## Data collection and sharing

We do not collect, transmit, store, sell, or share any personal or usage data. All network traffic goes directly between your Android device and the computer address you explicitly pair with.

## Permissions and how they are used

- **Camera (`CAMERA`)**: Used only when you open the QR code scanner to pair your phone with your computer. Frames are processed locally on the device using ZXing and are never saved or transmitted.
- **Microphone (`RECORD_AUDIO`)**: Used only while you actively record voice dictation for a prompt. Recorded audio is sent directly to your own paired computer (`battlecruiserd`) for transcription and is never sent to Takitani Labs or third-party servers by this app.
- **Network (`INTERNET`, `ACCESS_NETWORK_STATE`)**: Used to connect over HTTPS and WSS to the computer you pair with and to detect connectivity changes for automatic reconnection.
- **Notifications and background service (`POST_NOTIFICATIONS`, `FOREGROUND_SERVICE`, `FOREGROUND_SERVICE_REMOTE_MESSAGING`, `WAKE_LOCK`)**: Used only when you enable background notifications so the app can keep a direct connection to your computer over Tailscale, alert you when an agent asks for approval or finishes a turn, and send inline replies.

## On-device storage and security

- Pairing credentials (session cookie token and shared secret) are encrypted at rest using the hardware-backed Android Keystore (AES-256-GCM).
- Cached thread lists, transcripts, pictures, unsent drafts, and offline queued messages are stored locally in the app's private storage so the app opens immediately.
- Cloud backups are disabled (`android:allowBackup="false"`).
- Removing a paired host inside the app deletes its credentials and cached data immediately. Uninstalling the app removes all local data permanently.

## Source code and contact

The full source code is public at [https://github.com/takitani-labs/battlecruiser](https://github.com/takitani-labs/battlecruiser).

Questions or privacy requests can be opened at [https://github.com/takitani-labs/battlecruiser/issues](https://github.com/takitani-labs/battlecruiser/issues) or sent to andre.takitani@gmail.com.
