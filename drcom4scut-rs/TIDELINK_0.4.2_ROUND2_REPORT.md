# TideLink 0.4.2 第二轮验收报告

日期：2026-12-20。**本地候选，禁止发布。** 本轮以第一轮未提交的实现为基线；版本保持 0.4.2。历史结果与首轮哈希见 [第一轮报告](TIDELINK_0.4.2_REPORT.md)，验收范围见 [第二轮任务书](../docs/SOL_TIDELINK_0.4.2_ROUND2.md)。

## 1. 接手基线与操作边界

- `main`，接手 HEAD 为 `63b76f06e7c3a947d0b97e4e324148cca57883d9`（0.4.1），初始索引无暂存改动。第一轮 67 个受跟踪文件改动及未跟踪工作流、资源、脚本、任务书均原地保留。确认 `Cargo.toml` 0.4.2、`product-name.txt`、`icon_asset.rs`、四个指定检查脚本及 Windows workflow 均在。
- 本轮隔离证据根（以下简称 `$work`）：`C:\Users\huzhe\AppData\Local\Temp\opencode\tidelink042-round2-32c3a9b9131e493eb33c76f3d1f34398`。`status-before.txt`、`head.txt`、`diff-before.txt`、`cached-before.txt`、`untracked-before.txt` 是接手时 Git 证据；`before/` 按仓库相对路径保存 120 个文件原始字节（包括本轮所改未跟踪的第一轮报告和本地排除的 handoff），`before.csv` 为 SHA-256。`red-source/` 保存加红测、未实施修复时的源码副本。`round2-changes.csv`、`round2.diff` 是相对接手快照的独立差异，新增文件只有本报告（不把第一轮改动算作第二轮）。所有构建、假身份、故障现场和日志均在 `$work` 中。`first-round-artifacts-rechecked.csv` 复核第一轮六个文件的 SHA-256 全部与原报告一致。
- Rust `nightly-2026-09-06-x86_64-pc-windows-gnu`，`rustc 1.100.0-nightly (f248f4038)`，目标 `x86_64-pc-windows-gnu`；GNU windres/ar/objdump，Python 3.12.10、Pillow 12.3.0。依赖离线缓存，测试与生产各自 target。仅在命令子环境重定向 `TEMP`、`TMP`、`LOCALAPPDATA`；检查磁盘空间，未删除已有构建或首轮交付。
- 未运行正式 GUI、Setup、卸载器；未请求现用实例退出或唤醒、切换真实网卡、下载/安装驱动、进行校园网认证、读取真实凭据或改动真实产品安装/注册/自启。测试使用合成账号、假设备、临时链接/登记替身、第一轮已有的一次性合成 HKCU 子键和隔离实例对象。测试子进程只执行当前测试二进制的明确测试名，通过 77/78/79/80 退出码确认故障点。未提交、暂存、推送、打标签、签名、上传、发布或触发远端 CI。
- TideLink/「潮生」、内部 EXE 名、`PRODUCT_ID`、安装身份 v1 读取/v2 写入、安装 ID/SID、数据路径、DPAPI 熵、单实例/退出事件、任务名称、`--autostart` 及线上协议、心跳周期、独立 CLI 原有选卡语义保持。GUI 手选已有明确 ID 时不再回退到另一张同 MAC 网卡，这是本轮有意收紧的身份契约。

## 2. 红测与修复结果

接手即启动基础测试。`baseline-core.log`：39 通过 / 1 忽略；GUI 编译期间三个红测已经加入，`baseline-gui.log` 是原有 182 通过 / 3 忽略 + 新红测 3 失败（退出 101），不是全套纯基线成绩；Setup/卸载器在该次 lib 失败后未运行。第一轮历史数据不重复计作本轮结果。三个测试仅增加可注入阶段、抽取原有调度条件及应成功的断言；无功能修复时明确运行：

```powershell
cargo +nightly-2026-09-06-x86_64-pc-windows-gnu test --offline --locked --target x86_64-pc-windows-gnu --lib round2_ -- --test-threads=1
```

`red.log`：退出 101，非零匹配，3 失败 / 0 通过；`green-priority.log`：同命令退出 0，3 通过 / 0 失败。后续扩展了测试矩阵，最终数据见第 7 节。

