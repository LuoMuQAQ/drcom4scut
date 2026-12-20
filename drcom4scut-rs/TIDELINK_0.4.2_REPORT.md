# TideLink 0.4.2 候选版验收报告

日期：2026-12-20。**本地候选构建，发布阻塞。** 本次实现并复验了缓存 Identity 误报、旧备份阻塞、同名目录误删以及文件/系统登记失败回滚的主要路径。真实安装和升级仍需在隔离 Windows 验证；以下逐项区分已经观察到的结果与未覆盖的边界。

本文件保留第一轮历史证据；后续状态见 [第二轮验收报告](TIDELINK_0.4.2_ROUND2_REPORT.md)。

## 基线、边界与兼容性

- `main` 的 HEAD 和 `windows-v0.4.1^{}` 均为 `63b76f06e7c3a947d0b97e4e324148cca57883d9`；标签对象本身为 `8f0b4630ba6cb03ee096b5f0eee7f2e71c946e67`。基线从该提交用 `git archive` 独立导出。接手时已有两份 README 和更新日志的品牌说明，原改动保留。`handoff.md` 仍在本地排除，任务书和图稿仍在工作区。
- 本机 Windows x64，Rust `nightly-2026-09-06-x86_64-pc-windows-gnu` / `1.100.0-nightly (f248f4038)`，目标 `x86_64-pc-windows-gnu`，GNU Binutils 2.45、Python 3.12.10、Pillow 12.3.0。Rust 从缓存用 `--offline --locked` 构建。离线测试与正式特性打包使用不同 target 目录。
- 未运行正式 GUI、Setup 或卸载器，也未读取现用凭据/设置、发送现用进程退出消息、切换网卡、安装驱动或认证真实校园网。单元测试登记项位于一次性合成 HKCU 子键，测试使用合成 SID、独立的实例对象名和临时文件；没有改产品登记或启动项。故障测试用例在运行失败后清除了经验证属于本轮的单个合成键。未提交、推送、打标签、签名、上传或发布。

| 主题 | 兼容契约 |
|---|---|
| 显示与分发 | 客户端、安装/卸载标题、托盘、快捷方式、登记显示名、manifest、VERSIONINFO 和对外附件使用 TideLink；继续使用「潮生」图稿。历史 0.4.1 下载链接仍可用。 |
| 入口与安装身份 | `drcom4scut-gui`、内部 bin、`drcom4scutGUI.exe`、`uninstall.exe`、`PRODUCT_ID=drcom4scutGUI`、卸载子键 `…\Uninstall\drcom4scutGUI`、v2 身份结构和原 `installId`/`originSid` 沿用。默认目录 `Program Files\drcom4scutGUI`，已登记自定义目录原地升级。 |
| 单实例与自启 | `Local\Drcom4scutFluentGui`、`-Show`、`-Exit`、Setup/Uninstall 维护锁、`TASK_NAME`、`RUN_VALUE_NAME` 和 `--autostart` 不改。仍检测而不接管独立 `drcom4scut.exe`。 |
| 数据与来源 | `%LOCALAPPDATA%\drcom4scutGUI`、`data/users/<SID>`、`config/config.yml`、日志、`settings.v1.dat`、DPAPI 用户范围和熵 `drcom4scutGUI/settings.v1` 保持。保留上游 `drcom4scut` 0.3.2、来源 `ef20ae5c71744eb9e096f5e586713490ba01f4ee` 与原许可。 |
| 快捷方式 | 创建 `TideLink.lnk`、`卸载 TideLink.lnk`，按原始目标检测旧中文名称、公共/发起用户目录和旧 Programs 子目录，先创建并核验，再删除确认是同一安装的旧入口。新名称冲突拒绝覆盖。图形页继承已登记目录的偏好；终端沿用原身份记录。跨账号 UAC 卸载时只操作能确认归属的用户范围，仍需 VM 验证。 |

## 30 个审查问题

