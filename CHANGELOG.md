# Changelog

## [v1.0.2](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v1.0.2) — 2027-01-02

### Fixed

- **Duplicate enrollment recovery**: `save_login` now distinguishes `EditError::Duplicate` from vault write failures so an already-saved seed clears `pending-enrollment.dat` cleanly instead of looping in **Retry save**, and startup recovery checks both seed and PUUID matches.
- **Busy modal protection**: Focus loss and `Esc` / `✕` no longer dismiss **Export**, **Import** backup unlock, or **QR Confirm** while an operation is actively running, preventing lost completion toasts or errors.
- **Background push repair modal safety**: Background push repairs no longer clobber an unrelated open dialog (such as **Export**, **Import**, **Rename**, or **Update**), surfacing a non-destructive toast instead, and Settings preserves `Re-register all` busy state across modal reopens.
- **Async Riot2FA JSON export & cleanup reporting**: Moved destination checks and file writes off the UI thread onto `spawn_blocking`, and separated temporary directory cleanup warnings from export failures.
- **Stale login profile cleanup safety**: Hardened `%TEMP%\riotmobile2fa_login_*` cleanup to use `symlink_metadata`, skip Windows reparse points, and validate the UUID v4 suffix.
- **UI polish**: Hid **Apply & Encrypt** when no import rows are present, and added toast feedback if **Refresh Session** is clicked while a sign-in is already active.

## [v1.0.1](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v1.0.1) — 2027-01-02

Focused stability, data-safety, and privacy hotfix for `v1.0.0`.

### Fixed

- **Enter-key dialog crash**: Deferred `TextInput` submit callbacks via `window.defer` in **Rename**, both **Encrypted Backup** passphrase fields, and **Import** backup unlock so pressing `Enter` never re-enters an active GPUI entity update.
- **Safe Riot2FA JSON export**: The folder picker no longer defaults into an existing Riot2FA directory, checks all destination files (`accounts.json`, `fcm_credentials.json`, `fcm_persistent_ids.json`) and prompts before overwriting, and stages/rolls back atomically if any write fails.
- **Import seed validation**: Incoming seeds are now validated as decodable Base32 before conflict resolution and again before committing, preventing a malformed import from replacing a working 2FA seed.
- **Encrypted backup size consistency**: Enforced the 10 MiB `.r2fabak` limit on export before replacing any existing file so the app never writes a backup it refuses to restore.
- **New account enrollment recovery & cancellation**: Split browser enrollment into `prepare_login` → `commit` → `finish_login`, persisting newly issued seeds immediately to DPAPI-encrypted `pending-enrollment.dat` before verification/push setup, blocking quit/updates while an unstaged seed is saving, honoring cancellation up to commit, and offering **Retry save** if a vault write fails or the app restarts mid-enrollment.
- **Clipboard privacy & keyboard shortcuts**: Corrected the Windows cloud-clipboard format name to `CanUploadToCloudClipboard`, required all three Windows privacy markers to succeed before publishing clipboard text (no silent plain-text fallback), and routed `Ctrl+C` / `Ctrl+X` in sensitive inputs through the protected clipboard path (preserving selected text if private copy fails).
- **Push prompt dismissal while busy**: Blocked `Esc`, the close button, and native `Alt+F4` close while an Allow/Refuse response is in flight so Push Activity does not falsely record `"dismissed"`.
- **Streamer mode Windows notifications**: Replaced account names in native Windows login toasts with a generic message when Streamer mode is active.
- **Silent upgrade & uninstall startup preferences**: Preserved existing Windows Run startup preferences during silent installer upgrades, preserved redirected portable Run entries during uninstall (even when upgrading from `v1.0.0`), and surfaced a clear message if a running instance cannot exit because a pending account is still being saved.

### Changed

- **Strict edition detection & temp cleanup**: The updater now checks the registered Inno Setup `InstallLocation` in `HKCU` instead of a neighboring `unins000.exe`, never silently switches editions if the matching asset is absent (showing **View release** instead), and restricts stale (`>= 24h`) temp update directory cleanup to the primary app instance only.
- **Release tag verification**: Added `.github/scripts/release-version.ps1` to verify that published release tags match both `HEAD` and the Cargo package version before releasing.

## [v1.0.0](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v1.0.0) — 2027-01-02

First stable release of **RiotMobile-2FA-RS** for Windows x64.

### Added

