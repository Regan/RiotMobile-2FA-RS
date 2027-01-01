<div align="center">
  <img src="assets/icon.png" alt="RiotMobile-2FA-RS Logo" width="88" height="88" />
  <h1>RiotMobile-2FA-RS</h1>
  <p>
    <strong>A Windows desktop client for Riot Mobile 2FA, written in Rust with GPUI.</strong>
  </p>
  <p>
    <a href="https://github.com/Regan">Regan</a> maintains this Rust rewrite independently.
    See the <a href="#credits">credits</a> for the original project and contributors.
  </p>

  <p>
    <a href="https://github.com/Regan/RiotMobile-2FA-RS/actions/workflows/ci.yml">
      <img src="https://github.com/Regan/RiotMobile-2FA-RS/actions/workflows/ci.yml/badge.svg" alt="CI" />
    </a>
    <a href="https://github.com/Regan/RiotMobile-2FA-RS/releases">
      <img src="https://img.shields.io/github/v/release/Regan/RiotMobile-2FA-RS?include_prereleases&style=flat&color=5ce1e6" alt="Release" />
    </a>
    <img src="https://img.shields.io/badge/platform-Windows%20x64-0078D6?style=flat" alt="Windows x64" />
    <img src="https://img.shields.io/badge/Rust-GPUI%200.3-DEA584?style=flat&logo=rust&logoColor=white" alt="Rust + GPUI" />
    <a href="LICENSE">
      <img src="https://img.shields.io/badge/license-MIT-green?style=flat" alt="MIT License" />
    </a>
  </p>

  <p>
    <a href="#screenshots">Screenshots</a> ·
    <a href="#features">Features</a> ·
    <a href="#installation">Installation</a> ·
    <a href="#migrating-from-riot2fa">Migrating from Riot2FA</a> ·
    <a href="#security--storage">Security</a> ·
    <a href="#building-from-source">Building</a> ·
    <a href="CHANGELOG.md">Changelog</a> ·
    <a href="#credits">Credits</a>
  </p>
</div>

---

## Screenshots

<p align="center">
  <table>
    <tr>
      <td align="center" width="33%">
        <img src="docs/screenshots/main-window.png" alt="Tray Companion main window with revealed and masked 2FA codes" width="270" />
        <br />
        <sub><strong>Tray Companion UI</strong><br />Hover to peek, click to reveal &amp; copy</sub>
      </td>
      <td align="center" width="33%">
        <img src="docs/screenshots/import-modal.png" alt="Import modal showing diff preview from Riot2FA" width="270" />
        <br />
        <sub><strong>Riot2FA Migration</strong><br />Non-destructive diff preview &amp; DPAPI encryption</sub>
      </td>
      <td align="center" width="33%">
        <img src="docs/screenshots/settings-modal.png" alt="Settings modal with Windows auto-start and push repair" width="270" />
        <br />
        <sub><strong>Settings &amp; Push Repair</strong><br />Auto-start minimized to tray &amp; 1-click re-register</sub>
      </td>
    </tr>
  </table>
</p>

---

## Features