| # | 状态 | 证据 / 剩余风险 |
|---:|---|---|
| 1 | 主回归通过 | 生产核心 R1：重复 Identity 仍应答且不认证；收到 Success 及 UDP 整轮后才为 Healthy，Failure 清除认证。旧代心跳快照测试；托盘/主窗全过程未在隔离桌面实测。 |
| 2 | 主回归通过 | R2 放置全部六个旧备份，连续升级两次保留旧材料；v1 标记占用后回滚并重试成功。锁住恢复副本及全部阶段的重启矩阵未完。 |
| 3 | 主回归通过，系统验收待做 | R3、固定清单、第三方文件、嵌套 junction 和卸载重试测试；不认领无日志备份或普通同名目录。仍需在 VM 验证真实 ACL、注册来源和用户可写安装路径的并发变更边界。 |
| 4 | 部分，发布阻塞 | 文件、身份、入口和登记一起提交，失败逆序恢复；合成 HKCU 部分写入、磁盘重载及跨进程中断均有证据。尚缺实际管理员 ACL、部分系统入口变更后崩溃、清理和回滚同时失败、断电与任意时点对象替换的完整验收。 |
| 5 | 离线主路径通过 | `changed_device_address_retires_both_protocols_before_reopening`：A→暂不可用→B；旧端点归零后重开，检查 UDP 字段。真实 DHCP、休眠、手选 IP 不可用等仍待网络实测。 |
| 6 | 离线资源加载通过，托盘实测待做 | `winutil::app_icon` 按当前模块 ID 1 加载；`icon_asset --probe-resource` 在无数据根时加载 10 档资源，逐个校验实际生产 EXE 的资源。首次实际加入系统通知区未测。 |
| 7 | 离线缓存回归通过，系统托盘待做 | 磁盘 ICO 路径、等长判断和 GUI 全份 ICO `include_bytes!` 已移除。资源加载探针验证缺失数据根、等长坏缓存和旧缓存均不被读写替代。只读根及系统托盘端到端用例待 VM。 |
| 8 | 离线资源验证通过 | 原审查为完整 ICO 重复嵌入，GUI 全份 ICO `include_bytes!` 已移除，三份 PE 内资源已核验。另：加载失败才复制系统图标，托盘更新尝试换回资源；尚未观察真实系统回退与恢复。 |
| 9 | 部分 | `WM_SETICON` 管理大小图标；检查 PE 图标成功，真实任务栏与 Alt+Tab 待隔离桌面。 |
| 10 | 部分 | 窗口处理 DPI 与设置变更，托盘检查目标大小、设置 NIF_ICON 并处理 Explorer 重建事件。跨屏、仅托盘、窗口循环、句柄实测待隔离桌面。 |
| 11 | 部分 | 主题刷新保留固定渐变 Logo，尺寸/DPI 改变时清理；未完成多轮主题切换资源计数。 |
| 12 | 离线通过 | `icon_asset` 使用锁定 resvg/tiny-skia、逐档直接 PNG 编码；10 档均可解码且有透明边。生成与原批准 ICO 10 档均有像素/编码差异，未替换原 ICO；三份实际 PE 分帧与批准 ICO 相符。 |
| 13 | 正常停止通过，异常矩阵部分 | R6 正常日志独立检查 `Heartbeat done.` 及无发送通道断开错误，合成端点归零、登录前与结束 Logoff 分计。panic/部分线程创建失败覆盖；未独立注入无取消发送者失联。 |
| 14 | 离线主要分支通过 | 结构化 Rejection 映射控制器与用户文案；通知紧随 Failure 的 smoke 场景只启动一次，夜间等待保留。完整错误码/用户操作竞态矩阵仍需补测。 |
| 15 | 部分 | 安装器与核心共用服务策略；保留必需导出、可信系统目录和次选回退，按需启动的停止服务可用。错误位数/缺导出已有测试；服务权限、停用、打开设备失败等组合未在 VM 全验。 |
| 16 | 部分 | 保留手选 ID 与唯一 MAC 回退，自动模式不落盘为手选，核心按可用地址/网关与稳定名称排序。实际 Packet 设备 GUID 与 GUI 列表、重复 MAC/VPN 等端到端限制待验证。 |
| 17 | 离线主路径通过 | 同一 `validate_credentials` 覆盖 GUI、配置、SessionManager 和会话入口；24/25/26 字节、多字节、空值、密码独立上限通过。已保存超长账号的真实自动启动界面待测。 |
| 18 | 部分 | Controller 立即撤销意图，回收前拒绝再启动，停止中按钮「正在断开…」，托盘连接与断开项禁用，退出仍可用。真实控制器+离线会话断开重连通过；实际通知区和键鼠待测。 |
| 19 | 部分 | 初始化、启动前枚举/旧进程检查和 DPAPI 保存后台执行；完成结果检查退出、意图及网卡选择。原有串行和失败恢复测试通过；慢操作替身的消息泵/多修订矩阵未全覆盖。 |
| 20 | 观察，部分测量 | 离线宿主计数 `IdleWait` 就绪/兜底以及 CPU/停止时间；无长时间空闲、UDP 持续丢包的独立样本。10 ms 模型未改，需扩大测量再决定通知改造。 |
| 21 | 观察，未见每轮增加 | 同进程四轮，首次不可写场景后句柄 80→81，其余三次 81→81；假端点每轮 0。首个句柄所有者、订阅/日志资源细分仍待定位。 |
| 22 | 部分 | 移除连续 `prepare_install_dir` 清理和许可树递归巡检；不递归扫描未确认的缓存。退出前后仍核验受管路径并遍历 `data` 树以拒绝已有重解析点。缺大树计数替身及预检后对象替换矩阵。 |
| 23 | 部分，系统验收待做 | 品牌链接创建前排除不同目标，旧入口按原始目标读取；备份随事务保留，可恢复链接原字节。临时目录 COM 快捷方式测试、图形偏好与登记回滚通过；公共/用户目录组合、跨 SID 卸载、完整迁移失败矩阵待 VM。 |
| 24 | 实施并离线验证 | 删除无消费者的自动驱动选项和 `Transaction.is_upgrade`，`Journal.committed` 为持久化提交判据。历史 `driverStatus` JSON 字段仍可读、不会当实时状态。 |
| 25 | 部分 | 保留 8 秒维护保护，在后台限制 schtasks 单次 4 秒，退出时新保存共用 5 秒起算的启动项预算。隔离实例测试验证超时不替换；卡住的第三方驱动和 DPAPI 不假报完成，实际跨旧进程/新安装器竞态待 VM。 |
| 26 | 路径回归通过 | `test-resolve-preview.ps1` 覆盖显式优先、相对/绝对 target、空格、旧副本有无与缺失报错；六个脚本共用解析。未运行交互捕获脚本。 |
| 27 | 已添加，远端未跑 | `.github/workflows/tidelink-windows.yml` YAML 解析和路径过滤已查，保留上游 `rust.yml`。没有远端 Windows runner 运行证据。 |
| 28 | 静态验收通过 | 发行正例、12 项定向负例各在普通 Python 与 `-O` 通过；基线源码 ZIP 225 个 blob 比对及 5 项反例通过。无已授权候选提交，不生成对外源码附件。 |
| 29 | 已更新 | 两份 README、CHANGELOG、BUILD、便携与许可、历史入口及核心 PATCHES 更新，正式 0.4.1 链接和历史数据保留。历史文档中原有路径仍可作为旧版记录阅读。 |
| 30 | 观察与提案 | 见清理表；未批量删除或归档。 |

