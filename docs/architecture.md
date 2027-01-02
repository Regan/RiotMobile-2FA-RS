# RiotMobile-2FA-RS architecture

[README](../README.md) · [User guide](user-guide.md) · [Security policy](../SECURITY.md) · [Build instructions](#building-from-source) · [Changelog](../CHANGELOG.md)

The app runs in one Windows process. GPUI owns the windows and the live account list. Tokio runs network requests, the push listener, and the named pipe listener. The main window can stay hidden while the process receives push requests and opens separate approval prompts.

## Runtime and ownership

[`main.rs`](../src/main.rs) sets the AppUserModelID, handles startup self-update handoff (`--wait-pid`) and leftover binary cleanup, checks `--quit` / single-instance IPC, opens the vault, creates a two-worker Tokio runtime, sweeps orphaned temp browser profiles, and passes runtime dependencies into [`MainWindow::new`](../src/ui/main_window.rs) through `WindowDependencies`.

```mermaid
flowchart TD
    Tray["Tray actions"] -->|AppCommand| UI["GPUI MainWindow"]
    Pipe["Named pipe IPC (--quit / second launch)"] -->|Show / Quit| UI
    Push["Tokio push listener"] -->|FcmEvent| UI
    UI -->|Matched request| Prompt["MFA prompt"]
    Prompt -->|PromptFinishedEvent| UI
    UI -->|Account snapshot| Work["Tokio login, QR, export, or push repair"]
    Work -->|Result| UI
    UI -->|Checked edit| Accounts["Accounts"]
    Accounts -->|replace| Vault["AccountVault"]
    Vault -->|DPAPI and atomic write| Disk["accounts.dat"]
```

| Where to make a change | Responsibility |
| --- | --- |
| [`ui`](../src/ui) | GPUI state, rendering, event handling, modal occlusion, text editing/undo, and applying task results. [`main_window/`](../src/ui/main_window) groups handlers by feature. |
| [`services`](../src/services) | Account edits, enrollment, session refresh, push repair, QR requests, migration, and staged updates. |
| [`core`](../src/core) | Account models (zeroizing on drop), TOTP & clock-skew detection, encrypted `.r2fabak` backups & Riot2FA export, share codes, import planning, DPAPI, atomic storage, and redacted rotating logging. |
| [`net`](../src/net) | Riot HTTP requests, cancelable Chromium CDP sign-in with Windows Job Object cleanup, FCM/MCS push transport, and GitHub release downloads. |
| [`platform`](../src/platform) | Windows startup & path-drift detection, single-instance activation & `--quit` IPC, clipboard privacy formats & SHA-256 auto-clear, native window operations, toast notifications, and screen capture. |
| [`installer`](../installer/RiotMobile-2FA-RS.iss) | Per-user Inno Setup 6 installer (`RiotMobile-2FA-RS-setup.exe`), Start Menu AUMID shortcut, optional tasks, and `--quit` upgrade/uninstall hooks. |

The app uses concrete clients at startup. Narrow interfaces make failure cases testable. For example, [`AccountRepository`](../src/services/accounts.rs) allows a test to simulate a failed save. [`SessionApi`](../src/services/session.rs) and [`PushRegistrar`](../src/services/push.rs) let tests exercise session refresh and push registration independently.

## Startup, CLI flags, and tray restoration

1. **CLI flags**:
   - `--minimized` / `--tray`: Starts hidden in the system tray (falls back to visible if tray icon creation fails).
   - `--debug`: Enables rotating diagnostic logging in `%APPDATA%\RiotMobile-2FA-RS\debug.log` (also controlled by `RIOT2FA_DEBUG=1`).
   - `--quit`: Sends a `quit` message over the per-user named pipe via [`quit_and_wait`](../src/platform/single_instance.rs) and waits until the running instance releases its named mutex (used by Inno Setup upgrades and uninstalls).
   - `--wait-pid <pid>`: Used during portable self-update relaunch so the new binary waits for the previous process to exit before acquiring the mutex and removing `*.old` backups.
2. [`SingleInstanceGuard`](../src/platform/single_instance.rs) uses a per-user Windows named mutex. A second launch sends `show` over the named pipe and exits. The primary process routes `Show` and `Quit` through `AppCommand::ShowMainWindow` and `AppCommand::QuitApp`.
3. A missing vault starts empty. If the existing vault is locked, corrupt, or unreadable, startup stops before background writers start. Unreadable settings fall back to defaults for that session.
4. [Windows autostart](../src/platform/autostart.rs) writes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run\RiotMobile-2FA-RS` with `"<exe>" --minimized` and classifies entries as `Disabled`, `EnabledCurrent`, or `EnabledStale(old_cmd)` so Settings can offer one-click path repair after moving the executable.
5. `main_window_options` disables dragging and resizing for the main window and places the 420 × 520 flyout 12 logical pixels from the bottom-right corner of the primary display’s work area (excluding the taskbar).

[`TrayWindow::show`](../src/platform/window_ext.rs) calls `activate_window()` on the first reveal after a hidden start so GPUI applies its pending placement. Later restores use the native handle. On activation or a window move, `TrayWindow::observe` checks the work area and schedules any position correction after the GPUI update to avoid re-entering it through `WM_MOVE`.

When another app takes focus, the [main window](../src/ui/main_window/window_state.rs) hides to the tray. Taskbar minimization, in-app windows, browser sign-in, native file pickers, and QR scanning are exempt. Both auto-hide and **Close** mask codes and close seed/share dialogs; only **Close** discards an import in progress. Without a usable tray, auto-hide is disabled and **Close** exits the app. While hidden, the main window skips countdown updates and runs an immediate tick upon restore.

## Account changes and persistence

[`Accounts`](../src/services/accounts.rs) wraps the repository and keeps identity metadata in memory. A list position can change while a request is in flight (for example, deleting the first row shifts every later row by one).

| Identifier | Lifetime and purpose |
| --- | --- |
| `AccountId` | Identifies an account within the open vault. Replacing its seed assigns a new ID. The UI uses IDs for pinned codes. |
| `AccountKey` | Pairs the ID with a revision. Session edits increment the revision. Reordering preserves it. |
| Vault generation | Advances on a successful change to the list. Import previews record it because their plans refer to row positions. |

The account cards and QR picker follow vault order. A move commits the new list before moving the corresponding in-memory key.

For a background edit, take a `Snapshot` with the account and its key. Run the request on the copy, then return the result to GPUI. [`MainWindow::edit_accounts`](../src/ui/main_window/window_state.rs) routes the edit through `Accounts`, which rejects removed or revised keys. A stale import preview must be reviewed again. These IDs and revisions stay out of the vault and share codes.

[`AccountVault::replace`](../src/core/storage.rs) serializes the candidate list (via `Zeroizing`), protects it with DPAPI, writes a sibling temporary file, syncs it, and renames it into place. Only after that succeeds do the repository and `Accounts` publish the new list, keys, and generation. A failed save leaves the previous list visible. A successful change refreshes the code cache and drops pins for removed IDs.

## Feature flows

### Sign-in, sessions, QR, and push repair

- [Login](../src/services/login.rs) & [CDP browser driver](../src/net/login_cdp.rs) split sign-in into three phases (`prepare_login` → `PreparedLogin::commit` → `finish_login`). Cancellation is honored up to the last safe point before Riot enables MFA; once `commit` starts, cancellation and quit are disabled until the newly issued seed is durably stored in `accounts.dat` (or staged in DPAPI-encrypted `pending-enrollment.dat` with a **Retry save** recovery flow across restarts). Verification and push registration run separately after the account is committed.
- Browser sign-in supports a custom Chromium executable path from Settings, attaches the spawned browser to a Windows Job Object (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`) so **Cancel login** or app exit terminates the full browser process tree cleanly, and sweeps orphaned `riotmobile2fa_login_*` temp profiles on startup.
- [Riot API session refresh](../src/net/riot_api.rs) parses `Max-Age` / `Expires` on rotated `ssid` cookies (clearing stale expiry timestamps on accepted sessions), applies a 60-second leeway to cached JWT checks, URL-encodes QR query parameters, and redacts `Set-Cookie`, `Cookie`, `Authorization`, and CSRF headers from copyable error dumps.
- [QR sign-in](../src/ui/main_window/qr.rs) uses a [scanner window](../src/ui/qr_scanner_window.rs) and either a preselected account or the account picker. The lookup saves any refreshed session before presenting the result. Confirmation checks the returned account key again before sending approval.
- [Push repair](../src/services/push.rs) records session refresh and registration outcomes separately so a failed push registration still preserves a valid refreshed session. Batch repair targets only SSO-capable accounts, skips stale snapshots individually, and commits the remaining updates together.