- **Per-user Windows installer (`RiotMobile-2FA-RS-setup.exe`)**: Installs to `%LOCALAPPDATA%\Programs\RiotMobile-2FA-RS` with no administrator prompt, registers a Start Menu shortcut with `AppUserModelID` (`regan.riotmobile2fa.rs`) for native Windows toast branding, offers optional Desktop shortcut and auto-start tasks, cleanly stops any running tray copy via `--quit` during upgrades/installs/uninstalls, and preserves `%APPDATA%\RiotMobile-2FA-RS` on uninstall by default.
- **Edition-aware in-app updater**: Installed copies automatically download and silently apply `RiotMobile-2FA-RS-setup.exe` (with startup cleanup of `%TEMP%\riotmobile2fa-update-*` folders); portable copies download `RiotMobile-2FA-RS-portable.exe` and perform the native in-place binary swap.
- **Build provenance & supply-chain polish**: Official GitHub Releases include GitHub Build Provenance Attestations alongside `.sha256` checksums, full Windows PE version metadata, pinned git dependencies, `SECURITY.md`, structured bug report templates, and grouped Dependabot config.
- **Settings UX**: Added tooltips across Settings buttons and a dedicated **SOFTWARE UPDATES → Check for updates** section.

### Changed

- **Portable release naming**: Standalone release executable is named `RiotMobile-2FA-RS-portable.exe` (+ `.sha256`) alongside `RiotMobile-2FA-RS-setup.exe` (+ `.sha256`).
- **Full dependency refresh**: Upgraded the Rust dependency stack to the latest stable releases (`reqwest 0.13` with native Windows TLS verification via `rustls-platform-verifier` + `ring`, `tokio-tungstenite 0.30`, `windows 0.101`, `rfd 0.18`, `base64 0.23`, `flate2 1.2`, `rand 0.10`, and the RustCrypto 2026 suite: `hmac 0.13`, `sha2 0.11`, `hkdf 0.13`, `p256 0.14`, `aes-gcm 0.11`, `argon2 0.6`).
- **Documentation & screenshots**: Refreshed `README.md`, `docs/user-guide.md`, `docs/architecture.md`, and all screenshots for v1.0.

### Fixed

- **Modal toast layering**: Floating toast notifications (such as `"You're on the latest version"`, `"Updated Windows startup path"`, and `"Copied to clipboard"`) now render cleanly above open modals instead of behind the modal backdrop.
- **NVIDIA ShadowPlay / Instant Replay**: Removed `WDA_EXCLUDEFROMCAPTURE` from the QR scanner overlay so opening the QR scanner no longer triggers NVIDIA DRM pauses.

## [v1.0.0-rc.2](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v1.0.0-rc.2) — 2027-01-02 *(Pre-release)*

### Changed

- **Full dependency refresh**: Upgraded the Rust dependency stack to the latest stable releases (`reqwest 0.13` with native Windows certificate verification via `rustls-platform-verifier` + `ring`, `tokio-tungstenite 0.30`, `windows 0.101`, `rfd 0.18`, `base64 0.23`, `flate2 1.2`, `rand 0.10`, and the RustCrypto 2026 suite: `hmac 0.13`, `sha2 0.11`, `hkdf 0.13`, `p256 0.14`, `aes-gcm 0.11`, `argon2 0.6`).
- **CI/Release workflows & documentation**: Upgraded GitHub Actions to Node 24-native versions, refreshed `README.md`, `docs/user-guide.md`, `docs/architecture.md`, and all documentation screenshots, and grouped weekly Dependabot updates.

### Fixed

- **Installer portable handoff**: Running the installer for the first time while a portable `v1.0.0-rc.1+` copy is active in the tray now cleanly shuts down the portable copy (`--quit`) right after extraction before launching the newly installed copy.
- **Updater temp cleanup**: Startup cleanup now removes leftover `%TEMP%\riotmobile2fa-update-*` installer directories from previous in-app upgrades.

## [v1.0.0-rc.1](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v1.0.0-rc.1) — 2027-01-02 *(Pre-release)*

### Added