| 编号 | 原失败与红测 | 修改及主要验收 |
|---|---|---|
| S2-01 | `round2_missing_staged_file_never_applies_entries`：升级缺 GUI 仍返回 `Ok(InstallState version=0.4.2)`，旧目标未被完整替换。 | `install/{transaction,flow}.rs`：由载荷原始字节和本次身份序列化生成长度/摘要清单；六项全部预检，以及写前记录、目标重核、身份最后替换、应用后核验、入口成功确认、最终提交标志。缺任一项、错误内容、未知对象或目标变化不得提交。详见第 3 节。 |
| S2-02 | `round2_initial_record_is_recoverable_after_process_exit`：子进程在 begin 后退出 78，父进程读盘报“事务缺少预期安装身份”。 | `transaction.rs`、`acl.rs`、`flow.rs`：完整身份及根 ACL 原状作为首份活动日志，受保护准备目录写盘后同卷发布活动目录，合法旧日志兼容、普通 GUI/CLI 共用恢复入口。准备残留若归属与内容可核，只清理无副作用材料。 |
| S2-03 | `round2_no_network_probe_respects_poll_interval`：无网结果后 `+0 ms` 就可再次检查。 | `ui/compact/controller.rs`：类型化检查结果、连接意图修订、基于完成时间的 `Instant` 截止、统一启动门槛；50 ms 仅用于检查在途和资源回收。无网不计认证失败或启动，认证退避照旧。第 5 节给出计数及覆盖边界。 |
| S2-04 | 第一轮清理日志/目录分步删除、入口快照先消失，存在重启歧义。 | `transaction.rs`：持久回滚完成标志、已提交/已回滚各自清理目录，移除末份日志以前记录终态，清理白名单及重载核验。已结束只清理；未结束仍用可信副本恢复，不退回已提交版本。 |
| S2-05 | `bin/setup.rs` 原路径在确认驱动可用前创建缓存，应用已提交却会返回通用安装失败。 | `driver_flow.rs`、`bin/setup.rs`：先检测驱动，真正需官方下载时才创建受保护唯一缓存；应用已安装时驱动失败仍返回 `ok=true`、原路径/版本/迁移提示、不可启动，走现有 `RetryDriver`。驱动重试拒绝待恢复事务并核验安装登记。 |
| S2-06 | `adapters.rs` 找到 ID 后只传 MAC，核心按第一张 MAC 打开，重开时只看 MAC/IP。 | `adapters.rs`、compact 控制器、核心 `device/session/npcap/offline/lib.rs`：GUI 传实际适配器 ID 与 MAC；Packet 名称与 AdapterName 完整规范化匹配；同 ID 优先，遗留无 ID 仅唯一 MAC，设备代次核验名称、Up、MAC/IP 并先释放旧端点。实际离线打开目标与重开记录见第 6 节。 |
| S2-07 | 第一轮未达到发布验收。 | 本轮全量离线结果、长测、产物与哈希在第 7–9 节；第一轮报告勘误 #2/#3、#8，不覆盖历史证据。 |

## 3. S2-01 六文件、最终提交与混装故障矩阵

实际受管顺序：`drcom4scutGUI.exe`、`uninstall.exe`、`licenses/NOTICE.txt`、`licenses/GPL-3.0.txt`、`licenses/lucide-LICENSE`、`install-state.json`。`round2_payload_manifest_matches_v2_owned_files` 对照 `Payload::files()`、`MANAGED_FILES`、v2 `owned_files`；实际打包来源另由发行验证器检查。`stage_file` 拒绝重复及非白名单路径，记录源字节长度/SHA-256；预检检查全部暂存目标及旧目标（包括最后身份）。每次实际替换再核验预期暂存字节和旧目标摘要，保留备份及写前 journal。六项应用后、入口开始前和最后标记前检查实际清单、内容、解析后的完整身份；`start_entries/complete_entries` 明确区分入口启动与成功，生产回调核对链接并读回登记。最终标记写失败重新读取记录判定，无法确认则保留材料。

| 故障 | 测试名及断言 |
|---|---|
| 6 个缺失 × 新装/0.4.1 升级（12 子场景） | `round2_missing_staged_file_never_applies_entries`：预检钩子仅移除 `new/` 目标，失败、第一次实际替换前钩子计数 0、登记回调 0、六项前态逐项比较、无待处理事务；升级旧偏好、合成 DPAPI 与个人文件哨兵保留。 |
| 同长度坏字节、错误身份、目录替代、未知额外项 × 新装/升级 | `round2_stage_corruption_and_late_missing_file_roll_back`：失败且入口回调不得运行，六项旧字节或不存在状态一致。目录/额外哨兵（包括未开始应用时意外出现的旧备份）保留，待人工复核事务保留。 |
| 预检后第 2/6 项消失 × 新装/升级 | 同上：写前钩子在实际替换阶段删除，已变更项逆序恢复。`round2_finish_requires_complete_files_and_entries` 另从真实部分应用日志读盘，拒绝直接 finish 后恢复。 |
| 最后身份占用、入口失败 | `v1_upgrade_commits_v2_and_removes_only_verified_old_core` 锁身份失败、恢复旧 EXE/身份/DPAPI 哨兵，解除占用后 v1→v2；`registration_failure_rolls_back_identity_and_all_payloads` 六项原字节和补偿回调。 |
| 入口成功后主 EXE 消失或被第三方改写 | `round2_target_changed_after_entries_never_commits`：最终校验失败，入口补偿 1 次，消失可安全恢复时恢复全部六项，陌生内容保留且事务不清理。 |
| 空事务、部分应用、入口未开始/未完成、重复 finish | `round2_finish_requires_complete_files_and_entries`，清单未完成不得落提交标志；部分应用可从盘恢复。 |
| 新装、升级、同版、v1→v2 连续执行 | `install_then_uninstall_keeps_strangers`、`upgrade_keeps_user_data`、`legacy_backups_do_not_block_repeated_upgrade`、`backup_named_directories_are_never_deleted`、v1 迁移、多次重启修复。R3 补上安装成功及实际卸载删除结果断言。 |

