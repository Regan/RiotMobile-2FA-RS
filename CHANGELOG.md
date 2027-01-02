# Changelog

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
