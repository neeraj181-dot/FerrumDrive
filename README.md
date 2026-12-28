# FerrumDrive

**Turn your Telegram account into a personal Windows cloud drive.**

FerrumDrive is a Rust and Tauri desktop application that lets you store, organize and access files through your own private Telegram channel, with a cinematic media library and Windows File Explorer integration.

![FerrumDrive Cinema](docs/screenshots/cinema-home.png)

## Features

- Persistent read/write virtual drive in Windows Explorer
- Drag and drop, copy and paste, and direct file saving
- Cinematic video and photo library
- Background uploads and downloads
- Encrypted vault and resumable transfers
- System tray, automatic startup and reconnection
- File recovery and backup options

![FerrumDrive mounted as T: in Windows File Explorer](docs/screenshots/ferrumdrive-explorer.png)

*FerrumDrive (`T:`) appearing as a native Windows Explorer drive. The `1.00 PB` volume figure is a placeholder virtual capacity reported by the WebDAV mount; actual usable space and performance depend on your Telegram account, internet connection, and local encrypted cache.*

## Download

Visit the [GitHub Releases page](https://github.com/neeraj181-dot/FerrumDrive/releases) to check for the latest Windows release.

If no release is available yet, follow the build-from-source instructions below.

## System requirements

- Windows 10 or 11 (64-bit)
- Internet connection
- Telegram account
- Microsoft Edge WebView2 Runtime
- WinFsp and rclone for Explorer integration

## Installation

### Step 1: Install FerrumDrive

1. Download the Windows release ZIP and verify its published SHA-256 checksum.
2. Extract the ZIP into a folder of your choice.
3. Open **FerrumDrive.exe**.
4. Keep WebView2Loader.dll in the same folder.

If required, install the [WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/).

### Step 2: Connect Telegram

1. Visit [my.telegram.org](https://my.telegram.org/).
2. Sign in and open **API development tools**.
3. Create an application and obtain your API ID and API hash.
4. Open the Telegram tab in FerrumDrive.
5. Select **Sign in with Telegram** and enter your credentials.
6. Complete the verification process.
7. Select **Create private channel** to create your personal vault.

Never share your Telegram credentials or verification code.

### Step 3: Install Explorer dependencies

- [Download WinFsp](https://winfsp.dev/rel/) and install it.
- [Download rclone for Windows x64](https://rclone.org/downloads/).
- Verify the rclone ZIP using its [official release checksums](https://rclone.org/release_signing/) and extract it.

Open PowerShell in the extracted rclone folder and run:

```powershell
(Get-FileHash .\rclone.exe -Algorithm SHA256).Hash
```

Copy the complete 64-character hash.

### Step 4: Mount your drive

1. Open **Drive settings**.
2. Select **Choose rclone.exe**.
3. Paste the SHA-256 hash and save the bridge settings.
4. Choose an available drive letter, such as T:.
5. Click **Mount drive**.

![Drive settings](docs/screenshots/drive-settings.png)

Your new drive should appear in Windows File Explorer.

### Step 5: Start using FerrumDrive

Copy a small test file into the drive. In FerrumDrive, open **Transfers** and wait until it is marked **Encrypted & Synced**.

![File manager](docs/screenshots/file-manager.png)

## Automatic connection

Enable these options in Drive settings:

- Start with Windows
- Automatically connect and mount on startup
- Automatically reconnect

Closing the window keeps FerrumDrive running in the system tray. Use **Exit FerrumDrive** or **Unmount Drive** to safely disconnect.

## Build from source

Install [Rust](https://rustup.rs/), Git, and the required [Tauri Windows development tools](https://v2.tauri.app/start/prerequisites/).

```powershell
git clone https://github.com/neeraj181-dot/FerrumDrive.git
cd FerrumDrive
cargo build --release --locked
```

The executable will be available in the build output directory. Consult the project's build-gnu.ps1 for the alternative GNU/LLD build workflow.

## Troubleshooting

| Problem | Solution |
|---|---|
| Drive does not mount | Check WinFsp, rclone and Telegram connection. |
| Invalid SHA-256 | Calculate the hash for the exact rclone.exe you selected. |
| Drive letter unavailable | Choose a different unused drive letter. |
| App already running | Open FerrumDrive from the system tray. |
| File not synced | Check Transfers and internet connectivity. |
| App fails to launch | Check WebView2 Runtime. |

## Security and data

FerrumDrive protects its own vault records and staging with encryption. Its separate rclone write cache must also be protected if you store sensitive data.

A completed Explorer copy does not necessarily mean the Telegram upload is finished. Check the sync status before disconnecting.

Keep independent backups of important files and export an encrypted recovery file through the Recovery tab.

FerrumDrive is an experimental tool, not a replacement for a reliable backup. Performance depends on your internet connection and local storage.

## License

FerrumDrive's independently authored code is licensed under the **Apache License 2.0**. See [LICENSE](LICENSE), [NOTICE](NOTICE), and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

## Credits

Inspired by:

- [Tele2Drive](https://github.com/dimzfrantic/Tele2Drive) by dimzfrantic
- Xerife TeleDisco by [Xerife Tech](https://youtube.com/@xerifetech)

FerrumDrive is an unofficial third-party project and is not affiliated with Telegram.

## Support

Found a bug or have an improvement idea? Open a [GitHub issue](https://github.com/neeraj181-dot/FerrumDrive/issues).

Please remove credentials and personal information from screenshots and logs.