预检前/后摘要一致、入口调用 0、哨兵保留是文件与替身证据。`skip_acl=true` 不能证明 Windows 管理员 ACL 生效；未完整模拟任意第三方并发重命名、锁定所有不同目标及真正断电。`\0` 等截断/异常路径通过固定清单与重解析点检查拒绝；文件系统极窄 TOCTOU 窗口仍须 VM 故障验证。

## 4. S2-02 / S2-04：事务重启及清理

日志格式：第一轮无 `format` 的日志按旧格式 0 读取，第二轮 `format=2`，安装身份仍 `stateVersion=2`。首份活动 `journal.json` 有预期身份、原身份、SID、事务 ID 和根原状；先在 `.tidelink-preparing-<UUID>` 原子创建具有可信所有者/ACL 的目录，安全文件从创建开始使用私有 ACL，完整写入并同步，再同卷无覆盖改名为 `.tidelink-transaction-<UUID>`。只有活动发布后才修改根 ACL、创建用户目录、备份/应用载荷。目录创建先写前记录；恢复仅移除已记录的空目录。日志写入用 `journal.next` 与写穿替换；未知版本/路径/冲突事务均拒绝。准备区无完整日志时只允许严格的空区或 `journal.next`，并须核验私有目录；合法旧 `next=None` 日志必须无变更/入口/根 ACL 状态和严格内容。无可信记录的旧活动目录等不自动认领。

恢复流程：维护锁下 `validate_options`/`install_package` 先只读核验，准备/已结束清理可直接执行、不请求客户端下线；活动文件恢复前使用原单实例保护并复核。`recover_uncommitted` 走入口快照恢复及逆序文件恢复；收到回滚完成标志后不再要求入口快照。已提交清理核验新版身份/载荷、登记、可用入口快照及旧核哈希，清理名称区分 `.tidelink-cleaning-committed-<UUID>` 与 `.tidelink-cleaning-rolled-back-<UUID>`；最后日志丢失后只接受可信的空清理目录。若已提交且最后记录已消费，再用同版安装器载荷与当前身份核验后清理。未知对象、占用或摘要不符停止并保留现场。不删除用户数据、第三方同名目录及无日志 `.bak-upgrade`。首次恢复要求重新确认安装选项，下一次可以正常维护。

| 编号 | 离线覆盖 | 尚未证明的边界 |
|---|---|---|
| T01 | `round2_initial_record_is_recoverable_after_process_exit` 新建根和已存在空根各一子进程；`round2_restart_matrix_preparation_and_cleanup`：准备目录刚建、合成半截 `journal.next`、写完未发布、完整日志未发布、刚活动发布；父进程重新读盘、两次完整重试。旧初始化 `next=None`：`round2_legacy_empty_preparation_and_unknown_tree`。 | 实际管理员 ACL 拒绝/创建失败、硬断电、新建根路径的每个准备中断点与 ACL 组合；新根在首条日志之前中断只可能遗留空目录，可再次选作安装根。 |
| T02 | 重启矩阵实际写前目录记录、目录建后、首项备份完成（升级）、替换第 1/5/6 项前后，另 `fresh_install_interruption_is_recoverable_in_another_process`（齐全六项，身份替换前退出 77），新装/升级比较旧受管文件。 | 用户数据目录由其它进程同时创建/改权限、所有备份文件占用的组合；需真 ACL 夹具。 |
| T03 | `round2_entry_interruption_restores_across_processes`：新装/升级 × `entries_started` / 新链接 / 旧链接移除 / 部分登记字段四阶段，磁盘 JSON 与跨进程替身链接字节/登记类型哨兵逐项还原，补偿一次、无额外入口、合成 DPAPI 哨兵保留，进入生产同用恢复函数。第一轮 `partial_registry_write_restores_original_types_and_preserves_other_values` 仍执行。 | 替身登记不是实际 HKLM、真实 COM 快捷方式或跨账户 Known Folder；未覆盖实际 HKLM 部分写失败后的进程终止。 |
| T04 | 重启矩阵最终标记前后及清理阶段；提交前恢复旧字节，提交后保持新版。`restart_from_disk_rolls_back_uncommitted_or_cleans_committed_files`、`v1_upgrade_commits_v2_and_removes_only_verified_old_core`。 | 旧核心存在时最终标记与删除之间的单独跨进程点、最终标记写失败且磁盘状态不确定的真实 I/O 注入。 |
| T05 | 重启矩阵分别在回滚标记后、清理改名后、入口快照删除后、最后日志删除后中断；提交与回滚两条路径。`round2_cleanup_locked_record_is_retryable_without_rollback` 锁最后记录造成清理错误，再开启仍已提交且不可回滚，解除后完成。 | 真管理员目录删除失败及 ACL 导致清理拒绝；没有使用断电 VM。 |
| T06 | `round2_locked_backup_and_conflicting_logs_preserve_recovery`：锁备份导致回滚失败、原副本保留、解除占用重载可恢复；另最后标记锁定与末日志锁定用例。重启矩阵补回滚恢复卸载器/GUI 后再次中断，新装/升级均核验旧态。`round2_rollback_keeps_material_when_new_root_has_unexpected_data`：新装新建目录有未知数据或被句柄锁定时不得消费恢复日志，保留哨兵，解除故障后恢复和重试。追加红测 `additional-red-rollback-dir.log` 退出 101、1 失败，修复后的筛选通过。 | 更多组合，以及所有目标/备份同时被锁。 |
| T07 | 同名陌生对象、未知格式/错误安装 ID、损坏 JSON、多个冲突记录、未知条目、准备目录陌生内容，普通预检拒绝且独立测试实例无退出通知；`round2_transaction_tree_junction_is_rejected_without_touching_target` 实际事务 `new/` 内 junction 拒绝，外部哨兵与受管载荷均未改，解除后恢复；已有 `nested_junction_rejected_before_any_payload_deletion` 覆盖 data 内 junction。 | 私有事务 ACL/所有者伪造和非管理员 worker 的真实 UAC 矩阵需隔离 Windows。 |