| Capability | Details |
| --- | --- |
| **Native Rust + GPUI Tray Companion** | Compact fixed-size `420 × 520 px` DirectX 11 flyout anchored above your Windows system tray. Instant startup, low memory footprint, visible interactive scrollbar, and quick account filter. |
| **Privacy-First 2FA Codes** | 6-digit RFC 6238 HMAC-SHA256 TOTP codes stay masked (`••• •••`) by default. Hover the code box to peek, click to pin &amp; automatically copy to your clipboard, or click again to hide. |
| **Real-Time Push Approvals** | Pure-Rust FCM/MCS TLS listener (`mtalk.google.com:5228`) with pure-Rust `aesgcm` HTTP-ECE decryption, automatic reconnect, reverse-geocoded login locations, 12-hour AM/PM timestamps, and always-on-top **Allow / Refuse** prompts even while minimized to tray. |
| **1-Click Push Repair &amp; Session Refresh** | Re-register push notifications for all accounts from **Settings → Re-register all**, or refresh an expired/TOTP-only account via **`⋮ → Refresh Session (Login)`** without disabling 2FA or changing your seed. |
| **Fast On-Screen QR Sign-In** | Frameless transparent overlay (`WDA_EXCLUDEFROMCAPTURE`) with Win32 `BitBlt` screen capture and pure-Rust `rqrr` decoding, plus direct per-card QR buttons to skip the account picker. |
| **Zero-Bundle Browser Login** | Launches your installed Chrome, Edge, or Brave in a clean isolated profile and passively observes browser-level CDP cookies—no ~200 MB bundled Chromium runtime and no page script injection. |
| **Encrypted At-Rest Vault (DPAPI)** | Secrets, SSO cookies, and FCM push keys are encrypted with Windows DPAPI (`CryptProtectData`), bound to your Windows user account, zeroized in memory, and written atomically. |
| **Seamless Riot2FA Import &amp; Share Codes** | Auto-detects `%APPDATA%\Riot2FA\` (read-only) with a pre-import diff (`+ Add`, `↑ Merge`, `= Skip`, `⚠ Conflict`), supports bidirectional `RIOT2FA1-...` share codes, and manual Base32 / `otpauth://` entry. |
| **Windows Integration &amp; Auto-Updates** | Single-instance Named Mutex + Named Pipe wakeup, optional **Start with Windows (minimized to tray)**, and SHA-256 verified updates from GitHub Releases. |

---

## Requirements

- **Windows 10 or Windows 11 (x64)**
- **Google Chrome, Microsoft Edge, or Brave** installed (used only during interactive Riot sign-in)
- **Email-based 2FA must already be enabled** on your Riot account before enrolling Riot Mobile 2FA

---

## Installation

### Prebuilt Binary (Recommended)