## R1–R7 与安装故障证据

| 回归 | 基线 | 0.4.2 已观察的结果 |
|---|---|---|
| R1 | `r1-before.log` 退出 101，`cached identity is not proof of authentication`。 | `repeated_identity_without_success_is_not_authenticated` 经过真实 SessionManager 和假 EAP/UDP：两次 Identity、Success/心跳、Failure；生产快照额外验证旧代完成事件失效。 |
| R2 | `r2-before.log` 退出 101，`licenses\GPL-3.0.bak-upgrade` 冲突。 | `legacy_backups_do_not_block_repeated_upgrade` 实际保留六个旧备份，两次升级均可执行并保持安装 ID。 |
| R3 | `r3-before.log` 退出 101，读取目录内哨兵得到 NotFound。 | `backup_named_directories_are_never_deleted` 检查六个同名目录；`uninstall_preserves_unverified_backups_and_cache` 保留缓存与无证据备份。 |
| R4 / R5 | 任务书记录首次配置目录缺失与等长坏 ICO。 | `handover-icon-probe.log` 用资源宿主实际调用生产加载器：缺失目录及两种坏缓存时 10 档全部来自程序资源，原磁盘哨兵不变。生产三个 EXE 的资源组逐帧核对；未注册真实托盘。 |
| R6 | 任务书记录正常退出现发送通道断开日志；本轮未做独立基线红测。 | `session_smoke` 分离正常与注入日志，实际检查正常轮次无原断开错误。 |
| R7 | 基线源码固定 `target\…`，见六个脚本的 Git diff；未启动基线预览。 | 路径决策测试在带空格隔离目录运行，缺失时拒绝即使有旧副本；路径日志见 `preview-resolver.log`。 |