重启矩阵的专属退出码 79（准备/清理/替换）和 80（入口）是测试故障到达证据；测试二进制退出 101 不被接受。文件测试的 `skip_acl=true` 只绕过系统权限落地，完整身份/清单/哈希检查仍执行。S2-02/04 主恢复路径有离线证据，T01–T07 完整管理员实机及上表缺子场景仍为发布阻塞。若陌生材料或终态无法核验，不重试覆盖、不手动清除事务，保留日志与副本供后续人工核查。

## 5. S2-03 网络探测节流

`StartProbe` 区分 Ready、WaitingNetwork、Blocked、Cancelled、Stale；`start_probe_job` 与 `take_start_probe` 从真实 `attempt_start → finish_start_probe → on_timer` 路径抽取并生产调用，保存同一连接意图 revision 和网卡身份。无网结果以检查完成 `Instant` + 2000 ms 建截止，无论 `WM_TIMER` 或会话通知，所有启动入口统一过截止和退避门槛；待检查状态只消费已结束线程，取消/换卡后的晚到结果丢弃。等待时不再闪回连接文案，真实结束后恢复低频轮询。夜间等待、5 分钟冷却、2/5/15/30/60 秒退避与稳定健康重置保持。

| 编号 | 测试及计数 |
|---|---|
| N01/N02 | `round2_no_network_probe_respects_poll_interval`：0、50、100、150、200、250、300、1999 ms 全禁止，2000 ms 才允许。`round2_controller_probe_threads_wait_and_cancel` 使用生产 Controller 启动真实线程、假枚举空列表，调用同一截止条件。 |
| N03 | 同一 Controller 60 秒虚拟时间每 50 ms 唤醒，首次计入且含边界 31 次启动/31 次完成，重复启动被拒、最多 1 个在途任务、实际 SessionManager 启动 0；认证失败数/启动数均为 0，无冷却，跳过长休眠只启动一个任务。 |
| N04 | 同一真实线程用同步通道阻塞，撤销意图后释放，晚到 Ready 必为 Cancelled，SessionManager 0，重新手动连接可用；`round2_network_deadline_preserves_backoff_and_discards_stale_work` 换身份后 Stale、退出禁止启动；`controller_owns_real_offline_session_through_disconnect_and_reconnect` 真实离线会话切换合成账号、回收后重连。 |
| N05 | `round2_network_deadline_preserves_backoff_and_discards_stale_work` 原有 2 次认证失败/1 次启动不清零，网络 2 秒截止先到也必须等 5 秒认证退避；生产线程工厂替身注入创建失败，立即取消本次意图、无在途任务、可再次手动连接。检查线程阻塞与解除、取消和退出门槛有证据。真实 OS 耗尽线程资源、交互消息泵、系统托盘及 60 秒实桌面文案采样未实测。 |

测试经过生产统一决策和真实 Controller 的短线程生命周期，没有直接运行现用 GUI。`WaitingNetwork` 结果对应 `Waiting/等待网络` 文案；虚拟时间断言的是调度及结果序列，没有把它描述为真实通知区或窗口的截图序列。真实断网、网卡拔插、托盘与维护退出的交互验收仍需隔离桌面。

## 6. S2-05 / S2-06：驱动结果和设备身份

### 驱动

