# Security Policy

## Security Architecture Overview

FerrumDrive is designed so that encrypted vault data, session credentials, and local explorer mounting remain scoped to the active Windows user:

- **Authenticated Chunk Encryption:** Files are split into `4 MiB` chunks and encrypted with `XChaCha20-Poly1305` (`FD1\0` records), binding chunk identity and position via associated authenticated data (AAD), with per-chunk and whole-file SHA-256 verification.
- **Vault & Recovery Key Protection:** The vault catalog (`vault.fd`) and sync queue (`sync-queue.fd`) are sealed with the vault key wrapped via Windows DPAPI (`CryptProtectData` / `CryptUnprotectData`). Exported `.fdr` recovery files derive wrapping keys from a user passphrase using `Argon2id`.
- **Telegram Isolation:** FerrumDrive connects via your own Telegram `api_id` and `api_hash` (`grammers-client`), stores the session in Windows DPAPI (`telegram.dpapi`), and verifies ownership and invariants of a dedicated single-member private broadcast channel (`FerrumDrive Vault`).
- **Loopback WebDAV & Bridge Verification:** The Explorer WebDAV bridge listens strictly on `127.0.0.1` using a random per-mount 256-bit URL capability path. Before spawning `rclone.exe`, FerrumDrive opens it with `share_mode(1)` (denying concurrent writes) and verifies its SHA-256 digest against the user-approved hash.
- **Local Directory Hardening:** Vault and WebView2 directories must reside on a local drive letter (network UNC paths are rejected) and cannot be symlinks or junctions (reparse points are rejected).

## Known Threat-Model Boundaries

- **Same-user Windows code:** Windows DPAPI and a loopback `127.0.0.1` WebDAV listener do not isolate secrets from malicious software running under the same Windows user account.
- **Telegram metadata:** Telegram servers can observe connection timing, private channel ownership, message IDs, opaque `.fdc` ciphertext sizes, and encrypted record labels.
- **Interrupted uploads:** If an upload or network connection drops mid-transfer, orphaned ciphertext chunks may exist in the private channel without being committed to `vault.fd`. FerrumDrive does not confirm a file as **Encrypted & Synced** until all chunks are uploaded and verified.
- **Installed runtimes/drivers:** Microsoft Edge WebView2, WinFsp, and `rclone.exe` are external binaries verified outside the Cargo dependency tree. Always download official releases and verify their Authenticode signatures or publisher SHA-256 checksums.

## Supported Versions

Only the latest build on `main` receives security fixes.

## Reporting a Vulnerability

Please **do not open a public GitHub issue** for security vulnerabilities, cryptographic flaws, or credential-exposure bugs.

Instead:
1. Open a **Private Vulnerability Report** via the **Security → Advisories** tab in the GitHub repository, **or**
2. Contact the maintainer privately through GitHub with:
   - Affected file(s) and version/commit hash
   - Clear reproduction steps or proof of concept (using dummy data only)
   - Potential security impact

We will acknowledge reports promptly, validate the issue, and prepare a fix before public disclosure.
