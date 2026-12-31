# RiotMobile-2FA-RS

A lightweight, fast native Windows desktop port of Riot Mobile's 2FA authenticator written in **Rust** and **GPUI** (`0.3.0`), inspired by [`Askin242/RiotGames-Mobile-2FA-Bypass`](https://github.com/Askin242/RiotGames-Mobile-2FA-Bypass) with full feature parity, **Windows DPAPI encryption at rest**, and seamless settings/account import.

## Features

- **Tray Companion GPUI Interface:** Fixed-size `420 × 520 px` DirectX 11 desktop flyout with quick account filtering, scrollable card list, circular 30-second countdown rings, code-field-only hover peek + click-to-pin/hide toggle, and 1-click Copy.
- **Encrypted At-Rest Vault (Windows DPAPI):** Account secrets, SSO cookies, and FCM push credentials are encrypted using Win32 `CryptProtectData` bound to your Windows user profile and written atomically to `%APPDATA%\RiotMobile-2FA-RS\`.
- **Import from `Askin242/RiotGames-Mobile-2FA-Bypass`:** Auto-detects `%APPDATA%\Riot2FA\` on first run (and anytime via **Import**) with a pre-import diff preview (`+ Add`, `↑ Merge`, `= Skip`, `⚠ Conflict`) and safe push-device migration without modifying the original Python files.
- **Zero-Bundle Riot Login:** Uses your installed Microsoft Edge, Google Chrome, or Brave browser via native Rust CDP cookie polling in an isolated temporary profile—no bundled ~200 MB Chromium runtime.
- **Real-Time Push Login Approvals:** Pure-Rust FCM/MCS TLS push listener (`mtalk.google.com:5228`) with pure-Rust `aesgcm` HTTP-ECE decryption, automatic reconnect, reverse-geocoded login locations, and always-on-top **Allow / Refuse** prompts even while minimized to the system tray.
- **Fast On-Screen QR Sign-In:** Frameless transparent overlay (`WDA_EXCLUDEFROMCAPTURE`) with sub-millisecond Win32 `BitBlt` region capture and pure-Rust `rqrr` decoding—plus direct per-card `▣` QR buttons to skip the account picker.
- **Bidirectional Share Codes (`RIOT2FA1-...`):** 100% compatible with the Python app's share codes, plus manual Base32 / `otpauth://` import.
- **Single-Instance & Auto-Updates:** Win32 Named Mutex + Named Pipe wakeup brings the tray window to the foreground on relaunch, and GitHub Releases updates are SHA-256 verified before swapping.

## Important Requirements

- **Windows 10 / 11 (x64)**
- **Email-based 2FA must already be enabled** on your Riot account before enrolling Riot Mobile 2FA.
- Only use this tool with Riot accounts you own and control.

## Building from Source

```powershell
cargo test --lib
cargo build --release
```

Run with opt-in rotating debug logging (`%APPDATA%\RiotMobile-2FA-RS\debug.log`):

```powershell
$env:RIOT2FA_DEBUG = "1"
.\target\release\RiotMobile-2FA-RS.exe
# or: .\target\release\RiotMobile-2FA-RS.exe --debug
```

## License

MIT — see [LICENSE](LICENSE).