`installed_result` 是应用提交后的单独结果构造。检测兼容驱动在缓存工厂之前，仅官网下载需要创建全新受保护目录（明确所有者及 DACL）；OEM 已有文件不创建下载区。不改变 SHA-256、Authenticode、用户官方向导确认与共享驱动规则。缓存失败 `ok=true`、`driver=download-failed`、原安装目录/版本、迁移提示、`launch=false`；Setup 原页面契约进入 `RetryDriver`。真正文件事务错误仍走安装失败分支，已有事务时驱动重试被拒。

| 输入 | 证据 |
|---|---|
| 缺驱动 + 工厂失败；已就绪 + 工厂必失败 | `round2_cache_failure_is_a_retryable_installed_result`：前者工厂 1、下载 0、向导 0、结果 JSON 保留路径/版本、迁移提示、禁止 launch；假驱动就绪后的再次调用不碰缓存，工厂累计仍 1，结果可启动。 |
| 页面与 JSON | Setup `round2_driver_preparation_failure_uses_retry_page`：序列化/反序列化结果实际送入 `setup_window::finish`，RetryDriver 按钮/禁止启动，成功结果转 Ready。 |
| 下载/校验失败、取消、需重启、下载完成但不可用 | `offline_falls_back_then_offers_retry`、`hash_or_signature_failure_never_executes_download`、`cancellation_before_and_during_download_prevents_execution`、`reboot_results_are_not_launchable_even_when_dll_is_present`、`successful_exit_without_working_driver_never_reports_ready`、`installer_cancel_and_busy_remain_retryable`。 |
| 缓存未知内容、清理失败 | `round2_driver_cache_cleanup_preserves_unknown_objects`：陌生文件保留，失败提示，已经安装结果仍为真。 |
| 仅驱动重试 | worker `driver_only` 分支核验无 pending、目录/版本/安装身份、登记，并直接进入 `installed_result`，不调用 `install_package` 或退出请求。CLI 仍先 `require_driver` 再请求客户端退出。真实 worker 跨 UAC、驱动重试前后实际 HKLM/快捷方式与文件字节的 VM 计数仍待做。 |

### 指定网卡

- 有可靠 ID：使用完整 AdapterName/GUID，对应 Packet `\\Device\\NPF_{GUID}`（实际字符串为单反斜杠分隔），大小写无关，去明确 NPF 前缀和配对花括号后完整匹配，不用友好名、索引或后缀。指定 B 消失时即使 A 的 MAC/IP 完全相同也不能改开 A；B 返回后重新按 B 的当前设备及 IP 建代。显式 IP 仍要求属于所选接口。GUI 自动模式保持已有自动网卡排序及显式配置覆盖；独立 CLI 保留传入 MAC/IP 原语义。遗留无 ID 仅唯一 MAC；GUI 找到真实 ID 后本次连接固定该 ID，不改变用户数据格式。有旧非空 ID 而现在找不到时等待或由用户重新选择。
- `round2_probe_keeps_selected_guid_with_duplicate_mac`：A/B 同 MAC，明确 B，枚举前后重排仍 B；只有 A 时等待。`controller_owns_real_offline_session_through_disconnect_and_reconnect` 将生产检查结果构造 `SessionConfig` 后实际交给 SessionManager + 假 Packet inventory，对两种顺序/两份合成账号记录打开名 B。
- 核心 `selected_guid_survives_duplicate_mac_and_device_reopen`：A/B 同 MAC、同 `127.0.0.1/8`，B=`{22222222-2222-2222-2222-222222222222}`，先 A 后 B；打开日志只为 B。移除 B 留 A，退役两端点后无 A 打开；B 返回且换 `127.0.0.2/8`、重排，只有 B 打开第二次，UDP Info 地址为 `[127,0,0,2]`，两代登录前及结束 Logoff 全属 B（4 次）；停后端点 0。`selected_adapter_and_auto_selection_use_exact_identity` 覆盖唯一/歧义 MAC、稳定 ID、大写/前缀、非 NPF 模糊后缀、自动有网关优先及显式 IP 不存在时在打开设备前拒绝。原 `changed_device_address_retires_both_protocols_before_reopening` 保留。
- 这些是实际模拟端点、EAP/UDP 代次和报文地址证据。实际 Windows Packet 设备名、真实路由（同 IP 多接口）、VPN/休眠、DHCP 和真实 Logoff 仍须授权网络实测。Windows 10022 根因未确定。

## 7. 离线验证与候选包构建

所有命令在 `drcom4scut-rs` 运行，`$tc='+nightly-2026-09-06-x86_64-pc-windows-gnu'`，`$t='x86_64-pc-windows-gnu'`，`$core='../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/Cargo.toml'`，`CARGO_NET_OFFLINE=true`，临时环境路径见第 1 节。`--ignored` 不做无筛选运行。`final-exits.tsv`、`targeted-exits.tsv` 保留完整一次复验记录（核心 38/38/41，通过；GUI 默认 198、offline 199、release 198；Setup 6、卸载器 4；退出均 0）；最后发现并补修新装目录被占用的回滚问题及增加线程创建失败和其他故障点后，GUI 再做同样全量复验，核心源码未改变。

