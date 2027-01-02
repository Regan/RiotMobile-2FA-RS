# Windows user guide

[Quick start](../README.md#quick-start) · [Installation](#installation) · [Import & Export](#import-and-export) · [Troubleshooting](#troubleshooting) · [Privacy](#privacy-and-storage)

## Installation

Choose either Windows x64 edition from [Releases](https://github.com/Regan/RiotMobile-2FA-RS/releases):

- **Windows Installer (`RiotMobile-2FA-RS-setup.exe`)** *(recommended)* — Installs per-user into `%LOCALAPPDATA%\Programs\RiotMobile-2FA-RS\RiotMobile-2FA-RS.exe` without requiring administrator rights. Creates a Start Menu shortcut with `AppUserModelID` (`regan.riotmobile2fa.rs`) for proper Windows toast branding, offers optional Desktop shortcut and Windows startup tasks, and registers cleanly in Add/Remove Programs. Uninstalling preserves your encrypted vault in `%APPDATA%\RiotMobile-2FA-RS\` by default (with an interactive confirmation defaulting to **No**).
- **Portable (`RiotMobile-2FA-RS-portable.exe`)** — Single standalone executable with no installation step. Keep it in a permanent folder so Windows auto-start (if enabled) stays valid.

**Switching between Portable and Installer:** Both editions read the exact same encrypted vault in `%APPDATA%\RiotMobile-2FA-RS\`. Quit the old copy from the tray menu before starting the other. If you had **Start with Windows** enabled, open **Settings** and click **Fix path** if it notices the moved executable.

## Verify the download

Download either the installer (`RiotMobile-2FA-RS-setup.exe`) or the portable executable (`RiotMobile-2FA-RS-portable.exe`) along with its matching `.sha256` file from the [same release](https://github.com/Regan/RiotMobile-2FA-RS/releases). Open PowerShell in the folder containing both files.

```powershell
# Replace with RiotMobile-2FA-RS-portable.exe if you downloaded the portable build
$file = ".\RiotMobile-2FA-RS-setup.exe"
$actual = (Get-FileHash $file -Algorithm SHA256).Hash
$expected = (Get-Content "$file.sha256" -Raw).Split(' ')[0]
$actual -eq $expected
```

`True` means the executable matches the published checksum. If you see `False`, discard the download and check that you selected both files from the same release. You can also verify official GitHub Build Provenance Attestations with the [GitHub CLI](https://cli.github.com/):

```powershell
gh attestation verify .\RiotMobile-2FA-RS-setup.exe -R Regan/RiotMobile-2FA-RS
```

<a name="import-an-existing-account"></a>

## Import and export

| What you have | Where to go |
| --- | --- |
| An encrypted `.r2fabak` backup | **Import → From File → Browse…**, then enter your passphrase to preview and restore. |
| The original Riot2FA app | **Import → From File**. Review the preview before saving. |
| A `RIOT2FA1-` share code | **Import → Share Code**. Encoded without encryption; may contain only the seed or also Riot session cookies. |
| A Base32 seed or `otpauth://` URL | **Import → Manual Seed**. Generates codes immediately. To add push & QR later, choose **⋮ → Refresh Session (Login)** on the card. |

### Backing up or switching PCs

<img align="right" src="screenshots/export-modal.png" width="245" alt="Export Vault modal showing Encrypted Backup passphrase fields and Riot2FA JSON tab" />

Open **Settings → Export…**:

- **Encrypted Backup (`.r2fabak`)** *(recommended)* — Protects your accounts with a passphrase (Argon2id + AES-256-GCM, up to 10 MiB) so you can safely back up to a USB drive or cloud storage and restore on another PC or after reinstalling Windows. Leave **Include Riot sessions** unchecked for cold backups (6-digit codes work immediately after restore), or check it when moving directly to a new PC.
- **Riot2FA JSON (`accounts.json`)** — Writes unencrypted JSON compatible with `Askin242/RiotGames-Mobile-2FA-Bypass` so you can switch back in bulk. Choose an empty folder (if any Riot2FA files already exist, the app asks before replacing them and rolls back on write errors). Delete the exported JSON once moved. If you also export `fcm_credentials.json`, quit RiotMobile-2FA-RS before starting Riot2FA.

To share a single account, choose **⋮ → Share Account**. You can toggle **Include saved Riot session (Push & QR)** off to generate a seed-only `RIOT2FA1-` code without live session cookies.

<br clear="right" />

### Moving from Riot2FA

<img align="right" src="screenshots/import-modal.png" width="245" alt="Import modal showing From File tab with Skip, Merge, and Add preview rows" />

1. Open **Import → From File** or use the first-run banner. The app reads `%APPDATA%\Riot2FA\accounts.json` without modifying the original files.
2. Review the preview. **Add** creates an account, **Merge** fills in missing or newer data, and **Skip** leaves the account alone. A **Conflict** means the same Riot account ID has a different seed and defaults to **Skip**.
3. To reuse the old push registration, close Riot2FA and select **Migrate push device**. Running both clients with the same registration can disrupt push delivery.
4. Select **Apply & Encrypt**. Account changes are saved first; if push history or device migration fails, the app reports a warning while keeping the saved accounts.

<br clear="right" />

## Organize accounts

Clear the search and drag the six-dot handle beside an account name onto another card. The bright cyan line shows where the card will land. The app saves the order and uses it in the QR account picker too.

**Adding an existing account.** Browser enrollment stops if Riot cannot confirm the account ID or that ID is already saved. Use **⋮ → Refresh Session (Login)** on the existing card instead. For a manual account without a saved Riot ID, use that same action to link its session. You can click **Cancel login** at any time to abort an in-progress browser sign-in immediately.

Imports compare normalized seeds and Riot account IDs. Repeated seeds are skipped. A seed associated with conflicting IDs cannot be merged. Different seeds for one ID require review, including repeats in a single file. **Replace** updates the saved seed; **Keep both** creates another card.

## Daily use

- **Search & keyboard shortcuts** — Press `Ctrl+F` to jump to **Search accounts**, `Enter` to copy the top matching account’s code, or `Esc` / **×** to clear the filter. Text fields support click-and-drag highlighting, double-click select-all, `Ctrl+A`, and `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) undo/redo.
- **Rename** — Use **⋮ → Rename** to edit a card’s display name (`Riot Name#TAG`).
- **Codes & clipboard privacy** — Codes rotate every 30 seconds. Click a revealed code again (or hide the window) to mask it. Copied codes, seeds, and share codes are excluded from Windows Clipboard History (`Win+V`) and Cloud Clipboard, and auto-cleared after 30 seconds if unchanged (configurable in **Settings**).
- **Streamer mode** — Turn on **Settings → Hide window from screen capture** to hide the main window and push prompts from OBS, Discord, and screen recorders, and to replace account names in Windows login toast notifications with a generic message (note: Windows capture exclusion may pause NVIDIA ShadowPlay while active).
- **Scan QR** — Captures a Riot sign-in QR code on screen without triggering NVIDIA ShadowPlay DRM pauses. Choose an account after scanning, or click a card’s QR button to select the account first, then confirm the request.
- **Push prompts** — Appear even while the main window is hidden, with a live 180-second expiry countdown and `Esc` to dismiss. Check the account, time, and location. Choose **Refuse** for an unexpected sign-in, and review this session’s handled prompts under **Settings → Activity**.
- **Tray window** — Anchors above the Windows system tray. Press `Esc` (with no open modal or search filter) or click another app to hide it, then choose **Show** from the tray menu to reopen it. Switching away to copy a share code keeps an open import in progress.
- **Minimize & Close** — **Minimize** sends the app to the taskbar. **Close** hides it to the tray and closes open dialogs. If the tray icon cannot be created, auto-hide is disabled and **Close** exits the app.

## Troubleshooting

<img align="right" src="screenshots/settings-modal.png" width="245" alt="Settings modal showing startup, clipboard auto-clear, streamer mode, and OpenStreetMap privacy toggles" />

**Codes work but push requests never arrive.** Check the [title bar and account label](../README.md#what-the-status-labels-mean) separately. If the title bar says **Push**, try **⋮ → Re-register Push** for one account or **Settings → Re-register all** for all SSO-capable accounts. If the card says **Session expired**, refresh its session first.

**The app warns about a short session after login.** Codes keep working when a session expires. Use **⋮ → Refresh Session (Login)** and select **Stay signed in** in the browser if appropriate for this PC.

**Riot rejects a code.** Check that you selected the right account, then try a fresh code just after the countdown resets. If several accounts fail, check your Windows clock — the main window also warns if it detects a clock skew of 15 seconds or more against live Google/Riot servers.

**The app no longer starts with Windows after a move.** Open **Settings**: if the startup entry points to an old executable path, click **Fix path** to update it.

**Using a different Chromium browser.** Open **Settings → Sign-in Browser → Browse…** to choose Chrome, Edge, Brave, Vivaldi, or another Chromium-based browser executable.

**The vault won’t open.** Check your Windows profile and file permissions. Keep the existing `accounts.dat` file — the app refuses to overwrite an unreadable vault. If only `settings.json` is unreadable, the app uses defaults for that session.

<br clear="right" />

### Updates

The app checks GitHub Releases automatically at startup, or on demand via **Settings → SOFTWARE UPDATES → Check for updates**. Choose **Update now** to start the download; closing the update dialog before launch cancels it.

Installed copies automatically download `RiotMobile-2FA-RS-setup.exe` and run a silent upgrade (preserving your current Windows startup preference, closing the running tray copy cleanly, and relaunching); portable copies download `RiotMobile-2FA-RS-portable.exe` and swap the running binary in place. Every download enforces HTTPS on GitHub Releases and verifies the published `.sha256` checksum before installing.

> **Upgrading from `v0.4.0`:** Earlier `v0.4.0` portable copies prefer the installer when updating in-app. If you are on `v0.4.0` and want to stay portable, quit `v0.4.0` from the tray menu and replace the executable manually with `RiotMobile-2FA-RS-portable.exe` — future updates from `v1.0+` will stay portable automatically.

### Reporting a problem

Choose **Quit** in the tray menu. From the executable’s folder (`%LOCALAPPDATA%\Programs\RiotMobile-2FA-RS` if installed, or your portable folder), run `.\RiotMobile-2FA-RS.exe --debug` (or `.\RiotMobile-2FA-RS-portable.exe --debug`) in PowerShell, or set `$env:RIOT2FA_DEBUG = "1"` before launch. Choose **Open debug log** from the tray menu and review it for personal data before sharing.

Use the [bug report form](https://github.com/Regan/RiotMobile-2FA-RS/issues/new/choose) and include your installation type (Installer or Portable), app version, Windows version, and steps to reproduce. Remove account names, codes, QR images, and credentials from any attachments.

## Privacy and storage

All user data lives in `%APPDATA%\RiotMobile-2FA-RS\`. The Windows Data Protection API (DPAPI, current-user scope) protects both credential vaults. See [SECURITY.md](../SECURITY.md) for the full threat model and vulnerability disclosure policy.

| File | Contents | Storage |
| --- | --- | --- |
| `accounts.dat` | Account names, seeds, Riot IDs, and saved sessions | Windows DPAPI |
| `pending-enrollment.dat` | Temporary crash-recovery copy during new account enrollment (deleted once saved) | Windows DPAPI |
| `fcm_credentials.dat` | Push registration and device keys | Windows DPAPI |
| `fcm_persistent_ids.json` | Up to 256 recent push message IDs | Plain JSON |
| `settings.json` | Preferences and optional custom browser path | Plain JSON |
| `debug.log` | Opt-in, rotating redacted diagnostics | Plain text |

The app generates 6-digit codes locally. Sign-in, push delivery, and update checks communicate over TLS with Riot, Google, and GitHub. When a push or QR request includes coordinates, the app looks up the city via OpenStreetMap’s Nominatim service unless you turn off **Settings → Look up login city via OpenStreetMap**.

Browser sign-in launches a temporary isolated browser profile cleaned up automatically via a Windows Job Object (with stale profile cleanup on startup). After sign-in, Riot session cookies are saved inside the DPAPI vault.
