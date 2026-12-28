# FerrumDrive

FerrumDrive is a personal Windows adaptation of Tele2Drive by dimzfrantic and Xerife TeleDisco by Xerife Tech. The original Tele2Drive checkout was inspected at commit `4dc2b73a3426addabc7f0a7f5c1bb016c4d7e364`. The license texts are included verbatim in [LICENSE](LICENSE) and [LICENCA.txt](LICENCA.txt) (`LICENCA.txt` is authoritative). Keep this build private pending license review.

## Key Capabilities

- **Cinema Interface**: Black and charcoal media vault UI with restrained red accents, featured hero spotlight, horizontally scrollable rows (`Continue Watching`, `Recently Added`, `Videos`, `Photos`, `Documents`, `Projects & Archives`), real cached/local thumbnail extraction, custom video player with floating mini-player, and File Manager grid/table views.
- **Persistent Read/Write Virtual Drive**: Mounts as a Windows Explorer drive letter (default `T:`) using an approved WinFsp installation and SHA-256-verified `rclone.exe` over a private loopback WebDAV bridge (`--vfs-cache-mode writes`). Supports drag-and-drop, copy/paste in both directions, folder creation, renaming, moving, deleting, and direct file saving from Windows applications.
- **Encrypted Buffered Writes & Background Sync**: Explorer writes stream into 4 MiB `XChaCha20-Poly1305` encrypted local staging (`write-cache/`) and an encrypted persistent sync queue (`sync-queue.fd`), keeping Explorer responsive while uploading chunks to Telegram in the background with per-chunk checkpoints, resumable recovery across restarts, and exponential-backoff retries on network drops. Pending files remain immediately readable from local encrypted staging and are marked synced only after every chunk is confirmed by Telegram.
- **System Tray, Single-Instance & Startup**: Closing the window hides FerrumDrive to the Windows system tray while keeping the mounted drive and background sync running. Relaunching the executable restores and focuses the existing window without vault lock conflicts. Optional settings support **Start with Windows** (`--tray`), **Auto-mount on startup**, and **Auto-reconnect**.

## Installation (Windows 10/11, x64)

This repository contains the **FerrumDrive source code**, not a prebuilt executable or any Telegram account data.

### 1. Build Prerequisites

