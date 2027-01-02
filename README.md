<div align="center">
  <img src="assets/icon.png" alt="" width="68" height="68" />
  <h1>RiotMobile-2FA-RS</h1>
  <p>Copy Riot 2FA codes, review push requests, and scan sign-in QR codes from the Windows system tray.</p>
  <p>
    <strong><a href="https://github.com/Regan/RiotMobile-2FA-RS/releases/latest">Download for Windows x64</a></strong> ·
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

On Windows 10 or 11 (x64), choose either download from [Releases](https://github.com/Regan/RiotMobile-2FA-RS/releases):

- **Windows Installer (`RiotMobile-2FA-RS-setup.exe`)** *(recommended)* — Per-user install to `%LOCALAPPDATA%\Programs\RiotMobile-2FA-RS` (no administrator prompt), Start Menu shortcut with native Windows toast branding, optional desktop shortcut and auto-start, and clean Add/Remove Programs uninstall.
- **Portable (`RiotMobile-2FA-RS-portable.exe`)** — Single standalone executable. Save it in a folder you plan to keep and open it directly.

Both editions share the same DPAPI-encrypted vault in `%APPDATA%\RiotMobile-2FA-RS\`, and the built-in updater automatically matches whichever edition you run.

Open the app and choose how to add your account:

- **+ Add** — To enroll a new account, enable email MFA on your Riot account first. Then complete sign-in in Chrome, Edge, or Brave (or choose another Chromium browser in **Settings**).
- [**Import**](docs/user-guide.md#import-an-existing-account) — Restore an encrypted `.r2fabak` backup, migrate existing Riot2FA accounts, or paste a share code or manual seed.

Click **Copy** to get a six-digit code without revealing it. Hover to peek, or click the code to reveal and copy it. Copied secrets are excluded from Windows Clipboard History and auto-cleared after 30 seconds by default.

**Want push requests after a restart?** Turn on **Settings → Start with Windows**. Closing the window keeps the app in the tray. Choose **Show** to reopen it or **Quit** to exit.

<br clear="right" />

<a name="features"></a>

## Highlights

- **Fast tray workflow**: `Ctrl+F` to search, `Enter` to copy the top match, drag the six-dot handle to [reorder accounts](docs/user-guide.md#organize-accounts), and **⋮ → Rename** to customize names.
- **Encrypted backups & Riot2FA export**: Back up your vault to passphrase-encrypted `.r2fabak` files (Argon2id + AES-256-GCM) or export Riot2FA-compatible JSON from **Settings → Export…**.
- **Privacy & streaming**: Enable **Settings → Hide window from screen capture** (Streamer mode) to hide accounts and push prompts from OBS/Discord, toggle OpenStreetMap city lookups, and review handled prompts under **Settings → Activity**.
- **Signed-hash updates**: In-app updates check GitHub Releases over HTTPS and verify the published `.sha256` checksum before installing.

## What the status labels mean

The **title bar** shows this PC’s push connection. **Push** means connected, **Syncing** means connecting or reconnecting, and **Offline** means disconnected. The app can still generate codes offline.

| On an account card | What to do |
| --- | --- |
| **Push · QR** | The account has a saved session and Riot ID. Use the QR button on the card to scan for that account. If push requests are missing, try **⋮ → Re-register Push**. |
| **TOTP only** | You can copy codes. To set up push and QR, choose **⋮ → Refresh Session (Login)** and sign in to that same account. |
| **Session expired** | Refresh the session from **⋮**. Your existing code seed stays the same. |

> [!IMPORTANT]
> Only approve sign-ins you started. Keep seeds, `.r2fabak` passphrases, and share codes private. A share code can include session cookies and an access token.

<a name="migrating-from-riot2fa"></a>
<a name="security--storage"></a>
<a name="building-from-source"></a>

## Help and development

- [User guide & troubleshooting](docs/user-guide.md) · [Import & export](docs/user-guide.md#import-and-export) · [Security policy](SECURITY.md)
- [Build and test](docs/architecture.md#building-from-source) · [Architecture](docs/architecture.md) · [Changelog](CHANGELOG.md) · [Report an issue](https://github.com/Regan/RiotMobile-2FA-RS/issues)

## Credits

[Regan](https://github.com/Regan) maintains this Rust app built with [GPUI](https://www.gpui.rs/) and [gpui-tray](https://github.com/domenkozar/gpui-tray). Thanks to [Askin242 and the original Riot2FA contributors](https://github.com/Askin242/RiotGames-Mobile-2FA-Bypass) for their work on enrollment, codes, push approvals, QR sign-in, and share codes.

Independent project licensed under [MIT](LICENSE). Unaffiliated with Riot Games. Use only with accounts you own and control.