| 命令（`cargo $tc` 后） | 最终日志 | 通过 / 忽略；退出码 |
|---|---|---|
| `test --offline --locked --target $t --manifest-path $core` | `final-core-default.log` | 38 / 1；0 |
| `test --offline --locked --target $t --manifest-path $core --no-default-features --lib` | `final-core-lib.log` | 38 / 1；0 |
| `test --offline --locked --target $t --manifest-path $core --features offline-tests --lib` | `final-core-offline.log` | 41 / 1；0 |
| `test --offline --locked --target $t --lib --bin drcom4scut-Setup --bin uninstall` | `verified-gui-default.log` | GUI 200 / 3；Setup 6 / 1；卸载 4 / 1；0 |
| `test --offline --locked --target $t --features offline-tests --lib --bin drcom4scut-Setup --bin uninstall` | `verified-gui-offline.log` | GUI 201 / 3；Setup 6 / 1；卸载 4 / 1；0 |
| `test --offline --locked --release --target $t --lib` | `verified-gui-release.log` | 200 / 3；0 |
| `build --offline --locked --release --target $t --features offline-tests --example session_smoke --example icon_asset` | `verified-examples-build.log` | 构建 0 |
| `build --offline --locked --release --target $t --example ui_preview` | `verified-preview-build.log` | 构建 0 |

按最大覆盖的 `offline-tests` 口径：**252 通过（41 + 201 + 6 + 4），0 失败，6 忽略**，不累加重复 profile。第一轮历史 230/6；新增 22 个通过项。忽略项为真实设备、官方驱动下载/签名、真实驱动登记读取、真实生产 Run 值删除和两项显式离屏渲染。真实系统操作类保持忽略；离屏渲染另行明确筛选执行。

| 非零筛选 | 实际命令（`cargo $tc` 后） | 证据 |
|---|---|---|
| S2-01～06 GUI/事务/驱动库红绿回归 | `test --offline --locked --target $t --features offline-tests --lib round2_ -- --test-threads=1` | `verified-round2-targeted.log`：19 通过 / 0 失败，185 筛掉，0 退出；各测试名见第 2–6 节。 |
| S2-06 核心选择及代次 | `test --offline --locked --target $t --manifest-path $core --features offline-tests --lib selected_ -- --test-threads=1` | `final-core-selected-filter.log`：2 通过 / 0 失败，40 筛掉，0 退出。 |
| S2-05 Setup 页面 | `test --offline --locked --target $t --bin drcom4scut-Setup round2_ -- --test-threads=1` | `final-setup-filter.log`：1 通过 / 0 失败，6 筛掉，0 退出。 |
| 安装/卸载离屏渲染 | `test --offline --locked --target $t --bin drcom4scut-Setup --bin uninstall render_compact_ -- --ignored --test-threads=1` | `final-offscreen.log`：各 1 通过，0 退出；`DRCOM_UI_ARTIFACT_DIR=$work\snapshots-final` 产生 170 PNG；未启动真实交互窗口/产品。 |

中间过程留痕：`full-gui-offline.log` 的 Rust 2024 返回闭包生命周期过捕获编译失败，补精确 `use<>` 后最终复验通过；`verified-round2-filter.log` 第一次 junction 夹具路径写成混用 `/` 导致 mklink 参数拒绝，纠正为分段 join，`verified-junction.log` 1/1 通过，并在最终全量及 19 项筛选中再次通过。追加目录回滚红测真实失败后最终通过。上述失败日志均保留，最终成绩只取成功的对应命令。

第一轮回归名保留且已逐一从最终日志确认 `ok`：`repeated_identity_without_success_is_not_authenticated`、`failure_invalidates_old_udp_even_after_next_success`、`changed_device_address_retires_both_protocols_before_reopening`、`legacy_backups_do_not_block_repeated_upgrade`、`backup_named_directories_are_never_deleted`、`registration_failure_rolls_back_identity_and_all_payloads`、`fresh_install_interruption_is_recoverable_in_another_process`、`controller_owns_real_offline_session_through_disconnect_and_reconnect`。新回归均在现有 lib/bins 测试目标与 workflow 的 `offline-tests` / 默认 release 中被覆盖，无新增 `tests/*.rs`；不将不同 profile/feature 重复执行、子进程或参数化场景累加为独立用例数。`workflow-check.log` 本地 YAML 解析并检查精确测试入口成功，工作流远端未跑。

### 长测及故障记录