- **Per-user Windows installer (`RiotMobile-2FA-RS-setup.exe`)**: Installs to `%LOCALAPPDATA%\Programs\RiotMobile-2FA-RS` with no administrator prompt, registers a Start Menu shortcut with `AppUserModelID` (`regan.riotmobile2fa.rs`) for native Windows toast branding, offers optional desktop shortcut and auto-start tasks, cleanly stops any running tray copy via `--quit` during upgrades/uninstalls, and preserves `%APPDATA%\RiotMobile-2FA-RS` on uninstall by default.
- **Edition-aware in-app updater**: Installed copies automatically download and silently apply `RiotMobile-2FA-RS-setup.exe`; portable copies automatically download `RiotMobile-2FA-RS-portable.exe` and perform the native in-place binary swap.
- **Build provenance & repository polish**: Release builds now publish GitHub Build Provenance Attestations alongside `.sha256` checksums, embed full Windows PE version metadata, pin `gpui-tray` to an exact commit revision, and add `SECURITY.md`, Dependabot, and structured bug report templates.
- **Settings UX**: Added tooltips across Settings buttons and replaced the compact update button with a clearer **SOFTWARE UPDATES → Check for updates** section.

### Changed

- **Portable release naming**: Renamed the standalone GitHub Release executable to `RiotMobile-2FA-RS-portable.exe` (+ `RiotMobile-2FA-RS-portable.exe.sha256`) to clearly distinguish it from the installer (`RiotMobile-2FA-RS-setup.exe`).

### Fixed

- **NVIDIA ShadowPlay / Instant Replay**: Removed `WDA_EXCLUDEFROMCAPTURE` from the QR scanner overlay (keeping an ultra-light translucent viewport instead) so opening the QR scanner no longer triggers NVIDIA DRM protection or disables Instant Replay.

## [v0.4.0](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.4.0) — 2027-01-02

### Changed

- **Native Windows self-updater**: Replaced the `.bat` / `cmd.exe` self-update script with Windows' native running-executable rename swap (`current.exe → *.old`) with automatic rollback, `--wait-pid` single-instance handoff, and automatic cleanup of leftover `.old` / `.update.bat` files at startup.
- **Strict update verification**: Update downloads now require a published `.sha256` checksum and enforce HTTPS GitHub release hosts (blocking non-HTTPS redirects).
- **Cancelable browser sign-in**: Clicking **Cancel login** (or quitting the app) cancels an in-progress Riot browser login immediately and terminates the browser process tree via a Windows Job Object.

### Fixed

- **Push device resilience**: Transient network or 5xx errors during Google GCM check-in no longer replace stored push credentials. When a fresh device token is legitimately registered, SSO-capable accounts now auto-re-register push automatically.
- **Rotated session expiry**: Refreshing tokens now parses `Max-Age` / `Expires` from Riot's rotated `ssid` cookies (and clears stale past expiry dates on accepted sessions), plus adds a 60-second leeway to cached JWT checks.
- **Browser temp profile cleanup**: Added retry cleanup on exit plus a startup sweep for orphaned temporary `riotmobile2fa_login_*` profiles in `%TEMP%`.
- **Enrollment & error-dump hygiene**: Brand-new enrollments now properly warn if MFA verification could not run due to a token error; copyable HTTP error dumps redact `set-cookie`, `cookie`, `authorization`, and `csrf-token` headers; QR session lookups URL-encode query parameters; Nominatim requests include the app version and repo URL; and duplicate-PUUID push matching prefers active SSO cards.

## [v0.3.0](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.3.0) — 2027-01-02

### Added

