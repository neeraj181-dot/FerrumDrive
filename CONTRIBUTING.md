# Contributing to FerrumDrive

Thank you for your interest in improving FerrumDrive.

> **Licensing:** FerrumDrive's source code is licensed under the **Apache License, Version 2.0** ([LICENSE](LICENSE)). By submitting a contribution, you agree that your contribution will be licensed under the same terms (see Section 5 of `LICENSE`) and preserve all attribution and third-party notices in [NOTICE](NOTICE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md). Do not include any copied third-party code under incompatible licenses.

## Development Prerequisites (Windows 10/11 x64)

- [Rust](https://rustup.rs/) (`stable-x86_64-pc-windows-msvc` or `stable-x86_64-pc-windows-gnu`)
- Microsoft C++ Build Tools (Desktop development with C++ & Windows SDK) for MSVC builds, or LLVM-MinGW / WinLibs for GNU builds
- Microsoft Edge WebView2 Runtime
- Optional for end-to-end Explorer mount testing: verified `rclone.exe` and signed [WinFsp](https://winfsp.dev/rel/)

## Coding & Security Expectations

- **No secrets or personal data:** Never commit Telegram `api_id` / `api_hash` values, `.dpapi` sessions, `.fd` / `.fdr` / `.fdc` vault files, `settings.json`, or `data/` folders.
- **No unverified binaries or bundled drivers:** Do not commit `.exe`, `.dll`, `.msi`, or `.zip` payloads. Keep third-party license notices in `vendor/` intact.
- **Preserve encryption & integrity checks:** Every stored chunk is authenticated with `XChaCha20-Poly1305` and verified via SHA-256. Changes to `storage.rs`, `drive.rs`, `sync.rs`, or `mount.rs` must keep backward compatibility with existing vaults (`D:\FerrumDrive\data` or `%LOCALAPPDATA%\FerrumDrive\data`).
- **Keep `D:\` optional for new users:** Do not hardcode drive-letter requirements in new code paths; support `FERRUMDRIVE_DATA_DIR`, legacy `D:\FerrumDrive\data` detection, and standard `%LOCALAPPDATA%\FerrumDrive\data`.

## Running Tests Before Opening a Pull Request

```powershell
# 1. Fast offline crypto, catalog, and recovery tests
cargo test --offline --locked --no-default-features

# 2. Windows DPAPI, bridge SHA-256 persistence, portable root, and single-instance tests
cargo test --offline --locked --no-default-features --features telegram --test recovery

# 3. Full binary unit & loopback WebDAV tests
cargo test --offline --locked --bin FerrumDrive
```

If you also want to verify the `rclone.exe` read/write loopback test locally:

```powershell
$env:FERRUMDRIVE_TEST_RCLONE = 'C:\path\to\verified\rclone.exe'
cargo test --offline --locked --bin FerrumDrive
```

Use disposable test data only—never point tests at a live personal vault.

## Pull Request Checklist

1. Explain the problem, root cause, and user impact clearly.
2. Keep changes focused and preserve existing UI styling and vault compatibility.
3. Confirm all test commands above pass cleanly after your final edit.
4. Confirm `git status` contains zero credentials, binaries, caches, or user files.
