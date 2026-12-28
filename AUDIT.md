# FerrumDrive audit

## Local source and dependencies

- Original Tele2Drive tree inspected at commit `4dc2b73a3426addabc7f0a7f5c1bb016c4d7e364`. The original license texts were copied intact. Tele2Drive's updater, embedded credentials, chat-import flow, rclone binary and WinFsp installer were excluded.
- The Windows build resolves 300 registry packages in the normal and build dependency tree, including 41 packages with build scripts. The build used Cargo's locked checksums and offline compilation after fetching source from crates.io. The installed Rust toolchain was used with LLVM-MinGW 20261215 for resource compilation and import library generation. Its Windows x64 archive SHA-256 was verified as `3a8a99a53ba23f48e8f9c41214e3170a97aeb1b0b7d9dd2eb4e2c514669a2797`. [LLVM-MinGW release](https://github.com/mstorsjo/llvm-mingw/releases/tag/20261215)
- A version-range scan of the Windows x64 normal/build dependency tree found no matching published advisories in RustSec snapshot `a2b2d223778c83426a56eee2f20ae3eb3127c50e`. This scan checks published Rust crate advisories and is not a comprehensive source-code or operating-system audit. The Cargo metadata overapproximation included an unmaintained chrono version outside the Windows normal/build tree. [RustSec advisory database](https://github.com/RustSec/advisory-db)
- RustCrypto XChaCha20-Poly1305 authenticates 4 MiB chunks with file ID and chunk position as associated data. SHA-256 verifies each chunk and the full recovered file. Windows DPAPI protects the vault key and saved Telegram session. The encrypted recovery envelope derives a wrapping key from the passphrase using Argon2id.
- No rclone or WinFsp payload is shipped. Those packages and Microsoft WebView2 are outside the Cargo advisory scan. Preserve the original attribution and have the licenses reviewed before distributing the application.

## Network and data paths

| Trigger | App network behavior |
| --- | --- |
| Startup and settings | Local files and packaged WebView assets. No application update requests, external UI assets, telemetry endpoint or automatic Telegram connection. |
| Sign-in or saved-session connect | MTProto through Grammers to Telegram's datacenters. Account authorization and own-account identity only. |
| Create, transfer or restore | The exact saved dedicated private channel. FerrumDrive does not request dialog listings, subscribe to account update handling, import chats, or delete Telegram messages. Telegram may deliver unsolicited updates at the protocol level. |
| Mount | An explicitly approved external rclone process reads from an HTTP WebDAV listener on `127.0.0.1`, using a random, per-mount path capability. The stability build exposes decrypted file ranges through a read-only mount. Directory metadata comes from a snapshot of committed entries. The bridge uses no disk cache or configured proxy. |
| Disconnect or exit | Active Telegram connections and the listener are closed. Normal exit terminates the bridge process. |

WebView2 is an installed Microsoft runtime. Its own servicing and system traffic are outside FerrumDrive's application network restrictions. A loopback mount is intended for the Windows user session and any local process that can act as that user. Windows DPAPI does not isolate secrets from code already running as that same Windows user.

Telegram may observe timing, channel ownership, ciphertext sizes, message IDs and opaque record tags. A message delivered just before an interruption can exist without its catalog checkpoint, and a retry can create a duplicate encrypted record that FerrumDrive never automatically deletes. Authenticated catalog and chunk checks detect unintentional or malicious modification but cannot restore missing Telegram messages.

## Local verification

- The Windows x64 release linked successfully with LLVM LLD. Its PE header enables address-space randomization and data execution prevention. The release includes the Microsoft-signed WebView2 loader from the locked SDK dependency. The local executable and loader hashes are recorded in `dist\SHA256SUMS.txt`.
- Both dummy-data tests passed on Windows. The tests encrypted and restored a multi-chunk file byte for byte, rejected changed and reordered chunks, rejected a wrong recovery passphrase, preserved the source, enforced the read cache cap and rejected a modified DPAPI blob.
- The verified release opened a FerrumDrive window with a Microsoft WebView2 child and a profile in the application data directory. Three idle-startup socket snapshots showed no sockets owned by FerrumDrive or its WebView2 children. Snapshot sampling does not capture all transient traffic.
- Verification used offline fixtures and did not require account credentials or a live mount.


The transfer update passed one isolated loopback download test with dummy bytes. It exercised pause, resume, rejection of unconfirmed cancellation, and confirmed cancellation while a chunk was pending. The HTTP response ended early and the job reached Cancelled within the test timeout. Native Explorer and live Telegram transfers were outside this verification.


## Mount stability investigation

The previous PROPFIND and HEAD path took the vault mutex. The revised handlers use a committed-files snapshot published after a successful catalog write. Remote authorization and fetches have separate short deadlines, and mounted writes are disabled to keep upload confirmation and Telegram completion out of Windows filesystem calls. Unmount cancels Explorer reads, closes the loopback listener and clients, and bounds the wait for the owned rclone process.

The mount stability build passed three new isolated loopback tests. Depth 0 and Depth 1 PROPFIND and a case-insensitive HEAD returned while the vault lock was deliberately held, and PUT returned 405. The approved rclone executable parsed a Depth 1 listing over loopback. Shutdown cancelled an Explorer transfer and closed a pending HTTP request. The previous interrupted transfer test was not rerun. Native Explorer has not been retested.