| 事务故障或场景 | 已运行的证据 | 仍缺 |
|---|---|---|
| 新装失败 / 尚无身份时中断 | `failed_first_install_leaves_an_empty_retryable_directory`；`fresh_install_interruption_is_recoverable_in_another_process` 真正退出测试子进程，父进程从磁盘重载并回滚，随后重新安装。 | 管理员保护 ACL、突然断电及任意准备阶段的中断。 |
| v1 → v2、v2 升级 / 同版修复 | `v1_upgrade_commits_v2_and_removes_only_verified_old_core`、`upgrade_keeps_user_data`、R2/R3。 | 使用真实 0.3.x、0.4.0、0.4.1 安装档与合成 DPAPI 设置的 VM 验证。 |
| 入口登记失败 | `registration_failure_rolls_back_identity_and_all_payloads` 对照旧负载与身份；`partial_registry_write_restores_original_types_and_preserves_other_values` 证实部分写入恢复原类型、保留无关值。 | 真实 HKLM 失败、快捷方式创建/删除逐步故障及进程中断。 |
| 提交前后重启 | `restart_from_disk_rolls_back_uncommitted_or_cleans_committed_files` 检查标记、路径和字节。 | 完整系统登记/快捷方式/ACL 的真实重启矩阵。 |
| 卸载占用、重试、清理失败 | `locked_payload_and_stop_failure_keep_retry_identity`、`finalization_errors_preserve_recovery_and_registration_order`、`nested_junction_rejected_before_any_payload_deletion`。 | 真实卸载进程的跨账户迁移和部分清理失败；保留目录或文档告知。 |

恢复时以同版 Setup 在原目录复核私有 journal，未提交恢复原项，已提交做清理后提示重新打开安装器确认选项。日志不可信、目标变化、材料不足或跨账户路径不可重算时停止并保留现场。不得用旧安装器盲目覆盖 v2；VM 从快照回退。源码回退按 A1 `vendor/src/{eap,eap_relay,session,settings,udp,util,offline}` 与 `health`/UI 状态；A2 `install/{flow,transaction,acl,validate,registry}` 与 Setup cache；B1 产品资源/版本/窗口/快捷方式/登记；B2 `winutil`/tray/window/paint；C1 `device`/`npcap`、`adapters`/`driver`；C2 `controller`/`platform`；D 打包、脚本、CI 与文档分组，撤销前检查后续依赖并保留用户改动。

## 离线证据与复现

`$work` 为 `C:\Users\huzhe\AppData\Local\Temp\opencode\tidelink042-2f230ed8bb2b4505b7067a68394ad405`。开发期间多次运行，交付复测前缀 `handover-`，离屏渲染和图标生成记录在 `delivery-final-*`；基线前缀 `baseline-`，红测 `r1-before.log` 等。不要将不同 feature/profile 的重复计作唯一覆盖。

| 范围 | 0.4.1 通过 / 忽略 | 0.4.2 通过 / 忽略 | 失败 |
|---|---:|---:|---:|
| 核心默认 / 无默认特性 | 各 35 / 1 | 各 37 / 1 | 0 |
| 核心 `offline-tests` | R1 基线红测 | 39 / 1 | 0 |
| GUI debug / release | 各 176 / 3 | 各 181 / 3 | 0 |
| GUI `offline-tests` | 177 / 3 | 182 / 3 | 0 |
| Setup / uninstall | 5 / 1、4 / 1 | 5 / 1、4 / 1 | 0 |
| 明确筛选的两项离屏渲染 | 未跑 | 各 1 / 0 | 0 |

当前目录为 `drcom4scut-rs`，重跑前设 `$env:LOCALAPPDATA`、`$env:TEMP`/`$env:TMP` 和 `$env:CARGO_TARGET_DIR` 至本轮新路径（不要复用本报告路径）；另为生产构建设置独立 `$prod`、`$payload`、`$release`。下列每行检查退出码：