1. Download the latest `RiotMobile-2FA-RS.exe` from [**GitHub Releases**](https://github.com/Regan/RiotMobile-2FA-RS/releases).
2. Place it in a permanent folder (for example `C:\Tools\RiotMobile-2FA-RS\`) and launch it.
3. *(Optional)* Open **Settings (`⚙`)** and enable **Start with Windows (minimized to tray)** so push login approvals are always ready in the background.

### Quick Usage Tips

- **Reveal &amp; Copy:** Hover any code field (`••• •••`) to peek, or click it to keep it shown and copy the 6-digit code to your clipboard. Click again to hide.
- **Minimize vs. Close:** Click **`—`** to minimize to the taskbar, or **`✕`** to hide to the system tray (push notifications remain active in the tray).
- **Direct QR Sign-In:** Click the **`▣`** icon on a specific account card to scan a Riot Client QR code directly for that account, or use **`▣ Scan QR`** in the bottom bar.
- **Fix Missing Push Notifications:** Open **`⚙` → `Re-register all`** to re-register this PC as the active push device for all accounts with valid sessions. For expired or TOTP-only accounts, use **`⋮ → Refresh Session (Login)`**.

---

## Migrating from Riot2FA

If you previously used [`Askin242/RiotGames-Mobile-2FA-Bypass`](https://github.com/Askin242/RiotGames-Mobile-2FA-Bypass):

1. Open **RiotMobile-2FA-RS** and click **Import** (or use the first-run detection banner).
2. The **From Riot2FA** tab automatically inspects `%APPDATA%\Riot2FA\accounts.json` **read-only**—your original Python files are never modified or deleted.
3. Review the per-account diff (`+ Add`, `↑ Merge`, `= Skip`, `⚠ Conflict`) and optionally enable **Migrate push device (`fcm_credentials.json`)** if you want to move your existing FCM registration over.
4. Click **Apply &amp; Encrypt** to store everything in your DPAPI-encrypted vault.

> **Tip:** If you migrate `fcm_credentials.json`, close the old Python app so both apps don't compete for the same FCM push stream.

---

## Security &amp; Storage

All data is stored under `%APPDATA%\RiotMobile-2FA-RS\` and written atomically (temp file → `sync_all` → rename):

| File | Protection | Contents |
| --- | --- | --- |
| `accounts.dat` | **Windows DPAPI** (`R2FA\x01` envelope) | Riot account names, Base32 TOTP seeds, PUUIDs, SSO cookies, and access tokens |
| `fcm_credentials.dat` | **Windows DPAPI** (`R2FA\x01` envelope) | GCM/FCM registration tokens and P-256 push decryption keys |
| `fcm_persistent_ids.json` | Plain JSON (non-secret) | Bounded queue (last 256) of acknowledged push message IDs |
| `settings.json` | Plain JSON (non-secret) | UI preferences and optional custom browser path |
| `debug.log` | Opt-in only (`--debug` or `RIOT2FA_DEBUG=1`) | Rotating diagnostic log with secrets redacted |

- **No plaintext secrets on disk:** DPAPI ties encryption to your Windows user profile (`CRYPTPROTECT_UI_FORBIDDEN`) with application-scoped entropy.
- **Memory hygiene:** Decrypted JSON buffers and sensitive material are wrapped in `zeroize::Zeroizing`.
- When a release includes a matching `.sha256` file, the updater stops if it cannot read or verify the checksum. Releases without a checksum skip verification.

---

## Architecture

The Windows entry point in `src/main.rs` creates the runtime, opens the vault, and passes the live dependencies to GPUI.

| Module | Responsibility |
| --- | --- |
| `core` | Account models, TOTP, import planning, serialization, and encrypted storage |
| `services` | Account edits, session refresh, login, QR requests, push repair, migration, and staged updates |
| `net` | HTTP clients, browser integration, push transport, and release downloads |
| `platform` | Native Windows integration |
| `ui` | GPUI views, input, dialogs, and background task coordination |

Account keys exist only while a vault is open. Each key combines an ID with a revision. Background tasks return their original key so `Accounts` can reject results for removed or edited rows. A new seed gets a new ID. Import previews also record the vault generation because their plans refer to list positions. Keys and revisions never enter the encrypted file or share codes.

## Building from Source

### Prerequisites

- [Rust](https://rustup.rs/) (stable, `x86_64-pc-windows-msvc` or `x86_64-pc-windows-gnu`)
- Windows 10/11 SDK / DirectX 11 runtime (included with Windows)

### Build &amp; Test

```powershell
# Run the Windows CI checks. Tests use DPAPI and local HTTP servers.
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo check --locked --all-targets

# Build optimized release binary
cargo build --release --locked
```

The standalone executable is output to `target\release\RiotMobile-2FA-RS.exe`.

### Debug Logging

```powershell
.\target\release\RiotMobile-2FA-RS.exe --debug
# or
$env:RIOT2FA_DEBUG = "1"
.\target\release\RiotMobile-2FA-RS.exe
```

Logs are written to `%APPDATA%\RiotMobile-2FA-RS\debug.log`.

---

## Credits

- **Original Project:** Full credit to [**Askin242**](https://github.com/Askin242) and contributors for [**Askin242/RiotGames-Mobile-2FA-Bypass**](https://github.com/Askin242/RiotGames-Mobile-2FA-Bypass), whose reverse-engineering of Riot Mobile's 2FA enrollment, HMAC-SHA256 TOTP, FCM push approval, QR sign-in, and `RIOT2FA1-` share-code protocol made this Rust port possible.
- **UI Framework:** Built with [GPUI](https://www.gpui.rs/) (`0.3.0`) and [`gpui-tray`](https://github.com/domenkozar/gpui-tray).

---

## Disclaimer &amp; License

This project is an independent open-source tool and is **not affiliated with, endorsed by, or supported by Riot Games, Inc.** Only use this application with Riot accounts that you own and control.

Licensed under the **MIT License** — see [LICENSE](LICENSE) for details.