第一批 `session-100.log`、`session-faults.log` 已通过，保留中间证据。最后一轮核心与模拟宿主源码已固定后的复测：`session_smoke --cycles 100 --out "$work\session-final"`，`final-session-100.log` 退出 0，100 正常 + 13 故障/恢复，结束每轮活动端点均 0，正常停止 P50/P95/最大 61/62/256 ms；100 个正常轮合计 208.110 秒，宿主累计 CPU 约 5.61 秒（含采样及测试机器负载），就绪/兜底唤醒中位 9/2。模拟打开阻塞等待约 3042 ms 仍未假报完成，释放后回收。第 0/9/39/79/99 正常轮私有提交 974,848 / 1,044,480 / 1,056,768 / 1,265,664 / 1,286,144 字节、句柄均 79，后段 1 线程。`final-session-faults.log` 四轮 `--cycles 1 --rounds 4 --out "$work\faults-final"` 退出 0，各轮 1 正常 + 13 故障/恢复，端点全部归零；P50/P95/最大分别 62/62/62、62/62/62、61/61/62、62/62/62 ms。不可写日志场景句柄 79→80、80→80、80→80、80→80，第四轮末测得 2 线程、1,212,416 字节私有提交。保留全部正常/故障日志；未把一次增长解释为泄漏或无泄漏，未将这些样本当作持续丢包/长时间真实驱动性能。长测后仅追加安装回滚/GUI 检查线程调整（未改变核心及模拟宿主源码）；最终产物对应的宿主重新构建，`session_smoke --cycles 2 --out "$work\session-verified-short"` (`verified-smoke.log`) 退出 0，2 正常 + 13 故障、端点 0，P50/P95/最大均 61 ms，`icon_asset --probe-resource "$work\icon-probe-verified"` (`verified-icon-probe.log`) 退出 0 十档。10 ms 核心等待策略未改。

`icon_asset --probe-resource "$work\icon-probe"` 退出 0：资源 ID 1 十档，缺根与坏缓存哨兵不变，未注册真实 shell。`icon_asset "$work\generated.ico"` 和 `python scripts/check-icon.py "$work\generated.ico"` 均 0，生成十档与批准 ICO 存像素差异，未替换批准资源。`powershell.exe -NoProfile -File scripts/test-resolve-preview.ps1 -Scratch $work` 退出 0；`python scripts/test-verify-source.py 63b76f06e7c3a947d0b97e4e324148cca57883d9 $work` 退出 0，225 个历史 Git blob 和五个负例通过。源码归档只为 0.4.1 验证工具演练，未提交的第二轮无可信发行源码 ZIP。

### 候选包

生产 target `$work\prod-target` 为本轮独立且仅默认特性构建目录（与 test-target 分离）。最后追加故障修复后，最终候选输出到 `$work\release-verified`、`$work\payload-verified`，首轮证据根不同且 `release-handover` 与 `payload-handover` 不变；本轮中间候选 `release/`、`payload/`、`release-final/`、`payload-final/` 也保留，仅以 `*-verified` 目录为交付。实际执行：

```powershell
powershell.exe -NoProfile -File publish-setup.ps1 -BuildDirectory "$work\prod-target" -PayloadDirectory "$work\payload-verified" -ReleaseDirectory "$work\release-verified"
powershell.exe -NoProfile -File publish-portable.ps1 -ReleaseDirectory "$work\release-verified"
python scripts/verify-native-release.py "$work\release-verified" "$work\payload-verified"
python scripts/test-verify-native-release.py "$work\release-verified" "$work\payload-verified" "$work\negative-verified"
python -O scripts/test-verify-native-release.py "$work\release-verified" "$work\payload-verified" "$work\negative-verified"
```

`package-verified-exits.tsv`：以上五条命令全部退出 0。两种 Python 模式各 12 个定向负例全部拒绝（stale-setup、unexpected-pe、checksum、portable-core、driver-import、mixed-version、missing-zip、duplicate-entry、stale-readme、manifest-brand、version-brand、setup-icon）。日志 `verified-package*.log`。只有本轮最终构建成功且发行校验通过的产物才列作候选。

## 8. 最终产物及复核

候选文件（链接指向绝对路径；字节数与 SHA-256 也见 `$work\artifacts-verified.csv`）：

