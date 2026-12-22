# Code Signing Policy

This document describes the build, governance, privacy, and code signing policy for **TideLink** (repository: [`LuoMuQAQ/drcom4scut`](https://github.com/LuoMuQAQ/drcom4scut)).

## 1. Project Overview & Licensing

**TideLink** (formerly *drcom4scut Windows GUI*) is an open-source Windows x64 campus network authentication client (IEEE 802.1X EAPOL + Dr.COM UDP) for South China University of Technology (SCUT), independently maintained from the open-source authentication core [`SeaLoong/drcom4scut`](https://github.com/SeaLoong/drcom4scut).

- **License**: All TideLink Windows GUI, installer, and uninstaller components are distributed under the OSI-approved **GPL-3.0-or-later** license ([`drcom4scut-rs/LICENSE`](drcom4scut-rs/LICENSE)). The upstream core preserves its original [`LICENSE`](LICENSE) (LGPL-3.0) and Cargo metadata (`GPL-3.0-or-later`), and the combined distribution is governed by **GPL-3.0-or-later**.
- **No proprietary or dual-licensed code**: This repository contains only open-source code and open-licensed assets (see [`drcom4scut-rs/resources/licenses/NOTICE.txt`](drcom4scut-rs/resources/licenses/NOTICE.txt)). No commercial dual-licensing exists, and no third-party proprietary driver binaries (such as Npcap) are bundled or redistributed.

## 2. Scope of Signed Artifacts

Official Windows x64 release binaries produced exclusively by this repository's GitHub Actions workflows are covered by this policy:

1. `drcom4scutGUI.exe` (also published standalone as `TideLink-<version>.exe` and packaged in `TideLink-Portable-<version>-win-x64.zip`) — main Windows client.
2. `uninstall.exe` — native uninstaller embedded in Setup and installed alongside the client.
3. `TideLink-Setup-<version>.exe` — native Windows installer embedding the verified `drcom4scutGUI.exe` and `uninstall.exe` payloads.

When code signing is enabled in CI, inner payloads (`drcom4scutGUI.exe` and `uninstall.exe`) are signed before being embedded into `TideLink-Setup-<version>.exe`, which is then signed as the outer installer artifact.

> **Current status**: Official releases up to `windows-v0.4.3` are unsigned and distributed with `SHA256SUMS` checklists and matching source archives. Signed releases will only be published if a trusted code-signing certificate is integrated into CI in the future.

## 3. Privacy & Network Communication Policy

This program will not transfer any information to other networked systems unless specifically requested or configured by the user, or strictly required by the explicit functions documented below:

- **No telemetry, analytics, crash reporting, advertisements, or background update checks.**
- **Campus network authentication (`drcom4scutGUI.exe`)**: Communicates only with the user's local Ethernet/campus switch (Layer-2 IEEE 802.1X EAPOL via locally installed Npcap/WinPcap) and the user-configured campus authentication server and DNS servers (default: `s.scut.edu.cn`, configurable in `config.yml`).
- **Optional Npcap dependency installation (`TideLink-Setup-<version>.exe`)**: Only when the user interactively runs the installer and no compatible x64 Npcap/WinPcap driver is detected on the system, the installer downloads the official Npcap 1.88 installer over HTTPS from `npcap.com`, verifies its pinned SHA-256 digest and Authenticode publisher signature, and launches the official interactive Npcap setup wizard so the user can review and accept the Npcap license directly.
- **Local credential storage**: Usernames and remembered passwords are stored locally on disk encrypted with Windows DPAPI (`CryptProtectData`, `CurrentUser` scope, `CRYPTPROTECT_UI_FORBIDDEN`) under `<InstallDir>\data\users\<Windows-SID>\settings.v1.dat` (or `%LOCALAPPDATA%\drcom4scutGUI\settings.v1.dat` in portable mode). Credentials are never transmitted to any third-party service.

## 4. Privilege & Elevation Transparency

To aid security review, TideLink documents why Windows privileges are requested:

- **`drcom4scutGUI.exe` (`requireAdministrator`)**: Required on Windows to access the Npcap/WinPcap packet driver reliably for 802.1X EAPOL Layer-2 frames and to manage the optional Windows Task Scheduler logon task (`schtasks`) when the user enables "Start with Windows".
- **`TideLink-Setup-<version>.exe` (`asInvoker`)**: Runs the configuration UI unelevated to capture the originating user's Windows SID and preferences, then explicitly requests UAC elevation (`runas`) for a hardened transactional worker only after the user clicks install (to write `C:\Program Files\TideLink`, Start Menu/Desktop shortcuts, and the HKLM uninstall entry).
- **`uninstall.exe` (`asInvoker`)**: Elevates via UAC only when invoked, requires an explicit two-step confirmation click (blocking accidental `Enter`/`Esc` confirmation), removes only identity-verified managed files, preserves non-managed user files, and leaves shared Npcap drivers intact unless explicitly selected by the user.

## 5. Build, Verification & Signing Process

- **Trusted build system**: All release and signing builds run exclusively on **GitHub-hosted Windows runners** (`windows-2025`) in `LuoMuQAQ/drcom4scut` (see [`.github/workflows/tidelink-windows.yml`](.github/workflows/tidelink-windows.yml)).
- **Reproducible & audited inputs**: Dependencies are locked via `Cargo.lock` (`cargo --locked`), toolchain versions are pinned, and automated offline tests plus PE/manifest/icon/checksum tamper checks (`drcom4scut-rs/scripts/verify-native-release.py`, `test-verify-native-release.py`, `test-verify-source.py`) run before packaging.
- **No local signing**: Private signing keys are never exported or stored on developer machines. Signing requests are submitted only from GitHub Actions artifacts via `actions/upload-artifact` and `signpath/github-action-submit-signing-request`, and production release signing requires explicit manual approval in SignPath.

## 6. Team Roles & Governance

This is a single-maintainer open-source project. All accounts with write access to the GitHub repository or SignPath organization enforce Multi-Factor Authentication (MFA).

| Role | Members | Responsibilities |
| --- | --- | --- |
| **Committers / Authors** | `@LuoMuQAQ` | Maintains source code, creates release tags, and manages CI workflows. Community contributions are accepted via Pull Requests and merged only after maintainer review. |
| **Reviewers** | `@LuoMuQAQ` | Reviews all code changes, dependency updates, and release verification outputs prior to release. |
| **Approvers** | `@LuoMuQAQ` | Reviews build provenance and manually approves production signing requests in SignPath. |

## 7. Security & Vulnerability Reporting

See [`SECURITY.md`](SECURITY.md) for vulnerability reporting instructions and release verification steps.

## 8. Attribution

For official releases signed through the SignPath Foundation program:

> Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

---

### 中文摘要

本策略用于说明 **TideLink**（仓库 `LuoMuQAQ/drcom4scut`）的开源构建、隐私边界、权限用途与代码签名治理规则：
- 本项目为纯开源项目（组合发行遵循 **GPL-3.0-or-later**），不含任何闭源组件、商业双许可或广告/遥测行为，亦不打包闭源 Npcap 安装包；
- 账号密码仅使用 Windows DPAPI（当前用户作用域）本地加密保存，网络通信仅限于用户发起的校园网 802.1X/Dr.COM 认证及缺少驱动时从 `npcap.com` 官方下载并经 SHA-256 与 Authenticode 核验的 Npcap 安装程序；
- 正式签名产物仅通过 GitHub 托管 Actions 流水线构建并提交 SignPath 云端 HSM 签名，私钥不落本地，且所有仓库与签名审批账号（`@LuoMuQAQ`）均强制启用 MFA。
