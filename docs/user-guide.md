# Windows user guide

[Quick start](../README.md#quick-start) · [Import & Export](#import-and-export) · [Troubleshooting](#troubleshooting) · [Privacy](#privacy-and-storage)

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
| A `RIOT2FA1-` export | **Import → Share Code**. The export includes the seed and optionally session data. It is encoded without encryption. |
| A Base32 seed or `otpauth://` URL | **Import → Manual Seed**. You can generate codes immediately. To add a saved session, choose **⋮ → Refresh Session (Login)** on the imported card. |

### Backing up or switching PCs

Open **Settings → Export…**:

- **Encrypted Backup (`.r2fabak`)** *(recommended)* — Protects your accounts with a passphrase (Argon2id + AES-256-GCM) so you can safely back up to a USB drive or cloud storage and restore on another PC or after reinstalling Windows. Leave **Include Riot sessions** unchecked for cold backups (6-digit codes work immediately after restore), or check it when moving directly to a new PC.
- **Riot2FA JSON (`accounts.json`)** — Writes unencrypted JSON compatible with `Askin242/RiotGames-Mobile-2FA-Bypass` so you can switch back in bulk. Delete the exported JSON once moved. If you also export `fcm_credentials.json`, quit RiotMobile-2FA-RS before starting Riot2FA.

### Moving from Riot2FA

<img align="right" src="screenshots/import-modal.png" width="245" alt="Import preview with a duplicate, a merge, and a new account" />

1. Open **Import → From File** or use the first-run banner. The app reads `%APPDATA%\Riot2FA\accounts.json` without changing the original files.
2. Review the preview. **Add** creates an account, **Merge** fills in missing or newer data, and **Skip** leaves the account alone. A **Conflict** means the same Riot account ID has a different seed. The default is to skip it.
3. To reuse the old push registration, close the old app and select **Migrate push device**. Running both clients with the same registration can disrupt push delivery.
4. Select **Apply & Encrypt**. Account changes are saved first. If push history or device migration fails, the app reports a warning and keeps the saved accounts.

<br clear="right" />

## Organize accounts

Clear the search and drag the six-dot handle beside a name onto another card. The bright line shows where the card will land. The app saves the order and uses it in the QR account picker too.

**Adding an existing account.** Browser enrollment stops if Riot cannot confirm the account ID or that ID is already saved. Use **Refresh Session (Login)** on the existing card. For a manual account without a saved Riot ID, use that same action to link its session. The app cannot identify it by name alone.

Imports compare normalized seeds and Riot account IDs. Repeated seeds are skipped. A seed associated with conflicting IDs cannot be merged. Different seeds for one ID require review, including repeats in a single file. **Replace** changes the saved seed. **Keep both** creates another card.

## Daily use

- **Search accounts** filters by name. Press `Ctrl+F` to jump to search, press `Enter` to copy the first matching account’s code, click outside the field to keep the filter, or press `Esc` / click **×** to clear it.
- **Rename** — Use **⋮ → Rename** to edit a card’s display name.
- **Codes** change every 30 seconds. Click a revealed code again to unpin it. Hiding the window in the tray also clears pins. Copied codes, seeds, and share codes are excluded from Windows Clipboard History (`Win+V`) and auto-cleared after 30 seconds when enabled in **Settings**.
- **Streamer mode** — Turn on **Settings → Hide window from screen capture** to hide both the main window and push prompts from OBS, Discord, and screen recorders.
- **Scan QR** scans a Riot sign-in code displayed on your screen. Choose an account after scanning, or start from a card’s QR button to select the account first. Review the request before confirming.
- **Push prompts** appear even when the main window is hidden, with a live expiry countdown and `Esc` to dismiss. Check the account, time, and location. Choose **Refuse** for an unexpected request, or review this session’s handled prompts under **Settings → Activity**.
- **Tray window** stays above the system tray. Press `Esc` (with no open dialog or search filter) or click another app to hide it, then choose **Show** from the tray menu to reopen it. Switching away to copy a share code keeps your import in progress.
- **Minimize** sends the app to the taskbar. **Close** hides it in the tray and closes the import dialog. If the tray icon cannot be created, the window stays open when you switch apps and **Close** exits it.

## Troubleshooting

<img align="right" src="screenshots/settings-modal.png" width="245" alt="Settings showing startup, vault folder, updates, and push repair controls" />

**Codes work but push requests never arrive.** Check the [title bar and account label](../README.md#what-the-status-labels-mean) separately. If the title bar says **Push**, try **⋮ → Re-register Push** for one account or **Settings → Re-register all** for several. If the card says **Session expired**, refresh that session first.

**The app reports a short session.** Codes keep working when the session expires. Use **⋮ → Refresh Session (Login)** and select **Stay signed in** in the browser if appropriate for this PC.

**Riot rejects a code.** Check that you selected the right account, then try a fresh code just after the countdown resets. If several accounts fail, check the clock on your PC — the app also warns you if it detects a Windows clock skew of 15 seconds or more.

**The app no longer starts with Windows after a move.** Open **Settings**: if the startup entry points to an old location, click **Fix path** to update it to the running executable.

**Using a different Chromium browser.** Open **Settings → Sign-in Browser → Browse…** to choose Chrome, Edge, Brave, Vivaldi, or another Chromium-based browser executable.

**The vault won’t open.** Check the Windows profile and file permissions. Keep the existing `accounts.dat` file. The app exits if it cannot read the vault. If only the settings file is unreadable, the app uses defaults for that session.

<br clear="right" />

### Updates

The app checks GitHub Releases at startup. You can also select **Settings → Check for updates**. Choose **Update now** to start the download. Closing the update dialog before launch cancels it.

Installed copies automatically download `RiotMobile-2FA-RS-setup.exe` and run a silent upgrade; portable copies download `RiotMobile-2FA-RS-portable.exe` and swap the running binary in place. Every download is verified against its published `.sha256` checksum over HTTPS on GitHub before installing. If the checksum is missing, unreadable, or does not match, the update is aborted.

### Reporting a problem

Choose **Quit** in the tray menu. From the executable’s folder (for example `%LOCALAPPDATA%\Programs\RiotMobile-2FA-RS` if installed, or wherever you saved the portable build), run `.\RiotMobile-2FA-RS.exe --debug` (or `.\RiotMobile-2FA-RS-portable.exe --debug`) in PowerShell. You can also set `$env:RIOT2FA_DEBUG = "1"` before launch. Choose **Open debug log** from the tray menu and review the log for personal information before sharing it.

Include the app version, Windows version, steps to reproduce, and what you expected in the [issue report](https://github.com/Regan/RiotMobile-2FA-RS/issues). For a tray issue, mention whether it happens after Windows sign-in, a normal launch, or both. Remove account names, codes, QR images, and credentials from any attachments.

## Privacy and storage

The app stores its files in `%APPDATA%\RiotMobile-2FA-RS\`. The Windows Data Protection API (DPAPI) protects the two vault files for the current Windows user.

| File | Contents | Storage |
| --- | --- | --- |
| `accounts.dat` | Account names, seeds, Riot IDs, and saved sessions | DPAPI |
| `fcm_credentials.dat` | Push registration and device keys | DPAPI |
| `fcm_persistent_ids.json` | Up to 256 recent push message IDs | Plain JSON |
| `settings.json` | Preferences and optional browser path | Plain JSON |
| `debug.log` | Opt-in, rotating diagnostics | Plain text |

The app generates codes locally. Sign-in, push delivery, and update checks use Riot, Google, and GitHub services. When a push or QR request includes coordinates, the app sends them to OpenStreetMap’s Nominatim service to display a place name unless you turn off **Settings → Look up login city via OpenStreetMap**.

The browser sign-in flow opens a temporary profile. After you sign in, the app reads Riot session cookies from that profile and saves the session with the account. A share code can carry those credentials outside the encrypted vault.
