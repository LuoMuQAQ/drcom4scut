# <img src="drcom4scut-rs/resources/app.svg" width="36" height="36" alt="潮生"> TideLink

> **English Summary (for reviewers & international users)**  
> **TideLink** (formerly *drcom4scut Windows GUI*) is a free, open-source Windows x64 campus network authentication client (IEEE 802.1X EAPOL + Dr.COM UDP) for South China University of Technology (SCUT), written in Rust / Win32 and independently maintained from [`SeaLoong/drcom4scut`](https://github.com/SeaLoong/drcom4scut).  
> - **License**: [GPL-3.0-or-later](drcom4scut-rs/LICENSE) (pure open source, no proprietary code, no bundled Npcap binary).  
> - **Privacy**: No telemetry, analytics, ads, or third-party data transmission; credentials are encrypted locally with Windows DPAPI (`CurrentUser`).  
> - **Security & Code Signing**: See [CODE_SIGNING_POLICY.md](CODE_SIGNING_POLICY.md) and [SECURITY.md](SECURITY.md). Official releases are published on [GitHub Releases](https://github.com/LuoMuQAQ/drcom4scut/releases) with `SHA256SUMS` and source archives built via GitHub-hosted Actions.

---

**TideLink** 是面向 Windows 的校园网认证客户端，原名 drcom4scut Windows GUI。自 **0.4.2** 起正式启用 TideLink 名称、安装包名及默认安装目录 `C:\Program Files\TideLink`（若检测到旧版安装在 `C:\Program Files\drcom4scutGUI`，安装器会自动迁移用户配置并清理旧目录，非受管文件会安全保留），同时保留 `drcom4scutGUI.exe` 内部入口名、配置格式与自启标识。0.4.1 及更早版本仍保留原文件名。

本项目基于 [SeaLoong/drcom4scut](https://github.com/SeaLoong/drcom4scut) 独立维护，感谢原作者提供认证核心。

Windows 客户端采用 Win32 / GDI / GDI+ 自绘紧凑界面，认证、心跳、托盘和主窗口在同一进程中运行，保留既有认证协议及设置格式。

## 下载和安装

[下载安装版 TideLink-Setup-0.4.2.exe](https://github.com/LuoMuQAQ/drcom4scut/releases/download/windows-v0.4.2/TideLink-Setup-0.4.2.exe)。新装默认安装到 `C:\Program Files\TideLink`，也可自行选择本地目录；旧版 `0.4.1` 及以前位于 `C:\Program Files\drcom4scutGUI` 的客户端会自动迁移数据并清理旧程序。

[下载便携版 TideLink-Portable-0.4.2-win-x64.zip](https://github.com/LuoMuQAQ/drcom4scut/releases/download/windows-v0.4.2/TideLink-Portable-0.4.2-win-x64.zip)。请先退出旧客户端，完整解压后运行 `drcom4scutGUI.exe`。系统需已有兼容的 x64 Npcap / WinPcap 驱动。便携模式数据位于 `%LOCALAPPDATA%/drcom4scutGUI`，不会随解压目录移动。

Windows 可执行文件未签名。可在 [0.4.2 发布页](https://github.com/LuoMuQAQ/drcom4scut/releases/tag/windows-v0.4.2) 下载对应源码和 SHA-256 校验清单。

安装器自动检测兼容 x64 Npcap / WinPcap。缺少时从官网下载 Npcap 1.88，核验 SHA-256 与 Authenticode 后启动官方安装窗口。免费 Npcap 需要在官方窗口确认许可和安装，不能全静默安装；本项目不内嵌或再分发 Npcap 安装包。

开始安装或覆盖升级时，安装器会请求当前 Windows 会话中的客户端正常下线并退出，包括从其他目录运行的便携版。校园网连接会暂时中断。如果 8 秒内仍未退出，安装器会在替换文件前停止。请从托盘退出客户端后重试。单独重试驱动安装不触发此流程。

## 终端安装与升级

以下是正式版 0.4.2 的下载包示例，在**管理员 PowerShell** 中执行。终端模式需要系统已有兼容的 x64 Npcap / WinPcap，缺少时返回错误，使用不带参数的图形安装器安装驱动即可。

```powershell
$p = Start-Process -FilePath .\TideLink-Setup-0.4.2.exe `
    -ArgumentList '--install --json' -PassThru `
    -RedirectStandardOutput .\install-result.json
$p.WaitForExit()
$p.ExitCode
Get-Content .\install-result.json
```

`--install`（或 `--silent`）不显示安装窗口，也不会弹出 UAC，需事先打开管理员终端。默认沿用已安装目录进行覆盖升级，保留用户设置和原有快捷方式选项；新安装默认位于 64 位 Program Files。升级时会停止旧客户端，网络可能短暂断开。

可追加 `--install-dir="D:\Campus Client"` 指定目录（已有安装时仍需使用原目录）；追加 `--launch` 在安装后静默启动客户端，自动连接按原“自动登录”设置执行。默认只安装。`--help` 查看帮助，`--version` 查询版本，`--json` 输出包含 `ok`、`version`、`installDir` 和 `exitCode` 的单条 JSON。

| 退出码 | 含义 |
| --- | --- |
| 0 | 安装成功 |
| 2 | 参数错误 |
| 740 | 需要管理员终端 |
| 1603 | 安装失败或缺少兼容驱动 |
| 1618 | 另一安装或卸载正在进行 |

不带参数运行安装包时打开图形安装界面。安装器会自动创建开始菜单快捷方式，桌面快捷方式可在安装前选择。安装成功且驱动就绪后，可在完成页关闭默认开启的“安装后打开客户端”。

## 功能

- 原生 Win32 主窗口、安装器和卸载器共用 352 × 392 DIP 布局、校园插画和浅深色主题。登录、连接状态、偏好设置共用同一窗口尺寸，已连接时隐藏凭据输入框。
- 账号和密码由 Windows 原生 EDIT 处理。网卡下拉列表沿用当前窗口的配色，先显示缓存，再在后台刷新。可用滚轮或方向键浏览，按 Enter 选择、Esc 取消。安装、卸载同样使用 Win32。
- 隐藏控制器与按需主窗口分离：静默自启只运行后台控制器；关闭到托盘会销毁主窗口、字体、DIB、SVG 缓存和 GDI+ 会话，认证继续，重新打开时重建并恢复状态。
- 事件驱动绘制，无空闲动画或持续渲染；仅连接中运行轻量 spinner，并遵循系统“减少动画”设置。
- EAP/UDP 主循环在空闲时阻塞等待事件，收到报文或通知即唤醒；保留现有处理优先级和 10 ms 的工作线程检查兜底。
- Windows 接收通道在 Npcap 内核安装外层 EAPOL/目的 MAC cBPF，并等待驱动读事件；无报文时不再执行空读。驱动拒绝 cBPF、缺少读事件或 -1 超时不可用时自动回退到 250 ms 直接读，应用层仍保留外层 0x888e 过滤。
- UDP 每代独立接收认证通知，失效状态清除成功缓存，修复重连消息竞争。
- 静默自启不创建窗口，也不加载字体、位图、DC 或 GDI+；启用“保留系统托盘”后关闭窗口会释放全部 UI 资源。最小化保留窗口。
- 客户端默认申请管理员权限，可配置以最高权限运行的登录自启计划任务；自启时静默后台运行，任务栏尚未就绪时持续重试托盘，不弹出主窗口或启动提示。双击托盘或手动打开程序后显示窗口。
- 核心内部自动恢复，外层提供停滞检测和退避；只有 UDP 心跳成功才判定完整连接健康，EAP 心跳无法掩盖 UDP 停滞。EAP 认证成功后界面显示已连接。正常心跳和夜间定时等待不会被周期重启。
- 正常断开或退出时，取消并回收当前会话，尽力发送一次结束会话的 EAPOL-Logoff；断开后仍可切换账号和网卡再次连接。驱动永久阻塞时等待资源回收。强制结束、进程级崩溃或断电无法保证下线或界面存活。
- 密码设置使用 Windows DPAPI 保护，凭据通过进程内不可变会话配置提交，不使用命令行或子进程环境；日志与结构化连接状态独立。
- 安装版设置、配置及日志位于 `data/users/<Windows SID>`。新安装身份为 v2；从 v1 覆盖升级保留用户数据，按身份和哈希清理旧核心，不再创建 runtime 核心文件。
- 卸载时清理本安装的数据、快捷方式和 Windows 卸载入口。默认保留共享网络驱动，静默卸载也保留驱动。
- 卸载器根据检测结果显示“卸载 Npcap 驱动”或“卸载 WinPcap 驱动”。勾选后，确认页会提示对其他软件的影响。客户端清理成功后，卸载器会核验标准安装路径下登记的官方卸载程序及其发布者签名，再打开向导。请按向导完成卸载。未找到或无法核验官方程序时，可在 Windows 设置的“已安装的应用”中单独处理。
- 安装与卸载共用维护锁；校验产品身份、清理路径和重解析点；清理失败保留重试入口。

## 版本与来源

当前正式版本为 **0.4.2**，对应 Git 标签 `windows-v0.4.2`。

进程内认证库基于上游提交 `ef20ae5c71744eb9e096f5e586713490ba01f4ee`（核心自身版本 0.3.2），通过 Rust 路径依赖静态链接。Npcap Packet.dll 从可信系统目录动态加载，无需 Packet.lib。对应补丁见 `drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/PATCHES.md`；0.4.2 离线事务验收见 [第八轮验收报告](drcom4scut-rs/TIDELINK_0.4.2_ROUND8_REPORT.md)，0.4.0 架构验收见[单进程验收报告](drcom4scut-rs/SINGLE_PROCESS_REPORT.md)。

界面验证、资源测量和开关窗口压力测试见[原生界面测试报告](drcom4scut-rs/NATIVE_UI_REPORT.md)。

## 构建

主窗口、安装器和卸载器统一使用 Rust `nightly-2026-09-06-x86_64-pc-windows-gnu` 和 `x86_64-pc-windows-gnu` 目标，均使用系统字体。PATH 中需要 GNU windres / ar。构建输出目录需使用纯 ASCII 路径。

```powershell
cd drcom4scut-rs
$work = Join-Path $env:TEMP ('tidelink-build-' + [guid]::NewGuid().ToString('N'))
$env:LOCALAPPDATA = Join-Path $work 'appdata'
New-Item -ItemType Directory -Force $env:LOCALAPPDATA | Out-Null
$env:CARGO_TARGET_DIR = Join-Path $work 'test-target'
cargo +nightly-2026-09-06-x86_64-pc-windows-gnu test --locked --target x86_64-pc-windows-gnu --lib --bin drcom4scut-Setup --bin uninstall
powershell -NoProfile -File .\publish-setup.ps1 -BuildDirectory "$work\prod-target" -PayloadDirectory "$work\payload" -ReleaseDirectory "$work\release"
powershell -NoProfile -File .\publish-portable.ps1 -ReleaseDirectory "$work\release"
python scripts/verify-native-release.py "$work\release" "$work\payload"
```

在非管理员会话中可用发布预览 harness 检查 UI（使用示例凭据，跳过认证、真实设置和托盘）：

```powershell
cargo +nightly-2026-09-06-x86_64-pc-windows-gnu build --locked --release --target x86_64-pc-windows-gnu --example ui_preview
powershell -NoProfile -File scripts/capture-states.ps1
powershell -NoProfile -File scripts/ui-smoke.ps1
powershell -NoProfile -File scripts/ui-dpi.ps1
powershell -NoProfile -File scripts/measure-footprint.ps1
powershell -NoProfile -File scripts/stress-cycle.ps1 -Cycles 100
```

请使用纯 ASCII 临时路径；构建和校验需要 Python 3.12、Pillow 12.3.0 及 GNU objdump。以上产物位于 `$work\release`，安装包名为 `TideLink-Setup-0.4.2.exe`，GUI 为 `TideLink-0.4.2.exe`，便携 ZIP 为 `TideLink-Portable-0.4.2-win-x64.zip`。进程内认证库及构建说明见 [BUILD.txt](drcom4scut-rs/BUILD.txt)。不要在正在使用校园网的系统上直接测试开发构建。

历史 0.3.10 验证（不代表 0.4.1 实测）：除核心空闲等待回归外，新增外层 EAPOL 提前过滤、内核 cBPF 与读事件回归，覆盖短帧、普通帧、VLAN、目的 MAC、畸形 `bpf_hdr`、中断唤醒及回退路径。2026-11-24 在本机 100 Mbps 有线网络、单连接限速 3.5 MiB/s 下完成 A1/B1/B2/A2 各 60 秒的在线 ABBA 实测：两组匹配窗口的 NPF 读取分别从 4089.7 次/秒降至 0、从 3775.5 次/秒降至约 0.02 次/秒（降幅 ≥99.999%），读字节从约 4.3 MiB/s 降至 0/约 0，`bs_capt` 从 216,903/196,671 降至 0/1，`bs_drop` 均为 0；核心单核 CPU 分别降低 92.4% 和 95.2%。同一构建的冷启动验收在 7.33 秒完成首次认证，90 秒观察窗内回复 2 次 EAP Heartbeat(Response, Identity)，退出码 0，正式 GUI/HTTPS 已恢复；该 90 秒窗口未观察到 UDP `Heartbeat done.`，不作硬性结论。该实测只代表本机本次网络与负载，不覆盖网卡重启或睡眠唤醒。Windows 10022 的底层原因尚未确定。发行 EXE 未代码签名。

## 代码签名与安全策略

- 代码签名策略、构建治理、隐私与权限说明见 [CODE_SIGNING_POLICY.md](CODE_SIGNING_POLICY.md)。
- 安全漏洞反馈与发行校验说明见 [SECURITY.md](SECURITY.md)。
- 当前已发布的 `0.4.2` 及之前版本二进制未代码签名，可通过 Release 页面提供的 `SHA256SUMS` 校验完整性；后续通过 SignPath Foundation 审核并接入 CI 签名的正式版本将附带数字签名（*Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/)*）。

## 许可证

GUI / 安装器按 GPL-3.0-or-later 分发，见 `drcom4scut-rs/LICENSE`。保留上游原始 LICENSE；上游 Cargo 声明 GPL-3.0-or-later，而 LICENSE 文件为 LGPL-3.0，原始声明与文件均保留，当前组合发行按 GPL-3.0-or-later 处理。主程序、安装器和卸载器使用系统字体。可选 Noto Sans SC 资源使用 SIL OFL 1.1，Lucide 图标使用 ISC，详见 `drcom4scut-rs/resources/licenses/NOTICE.txt`。
