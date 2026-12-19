# Windows 0.4.0 单进程架构实施与验收报告

2026-12-19 完成单进程改造和源码复核。本文记录本地离线验证。复核改动及测试构建摘要见文末。发布时更新了便携包内的说明文件，正式附件请以 [0.4.0 校验清单](https://github.com/LuoMuQAQ/drcom4scut/releases/download/windows-v0.4.0/SHA256SUMS-0.4.0.txt) 为准。

## 实施基线与范围

- 基于 0.3.12 的 `cdd5b983a2199a774cfc00af184bd8df0f9b4184` 实施。
- 0.3.12 GUI 基线：`cargo test --locked --target x86_64-pc-windows-gnu --lib --bin drcom4scut-Setup --bin uninstall`，GUI 190、Setup 5、uninstall 4 通过，共 199 通过、7 ignored、0 失败。未运行会启动真实旧核心或修改生产 Run 值的 ignored 测试；未提供旧核心所需的 Packet.lib，未在本机重跑旧核心测试。
- 实施按库与配置隔离 → 动态驱动 → 会话收尾 → GUI 事件控制 → 升级、打包验证的顺序推进。`src/` 根 CLI、根 Cargo 清单和锁文件、根 Rust CI、历史 .NET 认证资源未改动。
- 未结束现有校园网客户端、发起真实认证或下线、改变网卡、安装/卸载软件与驱动、读真实账号密码或改真实偏好/自启。测试配置、构建、安装事务与产物均使用隔离目录；DPAPI 测试使用合成数据，注册表测试使用临时名称。

下文 `$work` 代表本次验证使用的隔离临时目录。产物及日志不随源码提交。

## 实现说明

1. `vendor/drcom4scut-0.3.2` 保留上游版本 `0.3.2`、来源 `ef20ae5c71744eb9e096f5e586713490ba01f4ee` 与原许可证；新增 `lib.rs`，GUI 通过路径依赖 `drcom_core` 链接。CLI 参数及独立程序在 `cli` feature；GUI 不依赖 CLI 或 SDK 构建，不使用凭据环境变量。
2. `npcap.rs` 从操作系统报告的 System32 路径加载 Packet.dll，优先 Npcap 子目录，通过与安装器共同使用的必需符号表校验，优化导出可选。IP Helper 的 IPv4 地址、前缀、MAC 与 Packet 设备 GUID 匹配。保留 8 条 cBPF、目的 MAC/外层 EAPOL 过滤、正常 64 KiB 缓冲、MinToCopy、读事件、兼容读；停止唤醒优先于驱动事件。设备收发端独立 Mutex，Packet 描述符可转移所有权，适配器只在两个端点均释放后关闭；模块由 Arc 保持至最后一次 FFI 调用。
3. `session.rs` 会话管理器分配单调 ID、进程级单会话租约，异步初始化。各 owner 拥有协议 worker 的 join handle，取消广播、睡眠/退避可唤醒；DNS 使用当前线程的异步 resolver runtime，取消后释放 runtime；UDP 有界读写检查保留 30/5 秒协议超时逻辑。UDP STOP/SLEEP 保留传输，QUIT 重建，EAP Relay 的订阅重放原子化，重试时清理成功材料。正常停止先关闭普通发送及全部 worker，再尽力发一次结束会话 Logoff。驱动/原生库永久阻塞时保留会话并等待，不假报已停止。
4. `SessionSnapshot` 保留会话 ID、序号、单调事件时间、最近心跳及持续健康区间。GUI `HealthMonitor` 从结构化快照获取健康，合并 PostMessage 通知加 2 秒兜底，日志关闭不改变状态。保留 30/120/180/600 秒门限及原重连退避。手动断开撤销意图，等完整回收后允许下一次连接；退出期间正常泵送消息。原生 UI 预览仍不认证、不操作真实托盘和设置。
5. 移除独立核心资源、解压、子进程环境、Job Object 及日志 tail 生产路径。旧同名进程检测仅用于拒绝冲突。安装身份 v2 不写 coreSha256 或 runtime 所有权；严格区分 v1/v2，原位置升级保留身份 ID/用户数据，身份和负载同事务，身份最后原子替换。v1 只清理实际哈希与清单匹配的旧核心，失败/无法确认保留并在安装结果提示；v2 不清理第三方 runtime 文件。维护等待正常退出，超时返回可重试错误。
6. GUI release 采用 `panic=unwind`，独立 worker/管理边界捕获 Rust panic 并停止整会话，不复用已损坏状态。单进程失去旧版父进程监护的进程级隔离：强杀、进程级崩溃、断电、原生库致命错误及永久阻塞时不能保证下线、GUI 存活或绝对退出时限。正常目标为结束 Logoff 约 1 秒、整体停止 3 秒；阻塞时留在停止状态，维护工具在 8 秒预算后提示重试。

## 编译、测试与复现

工具链 `nightly-2026-09-06-x86_64-pc-windows-gnu`，rustc `1.100.0-nightly (f248f4038796913873f11ca65b1b901e311c8dae)`，目标 `x86_64-pc-windows-gnu`。GNU windres/ar/objdump、Python 3 均可用。工作目录使用 ASCII 绝对路径，没有为新核心提供 Packet.lib 或 Npcap SDK。

从仓库根 PowerShell 可复现（请为再次验证另选新 `$work`，勿覆盖历史结果）：

```powershell
$tc = 'nightly-2026-09-06-x86_64-pc-windows-gnu'
$target = 'x86_64-pc-windows-gnu'
$work = Join-Path $env:TEMP ('drcom040-repro-' + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $work | Out-Null
$env:CARGO_TARGET_DIR = Join-Path $work 'target'
$env:LOCALAPPDATA = Join-Path $work 'test-localappdata'
$core = 'drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/Cargo.toml'
cargo "+$tc" test --locked --manifest-path $core --target $target --lib --no-default-features
cargo "+$tc" test --locked --manifest-path $core --target $target
cargo "+$tc" build --locked --manifest-path $core --target $target --no-default-features --features cli --bin drcom4scut
& "$env:CARGO_TARGET_DIR\$target\debug\drcom4scut.exe" --version
Set-Location drcom4scut-rs
cargo "+$tc" test --locked --target $target --lib --bin drcom4scut-Setup --bin uninstall
cargo "+$tc" test --locked --release --target $target --lib
cargo "+$tc" build --locked --release --target $target --features offline-tests --example ui_preview --example session_smoke
$preview = "$env:CARGO_TARGET_DIR\$target\release\examples\ui_preview.exe"
$smoke = "$env:CARGO_TARGET_DIR\$target\release\examples\session_smoke.exe"
& $smoke --cycles 100 --out (Join-Path $work 'session')
powershell -NoProfile -File scripts/session-evidence.ps1 -Exe $smoke -OutDir (Join-Path $work 'evidence')
powershell -NoProfile -File scripts/ui-smoke.ps1 -Exe $preview -OutDir (Join-Path $work 'ui-smoke')
powershell -NoProfile -File scripts/ui-dpi.ps1 -Exe $preview -OutDir (Join-Path $work 'dpi')
powershell -NoProfile -File scripts/stress-cycle.ps1 -Exe $preview -OutDir (Join-Path $work 'windows') -Cycles 100
powershell -NoProfile -File scripts/measure-footprint.ps1 -Exe $preview -OutDir (Join-Path $work 'footprint')
$payload = Join-Path $work 'payload'
$release = Join-Path $work 'release'
powershell -NoProfile -File publish-setup.ps1 -BuildDirectory $env:CARGO_TARGET_DIR -PayloadDirectory $payload -ReleaseDirectory $release
powershell -NoProfile -File publish-portable.ps1 -ReleaseDirectory $release
python scripts/verify-native-release.py $release $payload
python scripts/test-verify-native-release.py $release $payload $work
cargo "+$tc" tree --locked --target $target -e features
```

每条命令实际执行时检查退出码。`offline-tests` 仅用于示例，正式打包未开启此 feature。`build-core.ps1` 独立 CLI 构建亦已运行，`--version` 输出 `drcom4scut 0.3.2`，没有启动认证。锁文件比较：核心锁移除 10 个旧依赖名、无已有包版本变化；GUI 锁新增 147 个依赖名，原有版本仅产品版本和新增并存的 `windows-link 0.2.1` 变化，`cargo-tree.log` 中 Windows 目标有 `pnet_base`，无 `pnet_datalink` 和 `clap`。

实施阶段的测试计数如下。各构建独立统计，不将重复运行算作不同用例。

| 命令范围 | 通过 | 失败 | 忽略 | 日志（`$work`） |
| --- | ---: | ---: | ---: | --- |
| 核心 no-default-features lib | 32 | 0 | 1 | `core-final-check-nodefault.log` |
| 核心 default features（含 CLI 测试目标、文档测试均 0 项） | 32 | 0 | 1 | `core-final-check-default.log` |
| GUI debug lib | 172 | 0 | 3 | `gui-handoff-debug.log` |
| Setup debug | 5 | 0 | 1 | 同上 |
| uninstall debug | 4 | 0 | 1 | 同上 |
| GUI release lib | 172 | 0 | 3 | `gui-handoff-release.log` |
| release 实际控制器 + SessionManager 集成 | 1 | 0 | 0 | `controller-integration-release.log` |
| 明确筛选的 Setup、uninstall 离屏 snapshot | 2 | 0 | 0 | `maintenance-snapshots.log`（`maintenance-snapshots/`） |

其余 ignored 包含真实驱动设备、生产 Run 值、官方驱动下载/签名验证和本机驱动登记检测，按任务安全边界未无差别执行。例行构建、release 示例、独立 CLI、包校验均有独立退出码记录。

## A–L 验收证据及边界

以下“通过”限于实际运行的离线断言；未实测的硬件、网络和系统级行为不计入通过。

| 项 | 离线验证与证据 | 剩余限制 |
| --- | --- | --- |
| A | `dynamic_loader_reports_missing_wrong_arch_and_missing_exports`，安装器 `classify_probes` 系列测试及 PE 导入检查；缺文件、32 位头、系统 DLL 缺符号均有断言。可选符号测试使用临时惰性 DLL。 | 缺驱动的干净系统启动正式 GUI、Setup 和卸载器以及仅 wpcap 的系统实测未进行；兼容驱动实际回退未实测。 |
| B | `session_smoke` 通过生产 SessionManager + EAP/UDP 实际 decoder/encoder、relay、owner、发送接收线程与假 I/O；每次不同账号、密码、MAC，验证 MD5 和完整 UDP 心跳、两次独立 Logoff、无多代并发。`controller_owns_real_offline_session_through_disconnect_and_reconnect` 经过正式 Controller 的启动门、真实管理器与健康监控，用假 I/O 完成两代不同凭据/网卡的认证与断开。 | 真实切换网卡与校园网认证未实测；离线宿主不替代真实 GUI 网络端到端。 |
| C | `start_gate_blocks_initialization_duplicates_exit_and_retry_without_intent`、`hidden_draft_cannot_replace_session_or_save_unremembered_password`、`session_smoke` 双启动拒绝、重复取消、启动阻塞回收和再次启动；release 控制器集成通过实际 `cancel_intent/reap_session`，停止中拒绝启动，手动断开后不重试。UI 107 个断言。 | 实际带网络的 GUI 断开/维护退出竞争需隔离环境复现。 |
| D | `blocked_loopback_read_is_cancelled_without_waiting_thirty_seconds` 用真实 loopback socket，`dropping_process_cancels_idle_sender_and_parked_resender`、Npcap `timeout_and_wake_actions_do_not_read`、`session_smoke` 模拟 DNS、无路由、无设备、夜间等待、等待 EAP 以及阻塞初始化。卡住 3 秒时不准回收，解除后完成。 | 生产 DNS timeout、Windows 无路由错误、真实设备拔除和驱动永久阻塞模拟之外的系统行为仍需隔离验证。 |
| E | release `session_smoke` 管理线程、后台 worker 可控 panic 后重新登录，以及半启动失败注入；GUI `repeated_and_out_of_order_snapshots_cannot_restore_health`；原 relay 并发订阅/失效测试。 | 未独立注入 Win32 消息队列满、窗口销毁竞态或原生 ABI 致命异常；快照是权威状态，投递失败有 timer 兜底。 |
| F | `continuous_heartbeats_for_six_hours_never_restart`、`eap_heartbeats_cannot_hide_udp_waiting_for_a_success_that_never_arrives`、`unchanged_log_does_not_renew_health_or_mask_a_real_stall`、`unhealthy_intervals_break_stable_health_streak`、`scheduled_wait_survives_the_night_without_respawn`、`sleep_and_log_read_failure_grant_recovery_time`、30/31 秒轮询差及夜间等待明确结束测试使用模拟单调时间；原 2/5/15/30/60 秒退避及冷却测试保留。 | 模拟时间不是六小时真实联网；夜间实际时钟改变仍需实测。 |
| G | 原 EAP MD5 / Logoff、UDP checksum 样本、`EapRelay` 订阅/重放/失效、`decode_records_walks_aligned_records_and_rejects_bad_tails`、`kernel_filter_*`、`receive_tests::*` 等保留。 | 无真实 Npcap 空闲读计数、BPF 驱动实测或同网络对比。 |
| H | release 真实线程 100 次模拟完整会话；独立 100 次窗口收放，均记录资源。见下一节。 | 假端点计数不等于真实驱动的句柄计数；未测真实长期联网资源。 |
| I | 控制器凭据/网卡/启动门、旧核心名精确匹配测试、UI smoke 中托盘恢复、静默、记住密码、连接和退出；未启动生产单实例端点。 | 正式单实例跨版本唤醒、真实托盘、开机启动及维护退出仍需隔离验证。 |
| J | `v1_upgrade_commits_v2_and_removes_only_verified_old_core`：真实文件事务中的合成 v1 样本、标记被占用时回滚、身份保持、用户数据保持、第三方同名保留；`upgrade_keeps_user_data`、`crafted_lists_cannot_escape_and_fail_before_deletion`、`nested_junction_rejected_before_any_payload_deletion`、`install_then_uninstall_keeps_strangers`、`finalization_errors_preserve_recovery_and_registration_order`。 | 未运行真正安装器/卸载器，未模拟整个系统突然断电时跨多个文件的事务崩溃恢复、注册表/快捷方式提交失败。 |
| K | `explicit_credentials_and_unicode_path_are_session_local`、GUI DPAPI/记住密码旧格式测试、`session_smoke` 合成哨兵，重复初始化、文件日志不可写/关闭场景。 | 真实用户设置、跨 Windows SID 的 DPAPI 数据未复制或读取。 |
| L | release 示例真实协议管理器，连续 `Win32_ProcessStartTrace` + 文件创建/重命名 `FileSystemWatcher` 跟踪：最后一轮宿主 PID 46808、0 子进程启动、7 个文件事件，`session-evidence-delivery.log` 与目录 `session-evidence-delivery/file-events.txt`。没有 runtime 或核心 EXE。 | 仅证实被观察的离线运行；正式 GUI 的真实网络运行、完整进程与文件记录需隔离机。 |

## 已取得的资源数据（离线）

- 初始离线 release 宿主曾在停止时超过预算（`smoke-first.log`）。定位到接收/重试等待和线程 park/unpark 的竞态，改为可广播唤醒的条件等待后重新运行；`smoke-100.log` 第一轮 100+5 场景通过，P50/P95/max 61/62/72 ms。
- `smoke-verified.log` 第二轮 100+9 场景通过，P50/P95/max 61/62/71 ms，所有假端点计数归零。预热初期线程 4、句柄 80、私有提交 1,007,616 B；第 99 周期线程 1、句柄 80、私有提交 1,347,584 B；第 108 周期线程 1、句柄 80、私有提交 1,359,872 B。观察到私有提交增加约 344 KiB，后段趋于稳定；不能仅凭此判定无任何泄漏。该宿主为合成 I/O，与真实网络负载不可直接比较。
- `smoke-acceptance.log` 第三轮 100+12 场景通过，增加半启动失败、日志关闭和不可写，P50/P95/max 61/62/83 ms。第 99 周期线程 1、句柄 80、私有提交 1,376,256 B；第 111 周期线程 1、句柄 81、私有提交 1,441,792 B。日志失败后新增 1 个系统句柄，假端点精确计数仍为零；需在长周期及真实驱动环境调查其归属，不能据此断言不存在系统句柄泄漏。合成凭据哨兵未出现在普通日志中。
- 对第三轮按 10 周期分组分析正常阶段（不计故障场景）：0–9、10–19、40–49、80–89、90–99 的私有提交中位数依次为 1,054,720、1,177,600、1,327,104、1,392,640、1,402,880 B。正常 100 周期句柄始终 80，后 60 周期线程均为 1，私有提交增长速度降低但未证明完全停止。分配器/日志缓存可能解释部分增长，根因尚未实证。
- UI `ui-smoke.log` 107 断言，`ui-dpi.log` 280 断言。`stress-cycle.log` 100 次收放，失败 0，关闭中位数/P95/max 17.68/25.24/31.32 ms，恢复 67.46/74.40/78.03 ms。关闭 GDI 12→12、USER 14→14、句柄 154→154；打开前后 GDI 43→43、句柄 160→160、私有提交 4,018,176→4,923,392 B；最后控制器私有提交 3,645,440 B。`measure-footprint.log` 9 项通过，关闭后 WS 14,996 KiB，私有提交 2,664 KiB，3 秒空闲 CPU 0.000%（预览样本）。
- 最终 UI 复验 `ui-smoke-handoff.log` 107、`ui-dpi-handoff.log` 280 断言通过；`stress-cycle-handoff.log` 100 次，失败 0，关闭中位数/P95/max 20.24/28.41/33.57 ms，恢复 69.08/95.32/113.51 ms。关闭 GDI 12、USER 14、句柄 154 前后相同；开窗私有提交 3,997,696→4,767,744 B，收起后 3,485,696 B。`measure-footprint-handoff.log` 9 断言通过，关闭后 WS 15,120 KiB、私有提交 2,672 KiB，3 秒空闲 CPU 0.000%。
- 进程跟踪脚本初次 `Start-Process` 退出码为空，保留句柄后重试观察到 1 个未记录映像名的子进程事件；因此该轮不算通过。使用 `-NoNewWindow` 后重新完整跟踪宿主启动至结束，记录 0 个子进程事件，文件事件正常。没有把初次异常当作认证子进程已排除的证据。

## 安全回退和真机验收

保持当前旧版运行即可继续联网。回退源码可在另一个独立目录使用 `cdd5b98` 构建原版，不在当前工作区回退；便携版可在退出新版后启动原版独立副本。已经升级到 v2 的安装版不宜直接用 0.3.x 安装器覆盖（旧版不理解 v2），应从隔离验证确认可行的备份恢复原安装二进制、原 v1 身份和原受管核心，保持所有 `data/users/<SID>` 目录。同一账号 DPAPI 数据不要转为明文或删除。

以下均需要单独授权的隔离 Windows：

1. 无驱动、无开发工具的干净 Windows x64：启动正式 GUI，检查提示、静默行为和 Setup/uninstall 引导，记录缺 DLL 错误与进程/文件活动。仅 wpcap、错误架构、缺导出及兼容驱动可分别用隔离快照复现。
2. 有兼容驱动的隔离机：新装、便携、v1 原目录覆盖到 v2、v2 修复与卸载，记录身份、DPAPI、用户目录、快捷方式、共享驱动、维护退出及实际进程活动。
3. 授权的测试网与专用账号：真实 EAP 成功和真正 UDP `Heartbeat done`，连续运行、托盘、手动下线、换网卡、断线、夜间等待、休眠唤醒、维护退出。Windows 10022 原因仍未知。
4. 使用同机相同配置和负载测 0.3.12 两进程合计与 0.4.0 单进程；预热后对比私有提交、工作集、CPU、线程/句柄、驱动读取和启动/停止时间。不拿历史 0.3.10 数据或预览代替上述比较。

## 实施阶段产物（复核修复前）

实施时的构建与打包、静态校验及五个负例均退出码 0。以下是复核前的本地构建记录，仅用于追溯。

| 文件（相对隔离目录） | 大小 | SHA-256 |
| --- | ---: | --- |
| `release-handoff\drcom4scutGUI-0.4.0.exe` | 3871744 | `07d76071cf70f275d7da9d9e9c2c055d7f8bdab95ec5610f389f28cef54b95fb` |
| `release-handoff\setup\drcom4scut-Setup-0.4.0.exe` | 8768512 | `ce9e05109a185c0218fd5625d4e6f8517bb713bd2a8c8a3d46c3d10630fbac8b` |
| `release-handoff\drcom4scut-Portable-0.4.0-win-x64.zip` | 1855040 | `f853b2b28e5929c04b4426ba6dd799a4a6076c37bbacb73aae7c05452d15071a` |
| `release-handoff\SHA256SUMS-native-0.4.0.txt` | 293 | `a1e57aecfb061d47e81dcd1daaa5efe2488fdae3aa4c6f133ebd39a7c856bc6b` |
| `payload-handoff\uninstall.exe` | 2370048 | `b27bf4be889ce1f3125f4ceb677ef333746c1daee8ee115e2839a974b7b0d46b` |

证据：`publish-setup-handoff.log`、`publish-portable-handoff.log`、`verify-release-handoff.log`、`verify-negative-handoff.log`、`pe-imports-handoff.txt`。PE 为 x64、manifest 0.4.0.0、PerMonitorV2，权限分别 requireAdministrator/asInvoker/asInvoker，Setup 完整嵌入当次 GUI 与卸载器，便携 GUI 字节一致，许可文件内容及内外校验和匹配，没有独立核心负载。GUI/Setup/uninstall/两个示例的直接导入表无 Packet、wpcap 或本地工具链 DLL；干净系统的运行时依赖链未实测。5 个负例实际拒绝：过期 Setup 负载、额外嵌套 PE、错误 SHA-256、便携版额外核心项、伪造 Packet.dll 导入。终端独立 CLI 实际构建见 `standalone-cli-final.log`（SHA-256 `627c0eebe2b3baf1fb483d974edaafa8f5dcc3517fa0c36e0eff6d0c78385c06`），CLI-only 构建见 `cli-only.log`。

`cargo fmt`：核心清单检查通过；GUI 全量格式检查发现存量格式差异（包括未修改的 `adapters.rs`、`platform.rs` 等），未整体重排原有 UI。固定 nightly 未安装 clippy 组件；编译及测试作为静态类型与链接验证，未宣称 clippy 通过。仓库既有对应源码路径使用 `-text` 并保留 CRLF，普通 `git diff --check` 把新增 CRLF 行识别为尾空白，采用 `git -c core.whitespace=cr-at-eol diff --check` 检查并通过。未改变仓库配置。

## 复核修复与回归验证

本轮从 0.3.12 基线复核单进程改动。以下结果来自独立的临时目录，使用上文相同的工具链及目标。

| 问题 | 修复和验证 |
| --- | --- |
| 安装器和库构造的系统路径分隔符不同，可能误报缺少驱动 | 两端按系统目录构建同一候选列表，校验通过后仅加载可信路径。GUI 与安装器都检查驱动服务。覆盖两种分隔符、仅有 wpcap 和缺少服务的情况。 |
| 夜间等待被上一轮迟到的 UDP 心跳打断 | 等待期间忽略过期心跳和恢复事件，允许 EAP 重新认证或进入停止状态。回归测试先复现错误状态，修改后通过。 |
| 长连接的 UDP 心跳序号溢出 | 按协议字段宽度显式回绕。调试构建的边界测试先触发溢出，修改后通过。 |
| 打开网卡期间取消仍可能发送下线帧 | 打开返回后重新检查取消状态。离线阻塞场景断言没有发送认证开始帧或下线帧。 |
| 只改网卡就退出时可能漏存设置 | 退出前捕获当前设置，有未完成写入时沿用串行保存。停止和退出期间按 50 ms 检查回收进度，正常运行仍使用 2 秒兜底。 |
| 首次安装失败后残留目录阻止重试 | 在事务内初始化数据目录，按创建顺序倒序清理本次新建的空目录。GUI 以用户身份写入 `.ready`。验证标记提交失败后能重新安装、保留原有数据、拒绝复用占用中的暂存目录。 |

核心默认配置和关闭默认特性两轮各通过 35 项，各忽略 1 项。独立 CLI 编译成功，`--version` 返回 `drcom4scut 0.3.2`。GUI 调试与优化构建各通过 174 项，各忽略 3 项。安装器通过 5 项，卸载器通过 4 项，两者各有 1 项默认忽略的离屏渲染测试，单独筛选后均通过。

离线会话完成 100 次连接和断开、12 个故障及恢复场景。停止耗时 P50 为 61 ms，P95 和最大值均为 72 ms，最终模拟端点计数为 0。第 99 轮采样为 89 个句柄，日志失败场景后为 90 个，仍需在真实环境追踪。独立进程跟踪可用，记录到 0 次子进程启动及 7 个文件事件，未发现独立核心文件活动。

为复查句柄变化，调试版离线宿主新增 `--rounds` 参数。使用 `--cycles 1 --rounds 4` 在同一进程内运行四轮，每轮均包含上述 12 个故障及恢复场景。首次日志目录不可写时，句柄数从 124 变为 125，后续三轮相同故障前后及每轮结束时均为 125，模拟端点每轮归零。该样本没有出现每次故障都累积句柄的情况，首个额外句柄的来源尚未确认。

优化构建的控制器和会话管理器集成测试通过。原生界面预览的 107 项交互断言、280 项 DPI 断言均通过，连续 100 次收起再打开窗口零失败。收起状态开始和结束时均有 12 个 GDI 对象、14 个 USER 对象和 154 个句柄。核心格式检查与 GUI 全部生产二进制目标的 `cargo check --locked` 通过。

### 便携版仍在运行时安装或升级

复现条件为从其他目录运行带版本号的 0.3.10 便携版，再首次安装或覆盖安装 0.4.0。原逻辑仅按安装目录下的固定映像路径发送退出事件，漏掉了占用同一单实例锁的便携版。

图形和终端安装现在先校验目标目录，再通过当前 Windows 会话的单实例锁和退出事件请求客户端自行下线。等待预算为 8 秒。安装器取得单实例锁后继续按路径核对安装目录下的进程，持锁至文件和注册信息写入完成。超时会在替换文件前停止，提示用户从托盘退出后重试。不会按进程名结束独立核心或删除便携版缓存。卸载和单独重试驱动安装不使用本次新增的便携版退出流程。

两项回归测试在修复前均失败，修复后通过。覆盖首次安装、已有安装、无响应、目标无效、取消及安装期间阻止客户端抢先重启。另在临时测试工程中使用 `windows-v0.3.10` 的平台模块，将单实例和事件名称改为隔离名称，在独立进程模拟延迟 250 ms 回收。新装与覆盖安装分别等待约 258 ms 和 287 ms，两次均确认旧进程完成清理。测试没有发送真实客户端的退出事件，实际驱动下线和系统安装仍待实测。

### 修复便携版退出问题后的本地构建

本次 GUI 调试和优化构建各通过 176 项，安装器通过 5 项，卸载器通过 4 项。另行运行的安装器离屏渲染测试通过，配置页在开始安装前提示客户端将退出并暂时断网。

安装版和便携版均通过发布校验。安装包内的 GUI 和卸载器与本次编译结果逐字节一致，便携包未包含独立核心。过期安装负载、额外嵌套 PE、错误校验和、额外便携核心及意外驱动静态导入这五种负例均被拒绝。以下摘要仅对应此次未签名构建。

| 文件 | 字节 | SHA-256 |
| --- | ---: | --- |
| `drcom4scut-Portable-0.4.0-win-x64.zip` | 1858257 | `d1b9d90ae584cbf0af1367d82529bfe11bc48e2ba1965fd798b5e52730874cc0` |
| `drcom4scutGUI-0.4.0.exe` | 3878912 | `183e258228e25b8a2150a96c72cd342e4378c41e2352eb79d895c09a3ee18ca5` |
| `SHA256SUMS-native-0.4.0.txt` | 293 | `7807bbde0054280531a23cd8cbae254c546031c407955016a40cadde93b35a87` |
| `drcom4scut-Setup-0.4.0.exe` | 8784384 | `b1c8427379b0fb0346f9c4e2a25d24b1593a85ae75388a337ef4082835218156` |
| `uninstall.exe` | 2370048 | `aaf41c5821eb321ba80926ebdc71985f1741355a63cf803670541ce162f03041` |

离线验证通过。真实校园网登录与下线、网卡和驱动实际收发、休眠唤醒、干净 Windows 的安装升级和卸载仍待真机验证。本轮没有中断现有客户端。
