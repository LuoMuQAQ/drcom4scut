# TideLink 0.4.2 第三轮验收报告

日期：2026-12-20。**本地候选，仍有发布阻塞。** 本轮基于第二轮未提交的 0.4.2 工作区，执行 [第三轮任务书](../docs/SOL_TIDELINK_0.4.2_ROUND3.md)；[第一轮](TIDELINK_0.4.2_REPORT.md) 和 [第二轮](TIDELINK_0.4.2_ROUND2_REPORT.md) 报告、源码及候选历史证据继续保留。

## 1. 接手基线、隔离和复审复现

- `main`，HEAD `63b76f06e7c3a947d0b97e4e324148cca57883d9`（0.4.1），接手无暂存。0.4.2 前两轮改动及未跟踪资料原地继续。`git status -sb`、HEAD、工作区和索引 diff stat、未跟踪清单已保存。
- 本轮唯一证据根（下文简称 `$work`）：`C:\Users\huzhe\AppData\Local\Temp\tl3-3fc66670`。`before/` 按相对路径保留 265 个接手文件的原始字节，包括未跟踪源码、脚本、工作流、文档、图稿及本地排除的 handoff；`before.csv` 是路径、长度、SHA-256。初始磁盘剩余约 14.3 GB，构建与测试均使用新根内独立 ASCII 路径，没有清理用户缓存。
- 工具链 `nightly-2026-09-06-x86_64-pc-windows-gnu`，rustc `1.100.0-nightly (f248f4038)`，目标 `x86_64-pc-windows-gnu`，GNU Binutils 2.45、Python 3.12.10 / Pillow 12.3.0。`toolchain.log` 记录版本。测试依赖均从缓存解析，`CARGO_NET_OFFLINE=true`、`--locked --offline`；调试测试设置 `CARGO_PROFILE_TEST_DEBUG=0`、`CARGO_PROFILE_DEV_DEBUG=0`。正式候选仅默认特性，`prod-target` 与测试 target 分离。
- 只执行临时文件、合成身份、独立进程对象、假入口/网卡/认证对端及明确回环端口测试；没有运行正式 GUI、Setup、卸载器，没有操作现用客户端、真实凭据、驱动、网络、产品登记或启动项。两项显式离屏渲染单独筛选。真实 Windows / UAC / 网络测试未获授权。未暂存、提交、推送、签名、打标签、上传、发布或触发远端 CI。
- `historical-artifacts.csv` / `historical-artifacts.log` 独立核对第一、二轮各 6 个原始文件的长度和 SHA-256，**12/12 相符**。

独立复审原件 `C:\Users\huzhe\AppData\Local\Temp\tidelink-r2.Dnis7J5R` 的 `SHA256-reviewed.txt` 已用 Git Bash `sha256sum -c` 核验，全部相符（`review-hashes.log`）。`review-only.diff` SHA-256 `fa64db74c00a47e1ddf6f4b020038f7cbbfa922b8569e99f8645fe9b2f80491e`。先在无 `.git` 的 `review-copy/` 原样副本跑核心及 GUI/维护测试，**252 通过、6 忽略、0 失败**（核心 41/1、GUI 201/3、Setup 6/1、卸载器 4/1；`baseline-core.log`、`baseline-gui.log`）。之后只对该副本 `git apply --check --ignore-space-change` 并应用探针，未应用到正式工作区、红测源码或发行构建。复跑结果：

| 独立复审探针 | 本轮原样观察 |
|---|---|
| prior checkpoint | 最新日志完整恢复；同事务较早有效记录导致旧 GUI、0.4.1 身份、新卸载器，`Ok`、无 pending、旧卸载器副本已删。 |
| foreign backup | `old/uninstall.exe` 独占创建 Windows 80；补偿返回 `Ok`，陌生对象消失。 |
| missing/edited old targets、last window | 旧目标缺失后入口仍被调用；预检后改写被采为旧基线；最后检查后的外部字节被覆盖并丢失。 |
| path flow | 165/170 成功；174 起实际替换、190/200 初始化失败，虽预检接受。错误 0x80070003。 |
| timer | 约 302 ms，1 次检查，6 次「等待网络」。 |
| GUID and source | 模拟 B 的 Info 换为 127.0.0.2；旁路真实绑定观测仍为 127.0.0.1，没有发认证包。 |

`review-gui.log`：8 匹配，5 失败、3 通过（其中 2 项仅打印路径观察）；退出 101。`review-core.log`：1 个观察通过，退出 0，不能计为实际出口通过。`baseline-exits.tsv` 保留四次命令退出码。故障均在新生成临时树内，未用原复审日志的绝对路径恢复。

### 正式红测（先于功能修复）

在本轮 `red-source/` 保存新增断言时的第二轮字节，未引入 review-only 探针。命令前缀 `cargo +nightly-2026-09-06-x86_64-pc-windows-gnu`，目标 `--offline --locked --target x86_64-pc-windows-gnu`：