- [Git for Windows](https://git-scm.com/download/win)
- [Rust (stable, Windows MSVC or GNU toolchain)](https://rustup.rs/)
- [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload and Windows SDK (for the MSVC toolchain), or a verified LLVM-MinGW / WinLibs GNU toolchain (see [Build from source](#build-from-source)).
- [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) if not already installed on Windows 10/11.

See the [Tauri Windows prerequisites](https://v2.tauri.app/start/prerequisites/) for details. Use official downloads and do not install unverified drivers.

### 2. Clone and Build

```powershell
git clone https://github.com/neeraj181-dot/FerrumDrive.git D:\FerrumDrive-source
cd D:\FerrumDrive-source
rustup toolchain install stable-x86_64-pc-windows-msvc
cargo +stable-x86_64-pc-windows-msvc build --release --locked
```

The release executable is built at `target\release\FerrumDrive.exe`. Keep any emitted `WebView2Loader.dll` alongside it:

```powershell
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item -LiteralPath 'target\release\FerrumDrive.exe' -Destination 'dist\FerrumDrive-Cinema.exe' -Force
if (Test-Path 'target\release\WebView2Loader.dll') {
    Copy-Item -LiteralPath 'target\release\WebView2Loader.dll' -Destination 'dist' -Force
}
Get-FileHash -Algorithm SHA256 -LiteralPath 'dist\FerrumDrive-Cinema.exe'
.\dist\FerrumDrive-Cinema.exe
```

For the checked GNU/LLD build flow, see [build-gnu.ps1](build-gnu.ps1) and [Build from source](#build-from-source).

## Set Up the Vault

1. Launch `FerrumDrive-Cinema.exe` as your normal Windows user (the application requires Windows x64, Microsoft Edge WebView2, and a writable `D:\FerrumDrive\data` directory). Confirm **Home** opens offline.
2. Visit [Telegram API development tools](https://my.telegram.org) and create your own Telegram application. On the **Telegram** page in FerrumDrive, choose **Sign in with Telegram** and enter your API ID, API hash, international phone number, Telegram code, and two-step verification password if prompted. The saved session is protected by Windows DPAPI for the current Windows user.
3. Click **Create private channel** to create a dedicated single-member private broadcast channel titled **FerrumDrive Vault**. Keep it private with auto-delete off and its channel description intact.
4. In **Home** or **File Manager**, upload a small non-sensitive file and use **Save copy** to recover it to a different folder. Compare hashes with `Get-FileHash -Algorithm SHA256 -LiteralPath '<file>'`.
5. In **Recovery**, export an encrypted `.fdr` recovery file with a strong unique passphrase (at least 16 characters) and export a fresh copy after additions to your vault. Keep the passphrase separately and retain independent backups of irreplaceable files.

See [Telegram's API registration guide](https://core.telegram.org/api/obtaining_api_id) and [Telegram API terms](https://core.telegram.org/api/terms).

## Enable Persistent Read/Write Explorer Drive

The application, uploads, downloads, media viewer, and recovery controls work without mount components. To mount as a Windows Explorer drive (`T:` by default):

1. Obtain WinFsp from [WinFsp downloads](https://winfsp.dev/rel/), check its Authenticode signature with `Get-AuthenticodeSignature -LiteralPath '<installer.msi>'`, and install it after your review.
2. Obtain the official Windows x64 rclone ZIP from [rclone downloads](https://rclone.org/downloads/), verify its checksum, extract it to a trusted folder on `D:`, and compute `rclone.exe`'s SHA-256:
   ```powershell
   Get-FileHash -Algorithm SHA256 -LiteralPath '<path-to-rclone.exe>'
   ```
3. In **Drive settings**:
   - Choose `rclone.exe`, enter its 64-character SHA-256 digest, and click **Save bridge settings** (FerrumDrive verifies the digest on save and again before every launch).
   - Select your drive letter (`E:`–`Z:`), encrypted read cache limit (MiB), and optional **Start with Windows**, **Automatically connect and mount drive on startup**, and **Automatically reconnect** toggles, then click **Save settings**.
4. Click **Mount drive** in the sidebar, then **Open Explorer**.
   - Closing the main window minimizes FerrumDrive to the Windows system tray while keeping `T:` mounted and background sync active.
   - Relaunching `FerrumDrive-Cinema.exe` restores and focuses the running window.
   - Use the system tray menu (**Open FerrumDrive**, **Open Drive**, **Mount Drive**, **Unmount Drive**, **Exit FerrumDrive**) or **Quit FerrumDrive** in Drive settings to unmount cleanly and exit.

Runtime data (`vault.fd`, `settings.json`, `telegram.dpapi`, `sync-queue.fd`, `cache/`, `write-cache/`, `rclone-vfs/`, and `webview/`) lives under `D:\FerrumDrive\data`.

## Control Transfers & Background Sync

Use **Transfers** to monitor uploads, Explorer reads, and background sync progress (bytes, percentage, speed, and phase). Pause takes effect at the next chunk boundary; Resume continues from retained checkpoints; Cancel requests confirmation before discarding staging owned by that transfer.

For queued Explorer writes, FerrumDrive checkpoints every confirmed 4 MiB chunk in `sync-queue.fd` and retries automatically with exponential backoff after network interruptions. A file is reported as **Encrypted & Synced** only after all chunks are uploaded and committed to `vault.fd`.

## Recover on a Fresh Installation

In an empty FerrumDrive vault, open **Recovery**, select **Import recovery file**, and enter your recovery passphrase. Sign in as the original channel owner. If Telegram requires a fresh access hash for the new session, create a temporary private invite link for that same channel in Telegram, paste it into **Restore channel access**, and revoke the invite link afterward.

## Build from Source & Run Tests

Use a Windows x64 Rust toolchain (`msvc` or `gnu` with LLD/MinGW via `build-gnu.ps1`). To run the offline verification suite:

```powershell
cargo test --offline --locked --no-default-features
cargo test --offline --locked --no-default-features --features telegram --test recovery
cargo test --offline --locked --bin FerrumDrive
```

To run the `rclone` WebDAV R/W loopback test, set `FERRUM_TEST_RCLONE` to your verified `rclone.exe` path before running `cargo test --offline --locked --bin FerrumDrive`. See [AUDIT.md](AUDIT.md) for security and verification notes.