### Incoming push requests

The [FCM supervisor](../src/net/fcm/mod.rs) distinguishes transient network/5xx GCM check-in failures from permanent rejections (preserving existing `fcm_credentials.dat` during transient outages) and automatically triggers push re-registration across SSO-capable accounts whenever a genuinely fresh device token is created.

The main window matches each incoming request to a stored Riot account ID (preferring an active SSO card if duplicate PUUIDs exist), drops timestamped requests older than 180 seconds, suppresses duplicate open prompts by request ID, redacts account names from Windows toast notifications when Streamer mode is active, and logs handled outcomes in a bounded session-local Push Activity log. The [prompt window](../src/ui/mfa_prompt_window.rs) renders a live 180-second expiry countdown, supports `Esc` dismissal (while blocking dismissal and native close while an Allow/Refuse response is in flight), and reports completion so the main window releases the request ID.

### Imports, exports, and backups

- [`backup`](../src/core/backup.rs) handles portable passphrase-encrypted `.r2fabak` backups (Argon2id with bounded KDF parameters + AES-256-GCM with canonical header AAD, omitting Riot sessions by default, and enforcing the 10 MiB size limit on both export and restore) as well as unencrypted Riot2FA-compatible folder exports (`accounts.json` and optional FCM files) with destination overwrite confirmation, staged writes, and atomic rollback on failure.
- [`share`](../src/core/share.rs) encodes/decodes `RIOT2FA1-` strings (supporting seed-only or full-session export and enforcing a 64 KiB decompression cap on import).
- [`plan_import`](../src/core/legacy_import.rs) validates Base32 seeds before conflict resolution and again before committing, comparing incoming accounts from legacy Riot2FA files, unlocked `.r2fabak` backups, or share codes against the current list. The [import handler](../src/ui/main_window/import.rs) commits the reviewed plan before [migration](../src/services/import.rs) merges push history and optionally saves device credentials. Failures in those later steps produce warnings while preserving the account changes.