| 筛选 / 原日志 | 实际结果 |
|---|---|
| `test … --features offline-tests --lib round3_ -- --test-threads=1 --nocapture`，`red-install.log` | 5 匹配，5 失败，退出 101：`round3_prior_checkpoint_preserves_complete_tree_or_material`（真实子进程退出 86 后卸载器混装）、`round3_foreign_backup_survives_failed_creation`（错误后清理仍成功）、`round3_last_replacement_window_preserves_external_write`（未拒绝改写）、`round3_upgrade_preflight_freezes_all_targets`（缺失 GUI 仍调用入口）、`round3_accepted_long_roots_complete_file_flow`（174 字符失败）。 |
| `test … --manifest-path ../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/Cargo.toml --features offline-tests --lib round3_ -- --nocapture`，`red-core.log` | 1 匹配、1 失败，退出 101：`round3_loopback_transport_uses_selected_source` 实际 127.0.0.1，期望 127.0.0.2。旧辅助函数只改为允许回环临时端口。 |

上述是实际期望安全行为的失败，不是编译失败或零匹配。后续增加参数化覆盖、终态、归属及真实控制器定时集成，保留原测试名；这些新增对照/扩展用例没有逐个宣称在旧源码独立红测。`red-exits.tsv`、`green-exits.tsv` 留存阶段结果。

## 2. S3-01：完整前态与恢复阶段

涉及 `src/install/transaction.rs`、`flow.rs`、`registry.rs`。恢复日志格式升级为 **format=3**，与安装身份 `stateVersion=2` 无关。固定六项顺序仍是 GUI、卸载器、三个许可、身份。

- 在只读预检冻结六项存在性、字节长度/SHA-256、卷序列号和文件标识、原始身份字节摘要、旧/新解析身份、根与许可目录标识、原 DACL、入口快照（类型与原始字节）。新装六项须原本不存在，升级六项须齐全。维护前以及退出后比较，不把后来写入的目标重新定为原态。
- 准备区首份日志携带这些身份及前态，活动发布后每次成功创建对象按实际句柄标识记录。`plan.json` 在首次受管文件变更前持久记录不可变前态、完整载荷清单、事务 ID、根/暂存标识和入口摘要。`journal.json` 与独立 `checkpoint.json` 记录进度及归属。每次使用独占临时名，写盘同步，先保留另一份可读凭据，再以无覆盖同卷发布新记录；已有记录只在对象及旧摘要核验后通过同一删除句柄消费。两个记录必须一致，且与不可变清单、实际目标及材料一致。写入间隙无足够证据时明确受阻，不能选时间较新者猜测。
- 应用前后验证六项清单；入口开始、完成、补偿完成、最终提交、回滚完成、清理改名均有状态约束。恢复先对整个受管树、所有备份及归属做只读检查，再允许入口补偿和逆向移动。入口恢复核对原值及类型/链接字节，已匹配原始值时无需再次写入。活动阶段缺少所需入口快照拒绝继续，终态清理名称与记录须对应。清理从不把已提交当成未提交。
- 格式 0 / 2 兼容读取；完整记录和能证明原本不存在的合法新装部分记录可恢复。旧升级日志如果尚有未记录目标、没有原字节摘要，无法证明完整旧树，明确拒绝自动恢复；格式 0 不具备预期暂存清单的 opaque 部分记录、无归属的目录/临时文件也阻塞。保留严格的旧空准备及可信空清理残留处理，不认领无日志 `.bak-upgrade`。未知版本、多个事务、日志/对象冲突均停止。回滚成功不再容许原反例的混装+无 pending+删除唯一副本。

### A01–A04 对照及故障覆盖

以下用例在最终 `round3_` 筛选/全量 lib 中分别执行，跨进程退出码为 86、87、88（第二轮 77–80 保留）。参数化场景**不计作独立 Rust 测试**。

| 编号 | 实际测试及断言 | 剩余边界 |
|---|---|---|
| A01 | `round3_prior_checkpoint_preserves_complete_tree_or_material`：两次独立旧安装，子进程第二项换完后退出 86；最新日志六项旧字节/身份恢复，早期有效记录两次重读均受阻，旧卸载器备份、个人哨兵与 pending 保留。 | 故意注入有效旧记录，非硬断电。 |
| A02 | `round3_checkpoint_matrix_all_six_targets`：新装/0.4.1 升级/同版相同载荷 × 6 项 × 前后边界 × 最新或重放应用前记录，72 个子场景；最新完整恢复，早期记录保留实际目标及现存副本，重复读盘仍拒绝。旧身份原字节及用户文件对照；第一、二轮重启矩阵继续覆盖两次修复。 | 同版身份序列化还存在原始字节差异；未枚举所有更早中间日志相互组合、实际硬件断电与入口同时发生的全部组合。 |
| A03 | `round3_entry_stale_checkpoint_blocks_before_compensation`：真实 `install_files_with` 跨进程入口替身，退出 87，最新恢复一次、早期记录入口调用 0。`round3_terminal_checkpoint_conflicts_and_partial_next_are_non_destructive`：提交前后、回滚完成、清理改名、入口快照消费 × 最新/较早/半写 journal.next（15 子场景，退出 88）；已提交不降级，冲突保留目标和副本。保留 `round2_entry_interruption_restores_across_processes` 的实际替身入口快照四阶段。 | 真实注册表/COM 及任意两份日志同时被回退需要 VM；补偿完全执行但进程在持久化补偿标志前退出时，生产先比对原入口值，跨进程真实 HKLM 未验证。 |
| A04 | `round3_legacy_partial_records_recover_or_block_unexplained_backups`：0/2 完整已记录升级正常，未知备份/无法证明的部分记录阻塞。`round3_legacy_fresh_partial_with_manifest_has_known_absent_prestate`：格式 2 可信新装部分恢复，格式 0 暂存尾无摘要受阻。`round2_legacy_empty_preparation_and_unknown_tree`、`round2_locked_backup_and_conflicting_logs_preserve_recovery`、`round2_restart_matrix_preparation_and_cleanup` 保留空准备、损坏/未知记录、锁定、二次恢复和两种 cleaning 中断对照。 | 旧格式无法增加其历史上未保存的前态及文件 ID；此类现场保全后需人工核对匹配版本。没有假称可自动恢复每种旧遗留状态。 |

