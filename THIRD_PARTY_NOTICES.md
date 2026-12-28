# Third-Party Notices & Archived References

FerrumDrive's own Rust, HTML, CSS, JavaScript source code, and original icon assets are licensed under the **Apache License, Version 2.0** ([LICENSE](LICENSE)). All third-party libraries and external tools retain their original licenses, listed below.

## 1. Rust & Tauri Dependencies (`Cargo.lock`)

FerrumDrive builds on `326` locked Rust crate dependencies for Windows x64 (`Cargo.lock`), including:

- **Tauri (`tauri`, `tauri-build`, `tauri-plugin-dialog`)** — Dual-licensed under `MIT OR Apache-2.0`.
- **Grammers (`grammers-client`, `grammers-mtsender`, `grammers-session`, `grammers-tl-types`)** — Dual-licensed under `MIT OR Apache-2.0`.
- **Cryptography & Networking (`chacha20poly1305`, `argon2`, `sha2`, `zeroize`, `hyper`, `tokio`, `serde`, `windows-sys`)** — Licensed under permissive licenses (`MIT`, `Apache-2.0`, `BSD-3-Clause`, `Zlib`, `Unicode-3.0`, `Unlicense`).
- **Mozilla Public License 2.0 (`MPL-2.0`) Crates (5 crates):**
  - `cssparser`
  - `cssparser-macros`
  - `dtoa-short`
  - `option-ext`
  - `selectors`
  - Under `MPL-2.0`, modifications to files covered by those crates remain subject to `MPL-2.0` file-level copyleft.

No GPL, AGPL, or LGPL Rust crates are linked into FerrumDrive.

## 2. External Windows Dependencies (Not Relicensed)

- **rclone** — **MIT License** ([vendor/LICENSE-rclone.txt](vendor/LICENSE-rclone.txt)). FerrumDrive does not bundle `rclone.exe` in source control; users obtain the official binary and verify its SHA-256 digest before use.
- **WinFsp** — **GPLv3 with FLOSS Exception** ([vendor/LICENSE-winfsp.txt](vendor/LICENSE-winfsp.txt)). WinFsp is installed separately by the user as a Windows kernel filesystem driver and invoked out-of-process by `rclone.exe`. Its FLOSS Exception explicitly permits interaction with Apache-2.0 software.
- **Microsoft Edge WebView2 (`WebView2Loader.dll` & Runtime)** — Subject to Microsoft's redistribution and runtime license terms (`WebView2Loader.dll` is signed by Microsoft Corporation and distributed alongside release builds).

## 3. Archived Upstream Inspiration References (Historical Provenance Only)

FerrumDrive was independently written in Rust/Tauri without copying code, assets, or UI from Tele2Drive or Xerife TeleDisco. For complete transparency and provenance preservation, their original license texts are archived unaltered (exact SHA-256 preserved) under `vendor/tele2drive/`:

- [vendor/tele2drive/LICENCA.txt](vendor/tele2drive/LICENCA.txt) — Xerife TeleDisco license (`Xerife Tech`)
- [vendor/tele2drive/LICENSE](vendor/tele2drive/LICENSE) — Tele2Drive English fork license (`dimzfrantic`)

Those archived files apply exclusively to Xerife TeleDisco and Tele2Drive and are **not** relicensed under Apache 2.0.
