<div align="center">
  <img src="assets/icon.png" alt="" width="68" height="68" />
  <h1>RiotMobile-2FA-RS</h1>
  <p>Copy Riot 2FA codes, approve push requests, and scan sign-in QR codes from the Windows system tray.</p>
  <p>
    <strong><a href="https://github.com/Regan/RiotMobile-2FA-RS/releases/latest/download/RiotMobile-2FA-RS-setup.exe">Download Installer (x64)</a></strong> ·
    <a href="https://github.com/Regan/RiotMobile-2FA-RS/releases/latest/download/RiotMobile-2FA-RS-portable.exe">Portable (.exe)</a> ·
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

<img align="right" src="docs/screenshots/main-window.png" width="265" alt="Main window with six-dot drag handles, masked and revealed 2FA codes, Copy buttons, countdown rings, and vault count footer" />

On Windows 10 or 11 (x64), choose either download from [Releases](https://github.com/Regan/RiotMobile-2FA-RS/releases):

- **Windows Installer (`RiotMobile-2FA-RS-setup.exe`)** *(recommended)* — Per-user install to `%LOCALAPPDATA%\Programs\RiotMobile-2FA-RS` (no administrator prompt), Start Menu shortcut with native Windows toast branding, optional desktop shortcut and auto-start, and clean Add/Remove Programs uninstall.
- **Portable (`RiotMobile-2FA-RS-portable.exe`)** — Single standalone executable. Save it in a folder you plan to keep and open it directly.

Both editions share the same Windows DPAPI-encrypted vault in `%APPDATA%\RiotMobile-2FA-RS\`, and the built-in updater automatically downloads the matching edition (`-setup.exe` or `-portable.exe`).

Open the app and choose how to add your account:

- **+ Add** — To enroll a new account, enable email MFA on your Riot account first, then complete sign-in in Chrome, Edge, or Brave (or pick another Chromium browser in **Settings**).
- [**Import**](docs/user-guide.md#import-an-existing-account) — Restore an encrypted `.r2fabak` backup, migrate existing Riot2FA accounts, or paste a `RIOT2FA1-` share code or Base32 / `otpauth://` seed.

Click **Copy** to get a six-digit code without revealing it. Hover to peek, or click the code to reveal and copy it. Copied codes, seeds, and share codes are excluded from Windows Clipboard History (`Win+V`) and auto-cleared after 30 seconds by default.

**Want push requests after a restart?** Turn on **Settings → Start with Windows**. Closing the window keeps the app in the tray. Choose **Show** to reopen it or **Quit** to exit.

<br clear="right" />

<a name="features"></a>

## Highlights

- **Fast tray workflow**: Press `Ctrl+F` to search, `Enter` to copy the first matching code, drag the six-dot handle to [reorder accounts](docs/user-guide.md#organize-accounts), and use **⋮ → Rename** to customize labels.
- **Encrypted backups & Riot2FA interop**: Back up your vault to passphrase-encrypted `.r2fabak` files (Argon2id + AES-256-GCM) or export Riot2FA-compatible JSON from **Settings → Export…**, and share accounts with or without Riot session cookies.
- **Privacy & streaming**: Turn on **Settings → Hide window from screen capture** (Streamer mode) to hide accounts and push prompts from OBS and Discord, disable OpenStreetMap city lookups if preferred, and review session push history under **Settings → Activity**.
- **Verified updates**: In-app updates enforce HTTPS on GitHub Releases and verify the published `.sha256` checksum before installing. Release binaries also ship with GitHub Build Provenance Attestations.

## What the status labels mean

The **title bar** shows this PC’s push connection. **Push** means connected, **Syncing** means connecting or reconnecting, and **Offline** means disconnected. The app always generates 6-digit codes offline.

| On an account card | What to do |
| --- | --- |
| **Push · QR** | The account has a saved session and Riot ID. Use the QR button on the card to scan for that account. If push requests stop arriving, try **⋮ → Re-register Push**. |
| **TOTP only** | You can copy 6-digit codes. To enable push and QR, choose **⋮ → Refresh Session (Login)** and sign in to that same account. |
| **Session expired** | Refresh the session from **⋮**. Your existing 2FA code seed stays unchanged. |

> [!IMPORTANT]
> Only approve sign-ins you started. Keep seeds, `.r2fabak` passphrases, and share codes private. A share code can include live Riot session cookies unless you choose **Seed only**.

<a name="migrating-from-riot2fa"></a>
<a name="security--storage"></a>
<a name="building-from-source"></a>

## Help and development

- [User guide & troubleshooting](docs/user-guide.md) · [Import & export](docs/user-guide.md#import-and-export) · [Security policy](SECURITY.md)
- [Build and test](docs/architecture.md#building-from-source) · [Architecture](docs/architecture.md) · [Changelog](CHANGELOG.md) · [Report an issue](https://github.com/Regan/RiotMobile-2FA-RS/issues)

## Credits

[Regan](https://github.com/Regan) maintains this Rust app built with [GPUI](https://www.gpui.rs/) and [gpui-tray](https://github.com/domenkozar/gpui-tray). Thanks to [Askin242 and the original Riot2FA contributors](https://github.com/Askin242/RiotGames-Mobile-2FA-Bypass) for their work on enrollment, codes, push approvals, QR sign-in, and share codes.

Independent project licensed under [MIT](LICENSE). Unaffiliated with Riot Games. Use only with accounts you own and control.