| 文件 | 字节 | SHA-256 |
|---|---:|---|
| [TideLink-0.4.2.exe](C:/Users/huzhe/AppData/Local/Temp/opencode/tidelink042-round2-32c3a9b9131e493eb33c76f3d1f34398/release-verified/TideLink-0.4.2.exe) | 3,779,072 | `5f66a68680a5f1047c1eca38babc003a519e23bf50b3eb170d33786e713c6abe` |
| [setup/TideLink-Setup-0.4.2.exe](C:/Users/huzhe/AppData/Local/Temp/opencode/tidelink042-round2-32c3a9b9131e493eb33c76f3d1f34398/release-verified/setup/TideLink-Setup-0.4.2.exe) | 8,786,432 | `1fa81f88c37a580e6e62d97af7382bcbf60b8b6418c4bde352c2db55ff4b1093` |
| [TideLink-Portable-0.4.2-win-x64.zip](C:/Users/huzhe/AppData/Local/Temp/opencode/tidelink042-round2-32c3a9b9131e493eb33c76f3d1f34398/release-verified/TideLink-Portable-0.4.2-win-x64.zip) | 1,882,282 | `3e14e81a4ca44a6360c4f4aef8c80a76d83840f8a9d6450c04227806e0221a8a` |
| [SHA256SUMS-native-0.4.2.txt](C:/Users/huzhe/AppData/Local/Temp/opencode/tidelink042-round2-32c3a9b9131e493eb33c76f3d1f34398/release-verified/SHA256SUMS-native-0.4.2.txt) | 284 | `694c96680c4210acff060f5b64a640b579f0778b9859c8b8c1f14bd720fa7e33` |
| [payload-verified/drcom4scutGUI.exe](C:/Users/huzhe/AppData/Local/Temp/opencode/tidelink042-round2-32c3a9b9131e493eb33c76f3d1f34398/payload-verified/drcom4scutGUI.exe) | 3,779,072 | `5f66a68680a5f1047c1eca38babc003a519e23bf50b3eb170d33786e713c6abe` |
| [payload-verified/uninstall.exe](C:/Users/huzhe/AppData/Local/Temp/opencode/tidelink042-round2-32c3a9b9131e493eb33c76f3d1f34398/payload-verified/uninstall.exe) | 2,365,952 | `d7fd334aa1d05e47daf24827502798343b09532761cf1d298c1eac4d59af9705` |

`verified-package.log`：三份 PE 均为 amd64、0.4.2.0、TideLink、PerMonitorV2，GUI `requireAdministrator`、Setup/卸载器 `asInvoker`，10 幅批准图标各匹配，许可、导入、嵌入负载、ZIP、SHA 清单均通过；没有独立认证核心。`verified-sentinels-and-hashes.log` 独立重算六文件哈希、长度，逐字节确认 GUI 分发、安装载荷与便携 ZIP 的实际入口一致；检查三份 PE 不含九个本轮测试注入/合成凭据哨兵（ASCII 与 UTF-16LE）。生产默认特性且测试钩子位于 `cfg(test)`、离线假设备位于 `offline-tests`。未签名，不运行实际产品，也没有第二轮发行源码归档。

## 9. 剩余发布阻塞、回退与结论

| 项目 | 发布门槛 |
|---|---|
| 事务实际系统操作 | **未实测。** 快照 VM 中管理员/合成普通用户、新根/空根、原目录 0.3.x v1/0.4.1 v2、新装、同版修复、GUI/CLI/卸载重试；逐一检查实际 ACL/所有者、HKLM 部分写、跨账户链接与合成旧 DPAPI 数据，覆盖 T01–T07 尚缺故障点及真实断电。处理不可信日志与残留只允许保留备份人工复核。 |
| 驱动与交互桌面 | **未实测。** 干净无驱动 Windows、缺 DLL 提示、真实缓存创建/清理失败后的仅驱动重试、官方向导取消/重启；隔离桌面 100 次窗口收放、DPI 100/125/150/200%、浅深主题、Alt+Tab、托盘、Explorer 重建与真实无网等待 60 秒。 |
| 真实校园网 | **未实测。** 分别取证真实 EAP Success 与完整 UDP 心跳，手选卡、同 MAC/VPN、DHCP 换址、拔插、休眠/唤醒、夜间等待、手动断开再连和长时间运行。不能用 HTTP 可达或模拟报文代替；10022 未定位。 |
| 发布授权 | **没有授权。** HEAD 仍为 0.4.1，第二轮仅本地候选，无远端 CI、生产签名或本轮发行源码附件。 |

源码回退应先比对 `$work\before.csv` 和 `round2-changes.csv`，按本轮依赖逆序恢复拟修改文件的接手原始字节：S2-06 核心 device/npcap/session/offline/lib 与 GUI adapters/compact；S2-05 driver_flow/Setup；S2-03 Controller 的 probe 与测试计数；S2-02/04 和 S2-01 的 transaction/flow/acl 必须成组（完整清单和清理阶段共享 journal 格式）。文档勘误可独立回退。不要从 0.4.1 HEAD 还原文件，不要把第一轮未跟踪文件丢掉。安装恢复只由同版维护入口在可信阶段与材料基础上完成；已提交只清理、未提交逆序恢复、不确定保留现场；VM 回退用快照，不清空用户数据、手删事务或用旧安装器直接覆盖 v2。

**最终结论：** 三个已复现问题的红测均已转绿，追加的新装非空/占用目录回滚问题亦有红绿证据；清理阶段、驱动结果、手选设备身份三项静态风险已实施修复并取得上述主要离线矩阵证据。全量离线测试、长测、最终候选构建和发行验伪通过；`git -c core.whitespace=cr-at-eol diff --check` 退出 0，HEAD 未变化、无暂存，`handoff.md` 仍本地排除。第一轮全部六文件哈希相符。未完成表中部分专门故障点、实际管理员 ACL / Windows VM、隔离交互桌面和真实校园网验收，因此 **仍是发布阻塞的本地 0.4.2 候选**。不得作为正式版发布。