## 3. S3-02：删除权限与对象归属

`transaction.rs` 将固定树白名单和实际拥有对象集合分开。独占创建成功且校验后的文件标识来自**创建时的句柄**，拒绝认领失败创建的同名对象；目录先记意图，完成独占创建后才确认 ID。暂存文件、备份、入口/计划/日志、两种实际换出物分别由相应记录约束。Windows NTFS 文件标识使用卷和文件索引；初次绿测发现重命名同名文件时文件创建时间可能受 tunneling 影响，实际身份使用稳定索引而非时间。安全清理通过同一打开的删除句柄核对对象 ID、类型及适用哈希，拒绝共享写/删，再 `SetFileInformationByHandle(FileDispositionInfo)`，而不是对重新解析的同名路径盲删。可丢弃的损坏新版暂存对象在能证明仍是自己创建的情况下允许清理；旧副本必须核对摘要。未知目录、重解析点、锁定与未知临时记录保留。

| 编号 | 测试证据 / 行为 | 未完整覆盖 |
|---|---|---|
| B01 | `round3_foreign_backup_survives_failed_creation`，六项各不同/相同字节（12 子场景，`expanded-B01-retry.log` 1/1 通过，退出 0）；失败即时补偿、重复读盘拒绝、注入哨兵原样保留；移走试验占位后可恢复。 | 生产管理员 ACL 与恶意进程的真实竞争另测。 |
| B02 | `round3_owned_backup_replacement_and_directory_intent_are_not_deletion_rights` 将已确认备份换成同内容不同 ID，原副本保留；归还可证明对象可恢复。`round2_locked_backup_and_conflicting_logs_preserve_recovery`、`round2_cleanup_locked_record_is_retryable_without_rollback`、`round2_transaction_tree_junction_is_rejected_without_touching_target`。半写日志冲突见 A03。 | 文件创建成功但写入/ID 记录间突然断电的完整组合未实测；此窗口无可信所有权记录时按受阻保留。 |
| B03 | 同一用例注入 `record_created_dir` 后他方的空 data 目录，不能删除；`round3_fresh_root_unrelated_file_does_not_consume_recovery`、`round2_rollback_keeps_material_when_new_root_has_unexpected_data`、`round2_stage_corruption_and_late_missing_file_roll_back`：未知数据/目录/锁不消费记录，解除后重试。format 3 不使用共享 restore.tmp，旧格式未知 restore.tmp 拒绝。 | 实际创建/打开目录句柄间的极窄并发窗口和旧日志中全部临时名/目录形式未覆盖；生产 ACL 是前提。 |

## 4. S3-03：守住预检、实际替换和补偿边界

`flow.rs::preflight_install_dir / reserve_for_install / install_files_frozen / install_package` 串联 `transaction::snapshot`：缺项或旧完整性问题在请求退出前拒绝；维护保留期间重核原对象；实际创建事务时继续使用原前态，第一项应用前全六项重核。注册和快捷方式也先捕获并重核。新根独占创建，升级沿用原 ID/SID、偏好和数据；v1 核心仍按原已验证声明在最终提交后清理。

`commit` 不再使用无实际换出副本的覆盖替换：预备复制到 `old/` 后，记录实际应用意图。旧目标以同卷、无覆盖 `MoveFileExW(MOVEFILE_WRITE_THROUGH)` 移入本次唯一私有 `swap/`，立即核验实际换出的原标识和摘要，与冻结前态一致方可将新版移入空目标。复制的旧副本与实际换出的对象相互独立，不会把唯一旧副本当作可覆盖的系统备份槽。升级新版 DACL 由冻结旧 DACL 设置并核验；旧对象本身保留其原权限。逆向恢复先把本次新对象移至受保护 `undo/`，核实它仍属于本次操作，再以无覆盖移回实际旧对象。若换出的对象不符，尝试无覆盖放回；若路径已被他人占用，保留 `swap/undo` 中的字节并拒绝清理。实际目标被外部删除、而还没有可信副本时错误明确指出缺失、不承诺恢复。

