# Security Policy

## Threat Model & Local Data Protection

RiotMobile-2FA-RS is a desktop 2FA client for accounts you own and control. It is designed to protect stored secrets against casual file inspection, accidental leaks, and clipboard/screen exposure, while operating under the normal security boundary of your Windows user session.

### Vault Storage (Windows DPAPI)
- Saved accounts (`accounts.dat`), push device credentials (`fcm_credentials.dat`), and temporary crash-recovery enrollment state (`pending-enrollment.dat`) in `%APPDATA%\RiotMobile-2FA-RS\` are encrypted using the Windows Data Protection API (**DPAPI**, `CryptProtectData`, current-user scope).
- DPAPI ties vault decryption to your Windows user account on this machine. Another local user account cannot decrypt your vault, and copying `.dat` files to another PC will not decrypt them.
- Any process running as your Windows user account can access DPAPI-protected data and memory. Keep your Windows account secured and do not run untrusted software under the same user session.

### Encrypted Backups (`.r2fabak`)
- Encrypted exports use **Argon2id** key derivation (with bounded KDF parameters validated on import) and **AES-256-GCM** authenticated encryption with canonical header AAD, enforcing the same 10 MiB size limit on both export and restore.
- By default, `.r2fabak` exports omit live Riot session cookies (exporting only 2FA seeds and account metadata). Including Riot sessions is opt-in.
- Legacy Riot2FA JSON exports (`accounts.json`) and `RIOT2FA1-` share codes are **unencrypted** for compatibility with Riot2FA — treat them as sensitive credentials and delete temporary files after migrating. JSON export requires explicit confirmation before replacing existing files and rolls back atomically if any write fails.

### Memory, Clipboard & Screen Capture Hygiene
- Sensitive fields in `Account` and FCM credential structs are zeroized on drop.
- Copied 6-digit codes, seeds, passphrases, and share codes (via Copy buttons as well as keyboard `Ctrl+C` / `Ctrl+X` in sensitive inputs) strictly require Windows privacy clipboard formats (`ExcludeClipboardContentFromMonitorProcessing = 1`, `CanIncludeInClipboardHistory = 0`, `CanUploadToCloudClipboard = 0`) before publishing text to the clipboard—refusing to fall back to unprotected clipboard writes—and auto-clear after 30 seconds if unchanged (when enabled in **Settings**).
- **Streamer mode** (**Settings → Hide window from screen capture**) applies `WDA_EXCLUDEFROMCAPTURE` to the main window and push approval prompts, and redacts account names from Windows toast notifications.
- Opt-in diagnostic logs (`--debug` / `RIOT2FA_DEBUG=1`) redact sensitive headers, tokens, seeds, and cookies, and rotate automatically.

### Network Endpoints & Updates
- TOTP generation is 100% offline.
- Account enrollment, session refresh, push delivery, QR confirmation, and update checks communicate over HTTPS/TLS directly with Riot Games, Google FCM/GCM, and GitHub Releases (plus optional OpenStreetMap Nominatim city lookups, toggleable in **Settings**).
- In-app updates enforce HTTPS on GitHub release hosts and verify the published `.sha256` checksum before installing. Official GitHub Release binaries also include GitHub Build Provenance Attestations.

## Reporting a Vulnerability

If you discover a security vulnerability in RiotMobile-2FA-RS, please **do not** open a public GitHub issue with exploit details.

Instead, report it privately via **GitHub Private Vulnerability Reporting** under the repository's **Security → Advisories** tab:
https://github.com/Regan/RiotMobile-2FA-RS/security/advisories/new

Please include:
- Affected version (`vX.Y.Z`) and installation type (Installer or Portable)
- A clear description of the vulnerability and potential impact
- Minimal reproduction steps (redacting any real Riot credentials, seeds, or cookies)
