# Changelog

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