Clones of `AppStorage` share a lock for push history and a revision counter for device credentials. The lock serializes history merges; the revision prevents an older registration request from overwriting credentials imported while it was running.

### UI interaction, clipboard, screen capture, and clock-skew hygiene

- **Non-blocking dialogs & modal occlusion**: All native Windows file/folder pickers use `rfd::AsyncFileDialog` guarded by `file_dialog_busy` so OS message loops never re-enter GPUI paint/click borrows. Open modals render behind `.occlude()` backdrops with floating toasts layered above modals, and `TextInput` `on_submit` handlers defer modal reads via `window.defer` so pressing `Enter` never re-enters an entity update.
- **Text input**: [`text_input`](../src/ui/text_input.rs) supports click-and-drag selection, double-click select-all, `Ctrl+A`, `Ctrl+Z` / `Ctrl+Y` (`Ctrl+Shift+Z`) undo/redo, `Ctrl+F` / `Enter` / `Esc` workflows, and routes `Ctrl+C` / `Ctrl+X` in sensitive inputs through the protected clipboard path (keeping the selection intact if private copy fails).
- [`clipboard`](../src/platform/clipboard.rs) copies codes, seeds, passphrases, and share codes using Windows privacy formats (`ExcludeClipboardContentFromMonitorProcessing = 1`, `CanIncludeInClipboardHistory = 0`, `CanUploadToCloudClipboard = 0`) with the main `HWND` as clipboard owner—refusing to fall back to unprotected clipboard writes—and optionally clears the clipboard after 30 seconds only if its Unicode text still matches the copied secret’s SHA-256 hash.
- [`window_ext::set_exclude_from_capture`](../src/platform/window_ext.rs) applies `WDA_EXCLUDEFROMCAPTURE` only when Streamer mode is explicitly enabled (the QR scanner uses an ultra-light translucent viewport instead so it does not trigger NVIDIA ShadowPlay DRM pauses).
- [`auth_totp`](../src/core/auth_totp.rs) compares live uncached server timestamps (Google GCM checkin / MCS login timestamps and uncached Riot API `Date` headers) against local time and warns on clock skew of 15 seconds or more.
- [`Account`](../src/core/models.rs) and FCM credential structs zeroize sensitive fields on drop.