| 编号 | 测试及断言 | 尚需验证 |
|---|---|---|
| B04 | `round3_upgrade_preflight_freezes_all_targets`：各受管项在 BEFORE_COMMIT 删除，首次正式替换 0，入口调用 0，其余五项字节一致，实际缺失不虚报有备份。 | 真实提权预检与客户端退出间的并发变化需 VM。 |
| B05 | 同用例六项分别缺失、异长、等长、同路径等字节不同对象，另有效旧身份偏好改写（B04+B05 共 25 子场景，`expanded-B04-B05-retry.log` 1/1 通过，退出 0），未重新采为基线；原对象在注入指定保全路径。原 `upgrade_keeps_user_data`、v1 迁移及同版连续升级保留。 | 已存在的复杂非默认 Windows 权限原样迁移需实机。 |
| B06 | `round3_last_replacement_window_preserves_external_write`；`round3_actual_displaced_and_inverse_move_detect_late_writes` 在最后核验后、实际移动前注入，GUI/卸载器/身份三个位置，正逆向共 6 子场景；外部字节在目标原处或保全位置，旧备份可查，失败后再次恢复仍拒绝不可信对象。 | 真正 OS 调度、持有长时间写入句柄、部分系统调用成功以及断电需 VM。 |
| B07 | 同一逆向测试、A03/A04、`round2_target_changed_after_entries_never_commits`、`registration_failure_rolls_back_identity_and_all_payloads`、v1 最后一项占用与重启矩阵；陌生对象冲突时先整体只读拒绝，不再先反写入口或恢复其他项。 | 并发改写结合实际登记失败/真实锁/二次进程中断的完整笛卡尔组合仍待测。 |

已有回归中两项断言按第三轮更强安全语义更新：`round2_target_changed_after_entries_never_commits` 遇陌生目标要求入口补偿 0 且其他实际文件保持故障现场（此前要求先补偿后遇冲突）；`failed_first_install_leaves_an_empty_retryable_directory` 要求先保留无法解释的目标目录和事务，移除夹具注入物后再恢复重试。原来的部分升级夹具补齐所有六项，不使用缺项作为正常升级。其余前两轮测试及名称保留。

## 5. S3-04：Windows 路径预算及文件流程

`validate.rs` 区分身份逻辑规范化与新装路径预算，以规范化绝对路径 UTF-16 单元计数（200 上限）；保留设备/UNC/相对路径/`..`/保留名/重解析链拒绝，单分量最大 255 单元，无法读取属性的错误不再一律当作不存在。已有曾通过 UTF-8 200 字节限制的根仍在 UTF-16 200 范围，身份解析不套新装预算。