```powershell
$tc = '+nightly-2026-09-06-x86_64-pc-windows-gnu'
$t = 'x86_64-pc-windows-gnu'
$core = '../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/Cargo.toml'
cargo $tc test --offline --locked --target $t --manifest-path $core
cargo $tc test --offline --locked --target $t --manifest-path $core --no-default-features --lib
cargo $tc test --offline --locked --target $t --manifest-path $core --features offline-tests --lib
cargo $tc test --offline --locked --target $t --lib --bin drcom4scut-Setup --bin uninstall
cargo $tc test --offline --locked --target $t --lib --features offline-tests
cargo $tc test --offline --locked --release --target $t --lib
cargo $tc build --offline --locked --release --target $t --features offline-tests --example session_smoke --example icon_asset
cargo $tc build --offline --locked --release --target $t --example ui_preview
$examples = Join-Path $env:CARGO_TARGET_DIR "$t\release\examples"
& "$examples\session_smoke.exe" --cycles 100 --out "$work\session"
& "$examples\session_smoke.exe" --cycles 1 --rounds 4 --out "$work\faults"
& "$examples\icon_asset.exe" "$work\generated.ico"
& "$examples\icon_asset.exe" --probe-resource "$work\icon-probe"
python scripts/check-icon.py "$work\generated.ico"
powershell -NoProfile -File scripts/test-resolve-preview.ps1 -Scratch $work
$env:DRCOM_UI_ARTIFACT_DIR = "$work\snapshots"
cargo $tc test --offline --locked --target $t --bin drcom4scut-Setup --bin uninstall render_compact_ -- --ignored --test-threads=1
$env:CARGO_NET_OFFLINE = 'true'
powershell -NoProfile -File .\publish-setup.ps1 -BuildDirectory $prod -PayloadDirectory $payload -ReleaseDirectory $release
powershell -NoProfile -File .\publish-portable.ps1 -ReleaseDirectory $release
python scripts/verify-native-release.py $release $payload
python scripts/test-verify-native-release.py $release $payload $work
python -O scripts/test-verify-native-release.py $release $payload $work
python scripts/test-verify-source.py 63b76f06e7c3a947d0b97e4e324148cca57883d9 $work
```

`controller_owns_real_offline_session_through_disconnect_and_reconnect` 真实匹配运行。交付源码的短测 `handover-smoke.log` 运行 2 次正常 + 13 个故障/恢复场景，模拟端点归零，停止 P50/P95/最大均为 62 ms。离屏 Setup/卸载分别测试明暗、96/120/144/192/288 DPI、长路径与步骤，合计 170 PNG；抽看 96/120/144/192 样图，标题完整，长路径在编辑框按可视宽度裁切。UI 预览构建并核对路径；未实跑隔离桌面窗口开合/Explorer 重建。核心 `cargo fmt --check` 通过；GUI 全量格式检查仍有偏差，仅整理修改区段。`git -c core.whitespace=cr-at-eol diff --check` 通过，普通检查受仓库 CRLF 路径影响；52 个改动 Markdown 页中的相对链接检查无缺失。工作流未在远端运行。

### E 批测量

- `session-100.log`：100 次正常模拟 + 13 个故障/恢复场景，结束模拟端点全为 0。停止 P50/P95/最大 61/62/72 ms；模拟初始化卡住时等待约 3 秒并确认未回收，释放后结束。登录前与结束的 Logoff 由假端点分别断言。100 正常轮次合计 207.8 秒、宿主 CPU 约 5.375 秒；正常场景中位 9 次就绪和 2 次兜底、CPU 46.875 ms/轮（含测试采样开销）。无 EAP：1 次兜底、停止 41 ms；worker panic：1 次兜底；无路由：未进入主循环，停止 10 ms。不是长时间空闲、丢包负载或真实驱动指标。
- 第 0/9/39/79/99 正常轮次的私有提交为 999,424 / 1,089,536 / 1,110,016 / 1,179,648 / 1,191,936 字节，句柄均 80，后段 1 线程。`session-faults.log` 四轮同进程不可写前→后句柄为 80→81、81→81、81→81、81→81；末轮 1 线程、1,142,784 字节私有提交。未将一次增长解释为泄漏或无泄漏证明。正常日志与故障日志检查合成凭据哨兵后保留。没有改 10 ms 兜底策略。