### Updates

The [updater](../src/net/updater.rs) checks GitHub Releases against the [Cargo package version](../src/version.rs) and enforces HTTPS GitHub download hosts (including redirects) plus mandatory SHA-256 verification. It detects installed copies by matching the canonical running executable against the Inno Setup `InstallLocation` registry entry under `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{B7A8C91E-4D3F-4E2A-9F1B-8C5E2D6A3B71}_is1` (downloading `RiotMobile-2FA-RS-setup.exe` for silent upgrades without silently switching editions if the matching asset is absent), while portable copies download `RiotMobile-2FA-RS-portable.exe` (falling back to legacy `RiotMobile-2FA-RS.exe`) and swap natively using Windows' running-binary rename (`current.exe → *.old`) with automatic rollback and `--wait-pid` handoff. Primary-instance startup cleanup removes leftover `*.old` / `.update.bat` siblings and stale (`>= 24h`) non-reparse `riotmobile2fa-update-<uuid>` temp directories. The [update dialog](../src/ui/main_window/updates.rs) associates progress and completion with the current download’s cancellation flag. [`StagedUpdate`](../src/services/updates.rs) checks cancellation again before launch and discards the download on drop unless the launcher accepted it.

## Building from source

Use stable [Rust](https://rustup.rs/) on Windows x64. For the MSVC toolchain, install the Visual Studio C++ build tools and Windows SDK. Run these commands from the repository root to reproduce the [Windows CI checks](../.github/workflows/ci.yml) and build the executable.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo check --locked --all-targets
cargo build --release --locked
```

The executable is `target\release\RiotMobile-2FA-RS.exe`. Quit any running copy at that path before rebuilding.

### Building the Windows installer locally

With [Inno Setup 6](https://jrsoftware.org/isinfo.php) installed, compile `dist\RiotMobile-2FA-RS-setup.exe` after `cargo build --release --locked`:

```powershell
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" /DAppVersion=1.0.0 /DNumericVersion=1.0.0.0 installer\RiotMobile-2FA-RS.iss
```

Tag pushes (`v*`) run the [Release workflow](../.github/workflows/release.yml) on `windows-latest`, which runs the full test suite, builds both `RiotMobile-2FA-RS-setup.exe` and `RiotMobile-2FA-RS-portable.exe` with `.sha256` checksums, attaches GitHub Build Provenance Attestations, and marks hyphenated tags (e.g., `v1.0.0-rc.1`) as GitHub Pre-releases.

## Verification

Storage tests use temporary directories and Windows DPAPI. Updater tests use a local HTTP server. The following tests also need an interactive Windows desktop with a graphics device, so they are excluded from the default run.

```powershell
cargo test --locked --lib scrollbar_drag_and_filter_wheel -- --ignored
cargo test --locked --lib account_menu_flips_at_bottom -- --ignored
cargo test --locked --lib reorder_accounts_in_hidden_window -- --ignored
cargo test --locked --lib enter_key_submits_dialogs_without_reentrant_panic -- --ignored
cargo test --locked --lib pending_enrollment_recovery_and_failed_cut_preserve_data -- --ignored
cargo test --locked --lib duplicate_recovery_clears_staging_and_busy_export_blocks_close -- --ignored
cargo test --locked --lib busy_prompt_ignores_esc_and_close_until_finished -- --ignored
cargo test --locked --bin RiotMobile-2FA-RS tray_startup_uses_compact_bounds -- --ignored
```

- The [input test](../src/ui/text_input/scroll_tests.rs) exercises [scrollbar dragging](../src/ui/scrollbar.rs) away from the track, mouse release, and [search input](../src/ui/text_input.rs) scrolling, focus, and clearing.
- The [tray test](../src/main.rs) uses a blank GPUI window. It checks the first reveal, switching to another app, restoring after a forced move, taskbar minimization, and closing to the tray. It runs without account services or a Windows restart.
