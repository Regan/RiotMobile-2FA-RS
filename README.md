<div align="center">
  <img src="assets/icon.png" alt="" width="68" height="68" />
  <h1>RiotMobile-2FA-RS</h1>
  <p>Copy Riot 2FA codes, review push requests, and scan sign-in QR codes from the Windows system tray.</p>
  <p>
    <strong><a href="https://github.com/Regan/RiotMobile-2FA-RS/releases/latest/download/RiotMobile-2FA-RS.exe">Download for Windows x64</a></strong> ·
    <a href="docs/user-guide.md#verify-the-download">Verify download</a> ·
    <a href="https://github.com/Regan/RiotMobile-2FA-RS/releases">All releases</a>
  </p>
  <p>
    <a href="https://github.com/Regan/RiotMobile-2FA-RS/actions/workflows/ci.yml"><img src="https://github.com/Regan/RiotMobile-2FA-RS/actions/workflows/ci.yml/badge.svg" alt="Windows CI" /></a>
    <a href="CHANGELOG.md"><img src="https://img.shields.io/github/v/release/Regan/RiotMobile-2FA-RS?style=flat&amp;color=5ce1e6" alt="Latest release and changelog" /></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-green" alt="MIT license" /></a>
  </p>
</div>

<a name="installation"></a>
<a name="screenshots"></a>

## Quick start

<img align="right" src="docs/screenshots/main-window.png" width="265" alt="Account cards with masked codes, Copy buttons, and countdown rings" />

On Windows 10 or 11 (x64), save `RiotMobile-2FA-RS.exe` in a folder you plan to keep. Open it and choose how to add your account.

- **+ Add** — To enroll a new account, enable email MFA on your Riot account first. Then complete sign-in in Chrome, Edge, or Brave.
- [**Import**](docs/user-guide.md#import-an-existing-account) — Bring over existing Riot2FA accounts, a share code, or a manual seed.

Click **Copy** to get a six-digit code without revealing it. Hover to peek, or click the code to reveal and copy it. If the ring is almost empty, wait for the next code.

**Want push requests after a restart?** Turn on **Settings → Start with Windows**. Closing the window keeps the app in the tray. Choose **Show** to reopen it or **Quit** to exit.

<br clear="right" />

<a name="features"></a>

Drag the six-dot handle to [reorder accounts](docs/user-guide.md#organize-accounts).

## What the status labels mean

The **title bar** shows this PC’s push connection. **Push** means connected, **Syncing** means connecting or reconnecting, and **Offline** means disconnected. The app can still generate codes offline.

| On an account card | What to do |
| --- | --- |
| **Push · QR** | The account has a saved session and Riot ID. Use the QR button on the card to scan for that account. If push requests are missing, try **⋮ → Re-register Push**. |
| **TOTP only** | You can copy codes. To set up push and QR, choose **⋮ → Refresh Session (Login)** and sign in to that same account. |
| **Session expired** | Refresh the session from **⋮**. Your existing code seed stays the same. |

> [!IMPORTANT]
> Only approve sign-ins you started. Keep seeds and share codes private. A share code can include session cookies and an access token.

<a name="migrating-from-riot2fa"></a>
<a name="security--storage"></a>
<a name="building-from-source"></a>

## Help and development

- [Import from Riot2FA](docs/user-guide.md#import-an-existing-account) · [Troubleshooting](docs/user-guide.md#troubleshooting) · [Privacy and storage](docs/user-guide.md#privacy-and-storage)
- [Build and test](docs/architecture.md#building-from-source) · [Architecture](docs/architecture.md) · [Changelog](CHANGELOG.md) · [Report an issue](https://github.com/Regan/RiotMobile-2FA-RS/issues)

## Credits

[Regan](https://github.com/Regan) maintains this Rust app built with [GPUI](https://www.gpui.rs/) and [gpui-tray](https://github.com/domenkozar/gpui-tray). Thanks to [Askin242 and the original Riot2FA contributors](https://github.com/Askin242/RiotGames-Mobile-2FA-Bypass) for their work on enrollment, codes, push approvals, QR sign-in, and share codes.

Independent project licensed under [MIT](LICENSE). Unaffiliated with Riot Games. Use only with accounts you own and control.