- **Encrypted vault backups (`.r2fabak`)**: Export all accounts from **Settings → Export…** using a passphrase (Argon2id + AES-256-GCM), with an option to include saved Riot sessions or export seeds only. Restore from **Import → From File → Browse…** using the existing duplicate and conflict preview.
- **Riot2FA JSON export**: Export unencrypted `accounts.json` (and optional push device credentials) from **Settings → Export…** for switching back to Riot2FA in bulk.
- **Account rename**: Rename any card from **⋮ → Rename**.
- **Clipboard hygiene & auto-clear**: Copied 6-digit codes, seeds, and share codes are excluded from Windows Clipboard History (`Win+V`) and Cloud Clipboard, and automatically cleared after 30 seconds if unchanged (toggleable in **Settings**).
- **Streamer mode**: Turn on **Settings → Hide window from screen capture** to hide the main window and push prompts from OBS, Discord, and screen recorders.
- **Settings & privacy controls**: Settings is now scrollable and adds a **Sign-in Browser** picker, a toggle for OpenStreetMap city lookups, a **Recent Push Activity** log, and one-click **Fix path** repair when Windows auto-start points to a moved executable.
- **Push prompt countdown & clock-skew check**: Push prompts display a live 180-second expiry countdown and disable response buttons once expired. The main window warns if Windows time drifts 15 seconds or more from live Google/Riot server timestamps.
- **Keyboard shortcuts & text editing**: Press `Ctrl+F` to search, `Enter` in search to copy the top match, and `Esc` to close dialogs, clear search, dismiss push prompts, or hide to the tray. Text inputs now support click-and-drag highlighting, double-click select-all, and `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) undo/redo.

### Changed

- **Share Account** now includes a toggle to export seed-only `RIOT2FA1-` codes without live Riot session cookies, and incoming share codes enforce a 64 KiB decompression cap.
- **Settings → Re-register all** now targets only SSO-capable accounts instead of failing on TOTP-only cards.
- Account and FCM credential structs now zeroize sensitive fields on drop.

### Fixed

- Switched all native Windows file and folder pickers to non-blocking `AsyncFileDialog` so opening save/browse dialogs never re-enters GPUI or closes the app.
- Blocked hover states and tooltips from leaking through behind open modal popups.

## [v0.2.0](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.2.0) — 2027-01-02

### Changed

- Drag the six-dot handle beside an account to reorder it. A cyan line shows where it will land. Clear the search to see the handles. The QR picker follows your saved order.
- Browser enrollment now checks the Riot account ID before enabling MFA. If the account is already saved, choose **Refresh Session (Login)** on its card.
- Import previews flag repeated accounts in the same file and block session merges when a seed and Riot account ID disagree.

## [v0.1.7](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.1.7) — 2027-01-01

### Changed

- The footer now shows a lock and the number of saved accounts. Hover over the count to learn how Windows protects the vault.
- New tooltips explain account status, the code countdown, copy and reveal controls, import options, and account menu actions.

### Fixed

- Centered the **×** and QR icons inside their buttons.

## [v0.1.6](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.1.6) — 2027-01-01

### Changed

- The main window stays above the Windows system tray. Dragging is disabled, and reopening the window restores its position using the primary display’s work area and scaling.
- Switching to another app hides the main window and masks revealed codes. Push notifications continue, and an import in progress stays open when you return.
- **Minimize** still sends the window to the taskbar. Browser sign-in, QR scanning, and in-app prompts can take focus without dismissing the main window.

## [v0.1.5](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.1.5) — 2027-01-01

### Fixed

- The **⋮** account menu now opens above the button when there is too little room below it. All actions stay accessible at the bottom of the list.

### Added

- Hover over **Push**, **Syncing**, or **Offline** in the title bar to see this PC’s push connection status.
- Added tooltips and accessibility labels to the QR, account actions, Settings, Clear search, Minimize, and Close buttons.

## [v0.1.4](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.1.4) — 2027-01-01

### Fixed

- After Windows sign-in, the first **Show** from the system tray now opens the compact 420 × 520 window. Previously, the window could fill most of the screen until you quit and reopened the app.

## [v0.1.3](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.1.3) — 2027-01-01

### Added

- Click **×** in **Search accounts** to clear the filter.

### Changed

- Clicking outside **Search accounts** removes focus and keeps the current filter.

## [v0.1.2](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.1.2) — 2026-12-31

### Fixed

- The account list and import preview keep scrolling when you drag the scrollbar and move the pointer sideways. The thumb stays under the point you grabbed, and releasing the mouse anywhere in the window ends the drag.
- Scrolling over the account filter no longer shifts the text sideways or clips the placeholder.

## [v0.1.1](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.1.1) — 2026-12-31

### Fixed

- Failed saves preserve existing vault and settings files and leave the account list unchanged.
- Editing or removing an account during a background task no longer causes the task to update a different account.
- Imports and push repairs report partial failures. A successful session refresh survives a failed push registration.
- Cancelling an update before the installer launches now stops the installation.

### Security

- Diagnostic logs redact sensitive account data and rotate automatically.
- When a release includes a checksum, the updater stops if it cannot read or verify the checksum.

## [v0.1.0](https://github.com/Regan/RiotMobile-2FA-RS/releases/tag/v0.1.0) — 2026-12-31

### Added

- Initial Windows tray app with account management, one-click 2FA code copying, push approvals, and QR scanning.
- Import from Riot2FA with a preview and local account storage protected by Windows DPAPI.
- Optional startup with Windows, session refresh, and push re-registration.
