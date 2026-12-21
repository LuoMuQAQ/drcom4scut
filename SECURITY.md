# Security Policy

## Supported Versions

Security fixes are provided on the `main` branch and the latest Windows release series.

| Version | Supported |
| --- | --- |
| `0.4.x` (latest release / `main`) | Yes |
| `< 0.4.0` | No |

## Reporting a Vulnerability

If you discover a security vulnerability in TideLink (for example, in the installer/uninstaller transaction logic, privilege boundaries, DPAPI settings handling, or authentication core):

1. **Prefer private reporting**: Open a private security advisory via GitHub Security Advisories on [`LuoMuQAQ/drcom4scut`](https://github.com/LuoMuQAQ/drcom4scut/security/advisories/new).
2. If private advisories are unavailable, open an issue without disclosing exploit details and request a private contact channel.
3. Please include reproduction steps, affected version, Windows version, and any relevant logs (with campus credentials redacted).

## Verifying Official Releases

1. Download binaries only from the official [GitHub Releases](https://github.com/LuoMuQAQ/drcom4scut/releases) page.
2. Verify the SHA-256 hash of downloaded binaries against the published `SHA256SUMS-native-<version>.txt` file:
   ```powershell
   Get-FileHash .\TideLink-Setup-0.4.2.exe -Algorithm SHA256
   ```
3. For releases signed via SignPath Foundation (see [`CODE_SIGNING_POLICY.md`](CODE_SIGNING_POLICY.md)), verify the Windows Authenticode signature before execution:
   ```powershell
   Get-AuthenticodeSignature .\TideLink-Setup-0.4.2.exe
   ```

## Security Design Summary

- **Credential protection**: Saved credentials are encrypted locally via Windows DPAPI (`CryptProtectData`, `CurrentUser` scope, `CRYPTPROTECT_UI_FORBIDDEN`) and passed in-process without command-line arguments or child environment variables.
- **Driver integrity**: Npcap is never bundled. When missing during interactive installation, Setup downloads the official Npcap 1.88 installer over HTTPS from `npcap.com` and verifies both a pinned SHA-256 hash and its Authenticode publisher before launching the official wizard.
- **Transactional installation & ACL hardening**: The installer validates target paths against system directories, network drives, and reparse points (symlinks/junctions), applies protected ACLs to installation and per-SID user data directories, and rolls back atomically on pre-commit failure.
