# FerrumDrive

FerrumDrive is a personal Windows adaptation of Tele2Drive by dimzfrantic and Xerife TeleDisco by Xerife Tech. The original Tele2Drive checkout was inspected at commit `4dc2b73a3426addabc7f0a7f5c1bb016c4d7e364`. The license texts are included verbatim. `LICENCA.txt` is authoritative. This repository is a private personal source backup. Review the original license before any public distribution.

## Installation (Windows 10/11, x64)

This private repository contains the **FerrumDrive Cinema source code**, not a prebuilt installer or any Telegram account data. If you already have the local Cinema executable, you can use that instead of rebuilding.

### 1. Install the build prerequisites

- [Git for Windows](https://git-scm.com/download/win)
- [Rust (stable, Windows MSVC toolchain)](https://rustup.rs/)
- [Microsoft C++ Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) with the **Desktop development with C++** workload and Windows SDK.
- [Microsoft Edge WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) if it is not already installed.

See the [Tauri Windows prerequisites](https://v2.tauri.app/start/prerequisites/) for details. Use official downloads; do not install an unverified driver.

### 2. Clone and build

Open PowerShell. Clone into a new folder rather than overwriting an existing FerrumDrive installation. Sign in to GitHub through its supported authentication flow if prompted (the repository is private).

```powershell
git clone https://github.com/neeraj181-dot/FerrumDrive.git D:\FerrumDrive-source
cd D:\FerrumDrive-source
rustup toolchain install stable-x86_64-pc-windows-msvc
cargo +stable-x86_64-pc-windows-msvc build --release --locked
```

The release executable is built at `target\release\FerrumDrive.exe`. Keep any `WebView2Loader.dll` produced by the build alongside it. The source contains the Cinema interface; the executable name from Cargo may remain `FerrumDrive.exe`.

```powershell
New-Item -ItemType Directory -Force dist | Out-Null
Copy-Item -LiteralPath 'target\release\FerrumDrive.exe' -Destination 'dist\FerrumDrive-Cinema.exe'
if (Test-Path 'target\release\WebView2Loader.dll') {
    Copy-Item -LiteralPath 'target\release\WebView2Loader.dll' -Destination dist
}
Get-FileHash -Algorithm SHA256 -LiteralPath 'dist\FerrumDrive-Cinema.exe'
.\dist\FerrumDrive-Cinema.exe
```

The standard MSVC build instructions are provided for a fresh workstation; the original verified personal release used the LLVM-MinGW build path described in [Build from source](#build-from-source). If the standard build fails, refer to that section and `build-gnu.ps1` rather than changing system security settings.

### 3. Connect and use FerrumDrive

1. Open [Telegram API development tools](https://my.telegram.org), sign in, and create your own Desktop application. Keep the API ID/hash and login code private.
2. In FerrumDrive, open **Telegram → Sign in with Telegram**. Use your own credentials, then create or reconnect to your dedicated private storage channel.
3. Open **Vault** and upload one small, non-sensitive file. Wait for **Complete**, then use **Save copy** to recover it and verify that it opens correctly. Keep originals and export recovery metadata.
4. To browse in File Explorer, follow [Enable Explorer access](#enable-explorer-access-after-approval) to verify rclone and WinFsp, configure an unused drive letter such as T:, and mount the drive.

**Important:** the Cinema build mounts the Explorer drive read-only. Upload through FerrumDrive's window; direct drag-and-drop into T: is not supported in this stable version. The encrypted cache is local working space, not a cloud-storage quota. Telegram retention and account limits still apply.

## Set up the vault

1. Close the previous FerrumDrive window and launch the executable you built for Cinema as your normal Windows user. The app needs Windows x64, Microsoft Edge WebView2 and a writable application data directory. Keep the Microsoft-signed `WebView2Loader.dll` beside the executable and use `dist\SHA256SUMS.txt` to check both files. Confirm **Home** opens offline.
2. Visit [Telegram API development tools](https://my.telegram.org) and create your own Telegram application. On the **Telegram** page in FerrumDrive, choose **Sign in with Telegram**. Enter your API ID, API hash, international phone number, Telegram code and two-step verification password if prompted. Enter these only in the app. The API hash is used for the login request, and the saved session is protected by Windows DPAPI for the current user.
3. Click **Create private channel**. This creates a new, single-member broadcast channel titled **FerrumDrive Vault**. Leave it private, with auto-delete off, and keep the channel description in place. An existing Tele2Drive channel is separate.
4. In **Vault**, upload a harmless file and use **Save copy** to recover it to a different folder. Compare source and copy with `Get-FileHash -Algorithm SHA256 -LiteralPath '<file>'` for each path. If an upload is interrupted, click **Resume** and select the same unchanged file. If a **Save copy** transfer is interrupted, choose the same file again. The app authenticates saved chunks before reusing them and verifies the file before publishing the copy.
5. In **Recovery**, export a `.fdr` recovery file with a strong, unique passphrase. Export a fresh copy after additions to the vault. The recovery file protects the catalog and master key, while the chunks remain in Telegram. Keep the passphrase separately and retain the original files or another independent backup. Telegram can impose limits, throttle requests, remove content or suspend accounts.

See [Telegram's API registration guide](https://core.telegram.org/api/obtaining_api_id) and [Telegram API terms](https://core.telegram.org/api/terms).

## Enable Explorer access after approval

The app and its upload, save and recovery controls work without mount components. Mounting uses the same bridge family as Tele2Drive, scoped to a private local connection. Provide your own copies through the following steps.

1. Obtain WinFsp through its official download page. Check the download's Authenticode status with `Get-AuthenticodeSignature -LiteralPath '<installer.msi>'` and review the signer details. Install the driver only after your explicit approval. [WinFsp downloads](https://winfsp.dev/rel/)
2. Obtain the Windows x64 rclone ZIP from its official release. Verify the ZIP with the release's published checksum before extracting it to a trusted local folder. Compute the extracted executable's SHA-256 with `Get-FileHash -Algorithm SHA256 -LiteralPath '<path-to-rclone.exe>'`. [rclone downloads](https://rclone.org/downloads/), [rclone mount documentation](https://rclone.org/commands/rclone_mount/)
3. In **Drive settings**, choose the verified `rclone.exe`, enter its SHA-256 and save an unused drive letter. The default is **T:** and the encrypted read cache defaults to 512 MiB. The app checks the executable again at launch.
4. Select **Mount drive** in the sidebar, then **Open Explorer**. This stability build mounts the vault read-only for listing and downloads. Upload through FerrumDrive or drop files onto its window. Mounted writes are disabled because a Windows filesystem close can wait for a WebDAV upload to complete. **Unmount** cancels mount reads and stops only the FerrumDrive bridge, and **Disconnect** unmounts it and closes the active Telegram connection. The DPAPI-protected session remains available for a later explicit connection. To revoke the stored authorization, use Telegram's Devices screen.

The runtime data, WebView2 profile and encrypted read cache live in the application data directory. Encrypted in-progress download checkpoints are separate from the read cache and may require working space up to the file size. FerrumDrive removes its checkpoint after successful export. Export writes a decrypted file only to the folder you select. Available spaces, message retention and throughput depend on Windows and Telegram.

## Control transfers

Use **Transfers** to see the filename, bytes, percentage, speed and status. Pause takes effect at the next chunk boundary. Resume continues from the retained checkpoint. Cancel asks for confirmation before discarding staging owned by that transfer. Already acknowledged Telegram messages may remain unreferenced after cancellation. FerrumDrive keeps originals, completed vault entries and existing destination files.

For an Explorer download, cancellation closes the incomplete response and the bridge reports a file I/O failure. A paused or stalled Explorer read has a short deadline and can end with an I/O error. Use Save copy in FerrumDrive for downloads you intend to pause for longer. App transfers can also be resumed after restart by choosing the same source or destination.

## Recover on a fresh installation

In an empty FerrumDrive vault, select **Import recovery file** and supply the recovery passphrase. Sign in as the original channel owner. If Telegram requires a new access hash for the new session, create a temporary private invite link for that same channel in Telegram, paste it into **Restore channel access**, and revoke it in Telegram after validation. FerrumDrive checks the exact saved channel and accepts the link only for an account already in the channel. It never joins from the link. Save a trial copy and verify its SHA-256 against an independently kept copy. A recovery file can restore files recorded at the time it was exported, provided the channel and referenced messages remain available.

## Build from source

Use a Windows x64 Rust toolchain and a Windows resource compiler. The usual MSVC build uses the Visual C++ build tools and Windows SDK. Run `cargo build --release --locked` from this directory, then copy `target\release\FerrumDrive.exe` and its `WebView2Loader.dll` if emitted, into `dist`. For a checked GNU build, the toolchain script also accepts a local, previously verified LLVM-MinGW `bin` directory.

Run the offline dummy-data encryption and recovery tests with `cargo test --offline --locked --no-default-features` after fetching the locked dependencies. The GNU script runs those tests before it builds the desktop executable. See [AUDIT.md](AUDIT.md) for verification scope.