| 清理候选 | 引用、风险与替代 | 体积 / 回退 |
|---|---|---|
| `src/ui/hero.rs` | `ui/mod.rs` 公开；多处旧绘制函数与当前 compact 实现相似，仍可能被外部或测试调用。待编译特性和 API 调用者复核后局部移除。 | 原始 16,463 B；正式包节省未测。回退恢复源文件与模块导出。 |
| `src/ui/anim.rs` | `compact/paint.rs` 生产调用 `lerp_color`，其余有动画测试；只能独立讨论未用的缓动路径。 | 全文件 4,509 B；回退恢复各符号与测试。 |
| `src/ui/textfield.rs`, `winutil.rs` | 原生 EDIT、GDI 绘制、可选字体、离屏渲染及测试均活跃；只考虑单函数级验证，保留 `embedded-fonts`。 | 约 13 KiB / 49 KiB 源码，不能按全文件计可省量。回退恢复精确接口。 |
| `terminate_if_image`、`looks_like_our_residue`、`remove_empty_owned_dirs` | 前两个各有测试，后者为公开辅助函数、当前未搜到内部调用；优先以维护锁/目标校验、拒绝无标记非空目录和空目录清理替代。 | 仅局部源代码体积；正式包收益未验。回退恢复函数和原测试。 |
| `paths::user_data_ready`、`.ready`、`health.rs` 输入 | `.ready` 有生产写者，读取函数为公开接口；健康 reducer 多时钟字段参与停滞与续期，暂不能删除。 | 未估计；回退恢复读写兼容和原快照回归。 |
| `build-gui.ps1`、IDE 项目、历史截图 | 构建脚本仍是入口；`git ls-files` 未找到跟踪的 `.idea`/`.vscode`/`.sln`/`.csproj`；历史 `screens/` 是报告/截图对照证据。 | 80 项约 2,463,423 B 原始，删除需另确认链接与对照；回退恢复相同路径。 |
| 字体、历史 .NET 与独立核心 | 两份可选 TTF `zlib` 约 12.65 MB 原始；历史核心及字体约占 0.4.1 源码 ZIP 压缩数据 83%，不是默认安装包节省量。外置需单独设计锁定下载、校验、可复现构建及许可归档。 | 当前无删减；回退方式应保留旧源码 ZIP、原 SHA 和许可证。 |

## 交付产物

目录 `$work\release-handover`，打包临时载荷在 `$work\payload-handover`。本地清单按实际路径含 `setup/`；正式三附件清单和源码 ZIP 留待获准的最终提交。正例验证三份 PE 的 x64、0.4.2.0、UAC、DPI、品牌、图标、导入、嵌入载荷、许可、字体、ZIP 和哈希；两个 Python 模式各拒绝 12 项负例，其中品牌、旧 README、Setup 图标篡改重算了外层摘要。基线源码归档的 Git blob 核对是工具演练。

| 文件 | 字节 | SHA-256 |
|---|---:|---|
| `release-handover/TideLink-0.4.2.exe` | 3,774,976 | `2f75a671ae8e31ce9359389fed1f730b708041c0772a64d3bd11f720aefced88` |
| `release-handover/setup/TideLink-Setup-0.4.2.exe` | 8,754,176 | `9cf3589e14bda16a338d4156324d7087c53d5059be5f49491941bf055e867557` |
| `release-handover/TideLink-Portable-0.4.2-win-x64.zip` | 1,880,146 | `624b73bb4bdb541a7df1c2dae46c4d433814fb3432ea6ed4f058cf66a69795c0` |
| `release-handover/SHA256SUMS-native-0.4.2.txt` | 284 | `c42a0ccbc67e694f03f63fb6a1ad8ca94158086621104af6f4296a35ca18b0cf` |
| `payload-handover/drcom4scutGUI.exe` | 3,774,976 | `2f75a671ae8e31ce9359389fed1f730b708041c0772a64d3bd11f720aefced88` |
| `payload-handover/uninstall.exe` | 2,365,952 | `3556a9362f18589b71a69e27f51800f2c9fe96c0c9d96532a372b6c1cf477794` |

## 验收结论

| 门槛 | 结论与最短补验 |
|---|---|
| 代码完成 | 主路径已实现，完整任务书未全部闭合。优先在授权 VM 验证真实事务权限、身份核验、系统登记/快捷方式失败和重启；直接关系到能否放行安装包。 |
| 离线验证 | 通过上表实际执行的测试、模拟、打包与反例；未覆盖的用例逐项标出。 |
| 隔离 Windows 实测 | 未做正式程序实测。清洁 Win x64 VM 不装驱动，先跑便携并观察图标与缺驱动提示；另在快照中用合成账号跑 v1/v2、新装、原地修复、GUI/CLI、故障回滚、卸载、DPAPI 与真实托盘。隔离桌面运行 100 次开合、跨屏/4 档 DPI、主题与 Explorer 重建；记录句柄及实际路径。 |
| 真实校园网实测 | 未做。授权专用账号在测试网分别记录 EAP Success 与完整 UDP 心跳；再测断开重连、DHCP、拔插、休眠、夜间等待和长时间运行。Windows 10022 根因仍未知。 |
| 是否允许发布 | **否。** 未授权，且完整事务/兼容安装、隔离桌面和真实网络验收未完成。候选产物仅用于授权环境的后续验证。 |
