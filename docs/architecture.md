# RiotMobile-2FA-RS architecture

[README](../README.md) · [User guide](user-guide.md) · [Build instructions](#building-from-source) · [Changelog](../CHANGELOG.md)

The app runs in one Windows process. GPUI owns the windows and the live account list. Tokio runs network requests, the push listener, and the named pipe listener. The main window can stay hidden while the process receives push requests and opens separate approval prompts.

## Runtime and ownership

[`main.rs`](../src/main.rs) opens the vault, creates a two-worker Tokio runtime, and starts the network and Windows listeners. It passes the open vault, storage, API client, runtime handle, push handle, event receivers, and visibility flag to [`MainWindow::new`](../src/ui/main_window.rs) through `WindowDependencies`.

```mermaid
flowchart TD
    Tray["Tray actions"] -->|AppCommand| UI["GPUI MainWindow"]
    Pipe["Second launch via named pipe"] -->|ShowMainWindow| UI
    Push["Tokio push listener"] -->|FcmEvent| UI
    UI -->|Matched request| Prompt["MFA prompt"]
    Prompt -->|PromptFinishedEvent| UI
    UI -->|Account snapshot| Work["Tokio login, QR or push repair"]
    Work -->|Result| UI
    UI -->|Checked edit| Accounts["Accounts"]
    Accounts -->|replace| Vault["AccountVault"]
    Vault -->|DPAPI and atomic write| Disk["accounts.dat"]
```

| Where to make a change | Responsibility |
| --- | --- |
| [`ui`](../src/ui) | GPUI state, rendering, event handling, and applying task results. [`main_window/`](../src/ui/main_window) groups handlers by feature. |
| [`services`](../src/services) | Account edits, enrollment, session refresh, push repair, QR requests, migration, and staged updates. |
| [`core`](../src/core) | Account models, TOTP, share codes, import planning, DPAPI, file storage, and logging. |
| [`net`](../src/net) | Riot HTTP requests, browser sign-in, push transport, and GitHub release downloads. |
| [`platform`](../src/platform) | Windows startup, single-instance activation, native window operations, notifications, and screen capture. |

The app uses concrete clients at startup. Narrow interfaces make failure cases testable. For example, [`AccountRepository`](../src/services/accounts.rs) allows a test to simulate a failed save. [`SessionApi`](../src/services/session.rs) and [`PushRegistrar`](../src/services/push.rs) let tests exercise session refresh and push registration independently.

## Startup and tray restoration

1. [`SingleInstanceGuard`](../src/platform/single_instance.rs) uses a named mutex. A second launch sends a wake-up request over a named pipe and exits. The first process routes it through the same `AppCommand::ShowMainWindow` path as the tray.
2. A missing vault starts empty. If the existing vault is locked, corrupt, or unreadable, startup stops before background writers start. Unreadable settings fall back to defaults for that session.
3. [Windows autostart](../src/platform/autostart.rs) records the current executable with `--minimized`. Both `--minimized` and `--tray` request a hidden start. If tray creation fails, the main window opens visibly.
4. `main_window_options` disables dragging and resizing for the main window. It places the 420 × 520 flyout 12 logical pixels from the bottom and right edges of the primary display’s work area, which excludes the taskbar.

[`TrayWindow::show`](../src/platform/window_ext.rs) calls `activate_window()` on the first reveal after a hidden start so GPUI applies its pending placement. Later restores use the native handle. On activation or a window move, `TrayWindow::observe` checks the work area and schedules any position correction after the GPUI update to avoid re-entering it through `WM_MOVE`.

When another app takes focus, the [main window](../src/ui/main_window/window_state.rs) hides to the tray. Taskbar minimization, in-app windows, sign-in, and QR scanning are exempt. Both auto-hide and **Close** mask codes and close seed and share dialogs. Only **Close** discards an import in progress. Without a usable tray, auto-hide is disabled and **Close** exits the app. While hidden, the main window skips countdown updates. Restoring it runs an immediate tick.

## Account changes and persistence

[`Accounts`](../src/services/accounts.rs) wraps the repository and keeps identity metadata in memory. A list position can change while a request is in flight. For example, deleting the first row shifts every later row by one.

| Identifier | Lifetime and purpose |
| --- | --- |
| `AccountId` | Identifies an account within the open vault. Replacing its seed assigns a new ID. The UI uses IDs for pinned codes. |
| `AccountKey` | Pairs the ID with a revision. Session edits increment the revision. Reordering preserves it. |
| Vault generation | Advances on a successful change to the list. Import previews record it because their plans refer to row positions. |

The account cards and QR picker follow vault order. A move commits the new list before moving the corresponding in-memory key.

For a background edit, take a `Snapshot` with the account and its key. Run the request on the copy, then return the result to GPUI. [`MainWindow::edit_accounts`](../src/ui/main_window/window_state.rs) routes the edit through `Accounts`, which rejects removed or revised keys. A stale import preview must be reviewed again. These IDs and revisions stay out of the vault and share codes.

[`AccountVault::replace`](../src/core/storage.rs) serializes the candidate list, protects it with DPAPI, writes a sibling temporary file, syncs it, and renames it into place. Only after that succeeds do the repository and `Accounts` publish the new list, keys, and generation. A failed save leaves the previous list visible. A successful change refreshes the code cache and drops pins for removed IDs.

## Feature flows

### Sign-in, QR, and push repair

- [Login](../src/services/login.rs) distinguishes new enrollment from refreshing a saved account. Enrollment requires a verified Riot account ID absent from the vault before enabling MFA. Refresh requires a returned Riot account ID and checks it against the stored ID when present. It keeps the current seed.
- [QR sign-in](../src/ui/main_window/qr.rs) uses a [scanner window](../src/ui/qr_scanner_window.rs) and either a preselected account or the account picker. The lookup saves any refreshed session before presenting the result. Confirmation checks the returned account key again before sending approval.
- [Push repair](../src/services/push.rs) records session refresh and registration outcomes separately. A failed registration can still leave a valid refreshed session. Batch repair skips stale snapshots individually and saves the remaining changes together.

### Incoming push requests

The [FCM supervisor](../src/net/fcm/mod.rs) sends status and push events to GPUI. The main window matches each request to a stored Riot account ID, drops timestamped requests older than 180 seconds, and suppresses duplicate open prompts by request ID when available. The [prompt window](../src/ui/mfa_prompt_window.rs) reports completion or dismissal so the main window can release that ID.

### Imports, exports, and backups

[`backup`](../src/core/backup.rs) handles portable passphrase-encrypted `.r2fabak` backups (Argon2id + AES-256-GCM with canonical header AAD and bounded KDF parameters) as well as unencrypted Riot2FA-compatible folder exports (`accounts.json` and optional FCM files).

[`plan_import`](../src/core/legacy_import.rs) compares incoming accounts from either legacy Riot2FA files, unlocked `.r2fabak` backups, or share codes against the current list. The [import handler](../src/ui/main_window/import.rs) commits the reviewed plan before [migration](../src/services/import.rs) merges push history and optionally saves device credentials. Failures in those later steps produce warnings while preserving the account changes.

### Clipboard, screen capture, and clock-skew hygiene

- [`clipboard`](../src/platform/clipboard.rs) copies codes, seeds, and share codes using Windows privacy formats (`CanIncludeInClipboardHistory = 0`, `CanUploadClipboardContent = 0`, `ExcludeClipboardContentFromMonitorProcessing`) and optionally clears the clipboard after 30 seconds only if its Unicode text still matches the copied secret's SHA-256 hash.
- [`window_ext::set_exclude_from_capture`](../src/platform/window_ext.rs) applies `WDA_EXCLUDEFROMCAPTURE` only when Streamer mode is explicitly enabled (the QR scanner uses an ultra-light transparent viewport instead so it does not trigger NVIDIA ShadowPlay DRM pauses).
- [`auth_totp`](../src/core/auth_totp.rs) compares live uncached server timestamps (Google GCM checkin / MCS login timestamps and uncached Riot API `Date` headers) against local time and flags clock skew of 15 seconds or more.
- [`Account`](../src/core/models.rs) and FCM credential structs zeroize sensitive fields on drop.

Clones of `AppStorage` share a lock for push history and a revision counter for device credentials. The lock serializes history merges. The revision prevents an older registration request from overwriting credentials imported while it was running.

### Updates

The [updater](../src/net/updater.rs) checks GitHub Releases against the [Cargo package version](../src/version.rs) and enforces HTTPS GitHub download hosts plus mandatory SHA-256 verification. It detects installed copies by checking for a sibling `unins000.exe` (downloading `RiotMobile-2FA-RS-setup.exe` and invoking a silent Inno Setup upgrade, where the installer uses `--quit` over the single-instance Named Pipe to shut down the tray app cleanly), while portable copies download `RiotMobile-2FA-RS-portable.exe` and swap natively using Windows' running-binary rename (`current.exe → *.old`) with automatic rollback and `--wait-pid` startup cleanup. The [update dialog](../src/ui/main_window/updates.rs) associates progress and completion with the current download’s cancellation flag. [`StagedUpdate`](../src/services/updates.rs) checks cancellation again before launch and discards the download on drop unless the launcher accepted it.

## Building from source

Use stable [Rust](https://rustup.rs/) on Windows x64. For the MSVC toolchain, install the Visual Studio C++ build tools and Windows SDK. Run these commands from the repository root to reproduce the [Windows CI checks](../.github/workflows/ci.yml) and build the executable.

```powershell
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo check --locked --all-targets
cargo build --release --locked
```

The executable is `target\release\RiotMobile-2FA-RS.exe`. Quit any running copy at that path before rebuilding. The [desktop regression tests](#verification) require an interactive Windows session and run separately from CI.

## Verification

Storage tests use temporary directories and Windows DPAPI. Updater tests use a local HTTP server. The following tests also need an interactive Windows desktop with a graphics device, so they are excluded from the default run.

```powershell
cargo test --locked --lib scrollbar_drag_and_filter_wheel -- --ignored
cargo test --locked --lib account_menu_flips_at_bottom -- --ignored
cargo test --locked --lib reorder_accounts_in_hidden_window -- --ignored
cargo test --locked --bin RiotMobile-2FA-RS tray_startup_uses_compact_bounds -- --ignored
```

- The [input test](../src/ui/text_input/scroll_tests.rs) exercises [scrollbar dragging](../src/ui/scrollbar.rs) away from the track, mouse release, and [search input](../src/ui/text_input.rs) scrolling, focus, and clearing.
- The [tray test](../src/main.rs) uses a blank GPUI window. It checks the first reveal, switching to another app, restoring after a forced move, taskbar minimization, and closing to the tray. It runs without account services or a Windows restart.