内部 `win32_path` 仅给已核验 DOS 文件路径加 `\\?\`，在 `MoveFileExW`、`CreateFileW/CreateDirectoryW`、`GetNamedSecurityInfoW/SetNamedSecurityInfoW`、属性检查和链接文件重命名的调用边界使用；Rust 标准库处理普通文件长路径。原身份、登记、COM 快捷方式目标等仍为普通路径。实际名称预算见 `workflow-and-path-budget.log`：root=200 时 preparing/active/committed-cleaning/rolled-back-cleaning 的最长 `swap/licenses/lucide-LICENSE` 组合分别为 286/288/295/297 个 UTF-16 单元，扩展前缀 4 及 NUL 1 后为 291/293/300/302；`checkpoint.next`、`plan.json` 等更短。同卷源及目标均转换。v1 `runtime/<64 hex>/drcom4scut.exe` 也可超 260，由 std 文件 API 处理；用户 SID 子树按每个实际分量检查，ACL 使用扩展路径。GUI/卸载目标根+EXE 小于 260，快捷方式父目录和临时 `.tidelink-<UUID>.lnk` 在预检核实 Shell 预算。驱动缓存名保持原前缀，30 个十六进制字符使 200 根下官方 `npcap-1.88.exe` 路径最多 259 单元+NUL（独占创建）。卸载、自删除辅助路径不扩大发行文件所有权。

| 编号 | 实际验证 | 未实测 |
|---|---|---|
| C01 | `round3_accepted_long_roots_complete_file_flow`：165/170/174/175/176/178/179/180/185/186/190/195/198/199/200 共 15 根，各新装、再次覆盖并清理，实际身份读取且无 pending。原 174 红测已转绿。 | 默认长路径策略的独立干净 VM、实际 ACL 全流程。 |
| C02 | `round3_utf16_path_boundaries_and_long_upgrade_rollback`：含中文、空格、代理对的实际 200 UTF-16 根（UTF-8 >200）通过，201 拒绝；原 validate 测试继续拒绝非法类型/重解析点等。 | 更多多分量及每一种 Windows 保留名、明显超长夹具未全排列。 |
| C03 | 上述最长 Unicode 根实际 v1→v2、同版修复、身份锁失败/重试，匹配旧核心清理和卸载 payload 替身；原 0.4.1 升级、日志/清理跨进程矩阵在短根保留。 | 最长根所有中断点、两种 cleaning 分支与真实 self-delete/驱动启动的组合待 VM。 |
| C04 | 201 根通过共享 `reserve_for_install` 和专属实例对象测试，退出通知 0、目录未创建；原 `install_refuses_an_unresponsive_portable_client_and_invalid_targets` 和 CLI 路径测试保留。 | 真 GUI/CLI 提权安装和 COM/驱动阶段未运行。 |

## 6. S3-05：手选设备的真实 DNS/UDP 传输契约

核心路径 `drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/src/{device,session,socket,offline}.rs`，`npcap.rs` 已有 IP Helper `IfIndex` 无需改动。实际打开的 `Device` 保存稳定名称、MAC、IP/前缀和本代系统索引。`AdapterChoice::Selected` / `UniqueMac` 从实际 Device 派生 `TransportBinding { source, index }`；稳定 ID 仍由 Device 持有并贯穿 `device_current` 检查。`run_generation` 使 DNS、UDP、Info、EAP 和结束 Logoff 使用同代设备。索引不写入用户设置。GUI 自动/配置选择与独立 CLI `Configured` 保留原选卡语义；手选或唯一解析的遗留手选不得回退默认口。

`socket_bind` 正常本地端口仍从 36144 起、远端 61440；手选绑定实际 IPv4，调用 Windows `setsockopt(IPPROTO_IP, IP_UNICAST_IF)` 传入网络字节序接口索引并 `getsockopt` 读回，连接前后检查地址、接口和取消。只有 AddrInUse 推进端口扫描；路由不可达保持有限可取消等待，其他绑定/接口/连接错误结束本次尝试按既有恢复间隔重试，禁止悄悄 wildcard。不会设置全局 DNS 或路由。Windows 10022 原因仍未知。

核对缓存的 **trust-dns-resolver 0.23.2**：`name_server/connection_provider.rs::GenericConnector` 的 UDP `UdpClientStream::with_creator(config.socket_addr, None, …)` 会忽略 `NameServerConfig.bind_addr`；`trust-dns-proto` 使用随机高端口并仅把 AddrInUse 当端口冲突。因此除了填写 `bind_addr`，自定义 `RuntimeProvider` 在实际 UDP socket 创建回调中覆写 wildcard 的源 IPv4、保留随机端口、设置并读回接口选项；其他地址族或不匹配地址失败。TCP 工厂同样显式约束，当前 DNS 配置仍只创建原 UDP NameServer（不增加外部 DNS、TCP 服务器或新协议）。备用 DNS 使用同一个本代绑定；取消时销毁 resolver runtime，不跨代缓存解析结果。开始、解析完成、连接后以及定期检查/休眠重开时均核对同 GUID/MAC/IP/索引；不匹配令旧代退役，旧 EAP/UDP 资源回收后再开设备。

| 编号 | 测试（核心最终 `round3_` 4 匹配，另保留既有测试） | 实际证据边界 |
|---|---|---|
| D01 | `round3_loopback_transport_uses_selected_source` 实际生产共用 `socket_bind_at` socket 源 `.2` 到 `.1`，临时端口；地址不可用则明确拒绝，不回退。读取 actual local_addr，接口操作使用注入替身。 | 本机回环，不发送认证包；未用模拟索引改真实接口选项。 |
| D02 | `selected_guid_survives_duplicate_mac_and_device_reopen`、`round2_probe_keeps_selected_guid_with_duplicate_mac`：A/B 同 MAC，明确 B，实际模拟打开记录 B、重排、B 换址/索引、DNS/UDP 参数一致，Info 与 Logoff 属于 B，停后端点 0。 | 模拟 Packet 及传输后端，不是物理出口。 |
| D03 | `round3_interface_option_network_order_and_no_fallback` 注入 set/get 正确字节序、索引 0、set 错误及读回不符；`round3_selected_transport_rejects_reused_index_and_preserves_configured_policy` 同 IP MAC、不同 GUID/索引、复用旧索引、重开新索引；`round3_dns_provider_overrides_resolvers_wildcard_and_does_not_fallback` 验证生产 DNS socket 工厂覆写解析器 wildcard，失败或错误地址族不创建其他出口。 | 未设置真实物理索引；Windows 实际出站统计/相同地址双卡、TCP DNS fallback 真实线路均待授权。 |
| D04 | `selected_guid_survives_duplicate_mac_and_device_reopen`、`changed_device_address_retires_both_protocols_before_reopening`、`failure_invalidates_old_udp_even_after_next_success`、原取消及夜间等待用例。先健康再明确注入地址改变；首次检查时模拟设备尚有效。 | 单独索引变化的匹配/重开有离线断言；全部真实睡眠、迟到网络解析结果与实际索引复用组合未测。 |
| D05 | 回环的源/接口拒绝与读回不能通过；原 `DnsWait/NoRoute/BlockedOpen/PartialSpawn/Night` 故障及取消长测保持。代码分流端口占用和其余错误，不扫描生产端口。 | 生产端口碰撞扫描上限与各系统错误全部注入的独立矩阵未完成；10022 未定位。 |
| D06 | `selected_adapter_and_auto_selection_use_exact_identity`、`round3_selected_transport_rejects_reused_index_and_preserves_configured_policy`、控制器旧 GUID/唯一 MAC/自动策略测试；显式 IP 不属于设备时报错，独立 CLI configured 策略不强制索引。 | 非 Windows 交叉运行和真实多网卡/显式配置组合需独立环境。 |

## 7. S3-06：离线全量、长测、候选构建及证据

本轮所有最终结果按实际匹配数计数；不把同一测试的重复运行、72/15 等参数化子场景或子进程算作新增 Rust 测试。前两轮 R1–R7、T01–T07、N01–N05、驱动重试和身份测试全部保留。新增 `round3_actual_timer_and_session_wake_share_network_deadline` 用受控空枚举（仅 `cfg(test)`）实际调用 `on_timer` 和 `WM_APP_SESSION`，线程完成用同步状态确认，再六次 50 ms 唤醒，保持等待、只一次检查、0 会话、取消后没有自动重启。`round2_controller_probe_threads_wait_and_cancel` 的可控 60 秒 31 次上限及 1999/2000 ms 边界保持。没有真实托盘或设备枚举。

### 测试与构建命令

所有命令从 `drcom4scut-rs` 执行。下表省略公共前缀 `cargo +nightly-2026-09-06-x86_64-pc-windows-gnu`，`$t=x86_64-pc-windows-gnu`，`$core=../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/Cargo.toml`；Rust 命令均 `--offline --locked --target $t`。每条命令完整输出和单独退出码在 `$work` 的 `*exits.tsv`。早期验证锁定正在执行的同一测试 EXE 产生 Windows 链接/替换错误，保留错误日志并用独立新 target 重跑。各批成绩不合并。

| 命令 | 日志 | 通过 / 忽略；退出码 |
|---|---|---|
| `test … --manifest-path $core --features offline-tests --lib round3_ -- --test-threads=1 --nocapture` | `final-round3-core.log` | 4 / 0；0 |
| `test … --manifest-path $core` | `final-core-default.log` | 41 / 1；0 |
| `test … --manifest-path $core --no-default-features --lib` | `final-core-lib.log` | 41 / 1；0 |
| `test … --manifest-path $core --features offline-tests --lib` | `final-core-offline.log` | 45 / 1；0 |
| `test … --lib --features offline-tests round3_ -- --test-threads=1 --nocapture` | `delivery-round3-gui.log`（含最终 B01/B05 扩展；先前 `verified-round3-gui.log` 也为 15/0） | 15 / 0；0 |
| `test … --lib --bin drcom4scut-Setup --bin uninstall` | `delivery-gui-default.log`（独立最终测试 target；`verified-gui-default.log` 对照同结果） | GUI 215 / 3；Setup 6 / 1；卸载器 4 / 1；0 |
| `test … --features offline-tests --lib --bin drcom4scut-Setup --bin uninstall` | `delivery-gui-offline.log`（独立最终测试 target；`verified-gui-offline.log` 对照同结果） | GUI 216 / 3；Setup 6 / 1；卸载器 4 / 1；0 |
| `test … --release --lib` | `verified2-gui-release.log` | 215 / 3；0 |
| `test … --bin drcom4scut-Setup --bin uninstall render_compact_ -- --ignored --test-threads=1` | `verified-offscreen.log` | 各 1 / 0；0；170 PNG（`offscreen-verified/`） |

最大覆盖口径（offline-tests 核心 45、GUI 216、Setup 6、卸载器 4）：**271 通过，6 忽略，0 失败**，比第二轮 252 新增 19 个 Rust 用例。最终 B01/B05 扩展单独重跑及 `delivery-round3-gui.log` 均通过；使用全新 `test-delivery-target` 依次执行最终 round3、默认 GUI/维护、offline GUI/维护，三条全部退出 0（`delivery-debug-exits.tsv`）。此前 `verified-debug-exits.tsv` 全量也是 0。核心源码在最后一批 GUI 回归与事务修改期间未改动，`final-debug-exits.tsv` 的核心四项均为 0。`expanded-B01.log`、`expanded-B04-B05.log` 第一次因同一个正在执行的 Windows 测试 EXE 被占用而链接失败，退出 101；没有记作安全断言失败或成功，等原任务完成后重跑通过。`verified-examples-build.log` 同理首次发生运行中的 `session_smoke.exe` 文件访问拒绝，随后新 `release-verified-target` 成功构建、复跑长测及 release lib。`verified2-source-verifier.log` 初次为未创建 scratch 父目录而退出 1，创建本轮独立空目录后重跑 `verified2-source-verifier-retry.log` 退出 0，225 个历史 Git blob、5 个负例全部通过。没有改变校验标准。

本地 workflow `.github/workflows/tidelink-windows.yml` 已解析并检查准确入口（`workflow-and-path-budget.log`），覆盖现有 lib、offline-tests、默认 release、Setup/卸载测试目标；新增测试全部在现有 lib 模块内，无新独立目标，无需改变 workflow，远端未实跑。

### 长测及发行校验

`final-session-100.log`、`final-session-faults.log` 已得到本轮阶段性 100 + 13、4 轮各 1 + 13、端点归零，分别退出 0；该阶段正常停止 P50/P95/max=61/71/122 ms。`ManagerPanic / WorkerPanic` 是预设故障。再次用独立 `release-verified-target` 构建最终产品源码（后续仅扩充 `cfg(test)` B01/B05 子场景），执行：

```powershell
cargo $tc build --offline --locked --release --target $t --features offline-tests --example session_smoke --example icon_asset
& "$work\release-verified-target\$t\release\examples\session_smoke.exe" --cycles 100 --out "$work\session-verified2"
& "$work\release-verified-target\$t\release\examples\session_smoke.exe" --cycles 1 --rounds 4 --out "$work\faults-verified2"
```

`verified2-session-100.log`、`verified2-session-faults.log` 及独立解析 `verified2-session-metrics.txt`（逐条计数并检查每个场景结束端点为 0）记录：

| 项目 | 最终观测 |
|---|---|
| 100 正常 + 13 故障/恢复 | 113 条场景、全部结束端点 0；100 正常合计 210.707 秒，停止 P50/P95/最大 **62/75/424 ms**；正常 ready/fallback 唤醒中位数 9/2。 |
| 100 轮资源 | 第 0/9/39/79/99 正常轮私有提交 978,944 / 1,110,016 / 1,110,016 / 1,269,760 / 1,290,240 字节，句柄均 79，后段 1 线程。第 99 轮宿主累积 CPU 约 14.234 s，包括采样和并行构建时负载，非性能对比。最后第 112 场景为 1 线程、80 句柄、1,331,200 字节私有提交。 |
| 四轮重复故障 | 每轮 1 正常 + 13 故障/恢复，共 56 条，所有结束端点为 0；P50/P95/最大分别 62/62/62、62/62/63、62/62/62、63/63/77 ms。 |
| 四轮资源 | 日志不可写前后 79→80、80→80、80→80、80→80 个句柄，未在后续轮次持续增加；四轮末私有提交 1,052,672 / 1,011,712 / 1,069,056 / 1,089,536 字节，线程 4/1/1/1，句柄均 80。 |
| 故意阻塞打开 | 100 轮故障集释放前等待约 3020 ms，四轮分别 3021/3020/3031/3010 ms；未释放时没有假报退出，释放后全部端点回收。正常受控停止在目标 3 秒内，不能据此承诺真实驱动永久阻塞时可停止。 |

这些是本机关联模拟认证和资源采样，未把首轮句柄 +1 解释为泄漏或已证明无泄漏。`verified2-release-test-exits.tsv` 的最终例程构建、100 会话、4 轮故障、`icon_asset --probe-resource`、`ui_preview` 构建、release lib、`scripts/test-resolve-preview.ps1` 均退出 0。`verified2-icon-probe.log`、`verified2-preview-path.log` 记录资源及路径检查；`verified2-source-verifier-retry.log` 退出 0，历史源码验证器只用 0.4.1 HEAD 验证 Git blob 和 5 个反例，不是本轮源码 ZIP。

发行复验从最终工作区、默认特性构建，执行（均退出 0，`delivery-package-exits.tsv`）：

```powershell
powershell.exe -NoProfile -File .\publish-setup.ps1 -BuildDirectory "$work\prod-target" -PayloadDirectory "$work\payload-delivery" -ReleaseDirectory "$work\release-delivery"
powershell.exe -NoProfile -File .\publish-portable.ps1 -ReleaseDirectory "$work\release-delivery"
python .\scripts\verify-native-release.py "$work\release-delivery" "$work\payload-delivery"
python .\scripts\test-verify-native-release.py "$work\release-delivery" "$work\payload-delivery" "$work\negative-delivery"
python -O .\scripts\test-verify-native-release.py "$work\release-delivery" "$work\payload-delivery" "$work\negative-delivery"
```

`delivery-package-verify.log` 三份 PE 均 amd64、0.4.2.0、TideLink、PerMonitorV2，GUI requireAdministrator、Setup/卸载器 asInvoker；10 档批准图标、嵌入载荷、导入、许可、字体、ZIP/哈希检查均通过，无独立认证核心。`delivery-package-negative.log` 和 `delivery-package-negative-O.log` 各拒绝 12 项反例：stale-setup、unexpected-pe、checksum、portable-core、driver-import、mixed-version、missing-zip、duplicate-entry、stale-readme、manifest-brand、version-brand、setup-icon。`delivery-sentinels-and-hashes.log` 独立重算六文件 SHA-256、长度，逐字节核对 GUI 分发、安装负载和便携 ZIP 的唯一 EXE 入口相等；三份 PE 各检查 12 个 review-only/测试注入及合成凭据 ASCII/UTF-16LE 哨兵均不存在。生产源码亦没有 `review_only_`/`REVIEW_ENUMS`。没有运行任何正式 EXE。

## 8. 第三轮独有差异及候选文件

仅从接手工作区逐字节比较，`round3-changes.csv`、`round3.diff`（不含本报告）是第三轮独有证据。14 个原存在文件修改；本报告为唯一新工作区文件。没有删除前两轮文件或资源。各文件前后字节数及 SHA-256 在 CSV 中；`before.csv` SHA-256 `74865c980493e6644ba4f7e774ef7da378105543f1dc476105f917c94757b28c`，`round3.diff` SHA-256 `0386203856700c648c6d319f1a7e0cd0b99c98bea0fb4299699c64cacc168dda`，`round3-changes.csv` SHA-256 `93d6c770a346b97755a15d048619d3c364f7d38015c7f60880112172cad53159`。变化文件如下：

- `drcom4scut-rs/src/install/{transaction,flow,acl,validate,registry,shortcuts}.rs`、`src/bin/setup.rs`：恢复与归属、冻结前态、真实路径 API、入口检查、驱动缓存长度。
- `drcom4scut-rs/src/ui/compact/controller.rs`：仅测试枚举注入和定时/通知集成证据。
- 核心 `src/{device,session,socket,offline}.rs`：本代设备传输及离线后端和测试；`PATCHES.md` 记录第三轮增量；GUI `README.md` 更新路径、恢复和手选策略说明。

最终候选来自独立 `prod-target` 默认特性构建；先前临时 `release/`、`release-verified/` 等目录保留为本轮过程证据。只认以下 `release-delivery/`、`payload-delivery/` 为本轮交付（`artifacts-delivery.csv`、`delivery-sentinels-and-hashes.log`）：

| 文件（绝对路径） | 字节 | SHA-256 |
|---|---:|---|
| [TideLink-0.4.2.exe](C:/Users/huzhe/AppData/Local/Temp/tl3-3fc66670/release-delivery/TideLink-0.4.2.exe) | 3,789,312 | `6304170b303d395f2d81fb4bececa19788e0584ea7f7def72b4d794e689d7786` |
| [TideLink-Setup-0.4.2.exe](C:/Users/huzhe/AppData/Local/Temp/tl3-3fc66670/release-delivery/setup/TideLink-Setup-0.4.2.exe) | 8,888,832 | `e20e776b0f804520287fc2096208ac8d34267590920a6350f7692eccbe81980e` |
| [TideLink-Portable-0.4.2-win-x64.zip](C:/Users/huzhe/AppData/Local/Temp/tl3-3fc66670/release-delivery/TideLink-Portable-0.4.2-win-x64.zip) | 1,887,189 | `f14c50dfd402996021b5436c0f367bcfba91b9f07a134a85f3901b2783bc4ec9` |
| [SHA256SUMS-native-0.4.2.txt](C:/Users/huzhe/AppData/Local/Temp/tl3-3fc66670/release-delivery/SHA256SUMS-native-0.4.2.txt) | 284 | `668f0eb7adfe1ddbf150ed41203042d40022646a0109d5daf74905b7a9b2c1ee` |
| [payload-drcom4scutGUI.exe](C:/Users/huzhe/AppData/Local/Temp/tl3-3fc66670/payload-delivery/drcom4scutGUI.exe) | 3,789,312 | `6304170b303d395f2d81fb4bececa19788e0584ea7f7def72b4d794e689d7786` |
| [payload-uninstall.exe](C:/Users/huzhe/AppData/Local/Temp/tl3-3fc66670/payload-delivery/uninstall.exe) | 2,366,464 | `fd7a73f20acd85bd01e19557c8c6e88cfcff2ab0530d2fabf6f0b49827ca981a` |

## 9. S3-07：仍需授权的发布验收与回退

**未授权、未实测，仍然阻塞发布。**

| 必需发布验收 | 现状及应验证事项 |
|---|---|
| 干净 Windows x64 / 默认长路径策略 / 管理员和普通用户 | 未实测。隔离 VM 新装、0.3.x v1、0.4.0/0.4.1 v2、同版、路径边界、真实 ACL/所有者、升级目标与备份冲突、HKLM/快捷方式、跨账户、合成 DPAPI 旧设置、登录自启及卸载重试。 |
| 快照 VM 故障恢复 | 未实测。进程退出、真实文件锁/权限、两份持久记录发布间隙、实际换出对象、回滚再中断、部分登记、清理及硬断电分别留证；不能把 VM 快照还原当产品恢复。新格式在无法判定的持久记录分歧或陌生文件、失去必要副本时刻意停止，需人工核验。 |
| 驱动、UAC、交互桌面 | 未实测。干净无驱动首次便携、只重试驱动、UAC、官方向导取消/重启、实际缓存路径；独立桌面 100 次窗口收放、各 DPI/主题、Explorer 重建、持续断网 60 秒后恢复、任务/Run。离屏图标和渲染与真实交互分开。 |
| 双网卡隔离网络 | 未实测。默认路由 A、手选 B、同/异 IP 同 MAC、VPN、拔插、索引复用、DHCP、睡眠/唤醒；分别验证 EAP、DNS 请求与 UDP 真正物理接口及最终下线，不能以模拟或回环代替。 |
| 校园网和正式发布 | 未实测 / 无授权。EAP Success 与完整 UDP 心跳、夜间等待、手工断连重连和长时间真实运行；Windows 10022 原因仍未定位。无远端 CI、无签名、无最终可信源码 ZIP，不发布。 |

回退：源码只依据 `$work/before/` 原字节和 `round3-changes.csv`，不得退回 0.4.1 HEAD。S3-01/02/03 的格式、持久证据、写入、恢复、清理和预检调用链必须成组回退；先确认没有遗留 format=3 活动事务（旧安装器不理解它）。S3-04 与最终目录命名、ACL 路径和旧身份读取联动；S3-05 的 Device、session、socket、离线后端成组回退。任何产品现场恢复以可信前态和副本或获准 VM 快照为准，不建议手删事务、清空数据或直接用旧安装器覆盖。

结论：本轮五个原始问题已实施修复并取得相应离线证据。S3-01 的原有效旧日志反例不再静默混装或丢失唯一副本；S3-02 的同名陌生备份和目录不再由失败的创建意图获得删除权；S3-03 冻结原状及实际移出/逆向对象验证阻止复审中的外部改写丢失；S3-04 原接受但失败的长路径样本通过文件流程；S3-05 实际回环源地址和注入接口/DNS 约束通过。恢复不明时保留现场是预期受阻，不代表完全恢复：旧日志不充分、未知对象、受保护材料损坏、多个独立证据同时回退或真实管理员操作边界仍需审查。S3-06 本地套件、100 会话、重复故障、候选构建和发行验伪有通过证据，表中未覆盖的特定子矩阵（尤其实际端口冲突组合、断电和物理出口）仍不能写成通过；S3-07 全部真实环境项目未获授权、未实测。**仍为发布阻塞的本地 0.4.2 候选，禁止正式发布。**

工作区最终比较：`source-boundary-final.log` 核验 265 个原始路径（14 个按第三轮 CSV 改动、其余 SHA 相符），本报告是唯一新增文件，HEAD 仍为原 0.4.1 提交、索引无改动；`git -c core.whitespace=cr-at-eol diff --check` 退出 0。全部候选原件、过程日志和隔离夹具保留在本轮证据根，第一、二轮候选 12/12 哈希相符。
