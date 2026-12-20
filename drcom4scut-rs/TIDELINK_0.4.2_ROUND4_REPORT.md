# TideLink 0.4.2 Windows x64 第四轮修复报告

**第四轮本地候选，待独立复审及授权实机验收，禁止正式发布**

2026-12-20，Windows 10.0.26300，x86_64-pc-windows-gnu。以下结论限本机隔离试验。S4-01 至 S4-07 完成本地验证，S4-08 未获授权，未执行。真实套接字只查询并确认软件回环，在两个明确回环地址使用 UDP 临时端口，无应用层发包。没有操作现用客户端、真实账户或凭据、物理网卡、实际安装目录、产品系统入口、驱动、系统网络设置。没有启动正式 GUI、安装器、卸载器或交互预览，未远端执行、提交、签名、打标签或发布。

## 1. 证据位置与接手边界

- 证据根 W 为 `C:\Users\huzhe\AppData\Local\Temp\tl4-be5e276e`。下文无盘符的日志、清单和试验目录相对于 W。原始输出为 `<任务名>.log`，长测另存同名 `.err`。[完整命令与退出码](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/exits.tsv) 每行依次记录任务名、实际进程返回码、本地开始时间、耗时秒、工作目录、target、完整命令。初始现场另存 `initial-0.log` 至 `initial-14.log`。目录位于 Temp，系统清理会使外部证据和候选失效。
- 仓库 `C:\Users\huzhe\Desktop\Internet`，G 为 `drcom4scut-rs`，I 为 `G/src/install`，C 为 `drcom4scut_0.3.1/vendor/drcom4scut-0.3.2`。参照本机 `handoff.md`、第四轮任务书 11 章、第三轮报告第 2–9 节及第三轮任务书 A01–D06，实际依赖 C。`main` 的 HEAD 为 `63b76f06e7c3a947d0b97e4e324148cca57883d9`，接手时 69 个已跟踪文件有修改，另有未跟踪文件，暂存区空。原样保留用户工作树、旧记录、资源和构建目录。`handoff.md` 仍由 `.git/info/exclude` 第 9 行本地排除。
- 初始 0–7 顺次为 `git status -sb`、`git rev-parse HEAD`、`git log -4 --oneline`、`git diff --stat`、`git diff --cached --stat`、`git ls-files --others --exclude-standard`、`git check-ignore -v handoff.md`、`git status --ignored --short`。8–14 为 rustc 详细版本、windres、ar、objdump、Python、cargo、Pillow 版本。15 条均退出 0。使用 `+nightly-2026-09-06-x86_64-pc-windows-gnu`，rustc 1.100.0-nightly f248f4038，cargo 1.100.0-nightly 3c0b53475，GNU Binutils 2.45，Python 3.12.10，Pillow 12.3.0。
- 本地 C 盘 NTFS，接手可用 9,475,645,440 字节，起初预算约 5 GiB。`isolation.log` 记录分批空间、软件回环索引和类型，打包前可用 6,052,806,656 字节，交付核验后可用 10,258,141,184 字节，最终重读见 `source-final.log`。在所有测试进程结束后，`retire-builds.ps1` 对本轮 base-target、probe-target、test-target 逐文件独占读，保存 21,468 项哈希 `retired-targets.csv` 并检查进程占用，仅释放这三个可再生成的构建目录。保留原始证据、复现树、最终宿主、生产构建和候选。`run.py` 的 `init` 对每批设置 W 下的 TEMP、TMP、LOCALAPPDATA 及单独 CARGO_TARGET_DIR，清查继承的故障变量，Cargo 离线且 debug 信息为 0。不同测试可执行文件和隔离目录有并行负载，长测包含该负载影响。没有用重定向 LOCALAPPDATA 代替系统入口隔离。产品注册及链接行为用合成文件替身，正式权限检查保留。
- 接手先对 `git ls-files -co --exclude-standard -z` 加 `handoff.md` 核实文件和祖先的重解析属性、忽略项与缺失项，保留 `before/` 的 267 个原始文件共 22,491,949 字节，无缺失。第三轮 Sol 根 `C:\Users\huzhe\AppData\Local\Temp\tl3-3fc66670` 的 265+14 项修改+1 项新增按路径覆盖还原后，仅 handoff 和新增第四轮任务书有预期差异。第三轮报告 SHA-256 为 `13e917b3ff935dedb8d3adbcf5ad405694be6cc0b56ef889ed01cc234f34d3fd`。`source-gate.log`、`source-final.log` 为独立重读。
- 复审根 `C:\Users\huzhe\AppData\Local\Temp\tlr3.BVPUZa` 的 `SHA256-reviewed.txt` 36/36、`input-SHA256.txt` 3/3 通过。清单自身 SHA-256 分别为 `7e54e830e5dc55d24df28250f95e9c8923da7bc05f5b044b46f3dac64e4d3bb5`、`e6205ba2e0241467f940b6bf7e6eaf33ce4a49e91afd59d8107d4e768813764f`。核读 README、review-only.diff、install-review、winsock、winsock-control-retry、winsock-restored、metrics.py/log 及 committed-replay 各组原件。历史绝对路径和 ID 只作比对。
- 独立试验复制 `before`，检查无 .git、无链接且 `git rev-parse --show-toplevel` 无法定位工作树。先跑未注入的 `plain`，`base-core` 45/1、`base-app` 216/3、6/1、4/1，合计 271 通过、6 忽略、0 失败。斜线为通过数/忽略数。之后仅在 `probe` 复核三个输入及补丁 SHA-256 `f49e3927232e8deeda511d22db290261a3ed887ad8b067a93afda7b2fbb3f7be`，执行 `git apply --check --ignore-space-change` 和 `git apply --ignore-space-change`，退出均为 0。探针使用独立 `probe-target`，未进入工作区、正式红测或发行构建。

## 2. 修复前和实施中证据

|项目|第三轮原样加探针的实际结果|正式红测与对照|
|---|---|---|
|S4-01|`probe-core.log` 的 `review_only_real_loopback_option` 匹配 1 失败 1，101。两地址原生设置与本地连接成功，旧 helper 报 AddrNotAvailable、DNS Err、会话 None。原归档只改比较的重试中真实通过而旧替身失败，复原后相反。早期 control 参数错误和 extra 记录均不计。|`red-core.log` 的 `round4_windows_unicast_loopback_factories` 两地址共 6 个生产路径失败，`round4_asymmetric_index_and_errors` 拒绝正确的原生值。|
|S4-02|`review_only_checkpoint_pair` 的最新组清理正常，单旧原件及双旧字节被拒，唯独双早期原对象使 0.4.2 降至 0.4.1、GUI 变旧而入口仍新，回调 0、pending 消失。|`round4_committed_replay` 在命中 89 后重现降级，正式测试还分开覆盖旧主日志和旧 checkpoint。|
|S4-03|`review_only_cleanup_must_keep_recovery` 中两终态在清理改名后均可移走卸载器，旧备份消失却返回成功。校验前移走则保留备份。|`round4_cleanup_protects_uninstaller` 发现两组错误成功。`review_only_long_root_restart` 与正式 `round4_long_cleanup_restart` 两个 90 正对照均先绿。|
|S4-04|`review_only_prepare_foreign_collision` 中两种 next 独占创建均报 Windows 80，下一次恢复却删掉陌生对象。|`round4_preparation_collision` 两项 15 字节外来物均从有 ID 变为 None。|
|S4-05|`review_only_check_before_system_writes` 删除 entries、old 或 swap 卸载器后各写 1 次，缺 plan 对照写 0。|`round4_entry_materials` 证实三次错误授权，保留完整正对照及缺 plan 反对照。|
|S4-06|旧统计混入两种日志故障和最后恢复，且原始行与汇总曾分别取时。|`red-core.log` 的 `round4_normal_excludes_fault_and_recovery` 得到 [0,4,900,901,902]，独立期望 [0,4]。|

`probe-app.log` 匹配 5 项，1 通过 4 失败，退出 101。仅加正式测试、故障点与等价提取原采样判断后保存 `red.diff`、`red-changes.csv`、`red-new-files.csv`。`red-core` 0 通过 3 失败，`red-app` 1 通过 4 失败，均退出 101。失败来自目标断言。`warm-core` 和 `warm-app` 仅编译。A 组 `A-socket` 7、`A-generation` 1 通过，随后先落盘 [统一设计记录](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/transaction-design.md)，再改安装实现。

实施中还记录了以下失败。均保留原输出，不作为交付成绩。

- `B-initial` 最外层 1 通过 10 失败，目录只共享读会阻止自身对子项改名，Windows 32。目录改为共享读写并禁止删除，文件仅共享读。`B-share` 10 通过 1 失败，测试持有保护句柄越过写入窗口，调整为与正式路径一致的释放位置。`B-compile`、`B-cases` 11、`B-flow` 3、`B-legacy` 6/1 后续通过。
- `round4-extended` 15 通过 1 失败，`final-app-default` 230 通过 1 失败 3 忽略。活动区陌生 next 导致先创建的 entries 无法登记，`save_entries` 先检查树再建快照。`P04-retry`、`final-round4-app` 1、16 通过。
- 追加 `endtest` 的 `round4_consumed_entry_restart` 后，`red-consumed` 在子进程 98 后由入口读取空值导致 1 失败，101。`recovery_entries` 改为仅在格式 4 清理终态、外部快照已消费、摘要相符时读取内嵌副本，活动区缺失仍拒绝。`green-consumed` 1 通过。此前运行的 `delivery-app-default`、`final-app-release`、`final-round3-app` 和 `session-100`、`faults-4` 均作为中间记录。最终轮次见第 6 节。

## 3. 安装事务统一设计及实际顺序

`I/transaction.rs` 的 `begin_frozen/persist/load_pending/save_entries/start_entries/complete_entries/finish/rollback/cleanup` 配合 `I/transaction/lifecycle.rs`、`I/flow.rs` 的 `install_files_frozen/verify_disk_entries/recover_uncommitted/cleanup_committed/install_package` 实现同一条决策路径。格式 4 只用于恢复。产品仍写 stateVersion=2，保留 v1 读取、原产品名与内部 ID、安装 ID、SID、原配置和 DPAPI 约定。固定次序为 drcom4scutGUI.exe、uninstall.exe、licenses/NOTICE.txt、licenses/GPL-3.0.txt、licenses/lucide-LICENSE、install-state.json。身份最后替换。

|可从磁盘验证的阶段|必须成立的事实及可消费对象|允许的动作|
|---|---|---|
|preparing|空私有目录，或独占成功的首对日志。`prepare_members` 对整树、目录和父级、白名单、重解析点、归属、对象 ID、ACL 和内容先整体核验。首份完整记录绑定两个 ID，可识别另一份尚空的 checkpoint.next。|严格空准备或可信准备可由 `discard_preparation` 按句柄清理。第二次创建失败仅撤销本次已证实的第一份空对象。首份尚未写完、陌生半写、异物或锁冲突原地保留，禁止改名后盲删。|
|active，尚未应用|主记录和 checkpoint 内容与 ID 一致。冻结根、许可目录、安装身份、原文件、必要 DACL、六项清单、系统入口原值和计划。确认自己的 new、entries、plan，拒绝未知临时名。|尚无入口写权限。可证实未触动正式文件的按原态回收，未证实即停。|
|ready.seal|`phase.next` 独占创建，写入格式、事务、规范目标、根和暂存 ID、自身 ID、计划摘要与入口摘要，`sync_all` 后同卷无覆盖写穿透发布并读回。每项先有 old 独立副本和持久化记录，再将实际原件移至 swap，移入已确认的 new。|应用途中须能解释所有对象，并确认实际入口是原态，才准逆向恢复。禁止写入口。|
|intent.seal|`protect_entry_material` 取得根、许可目录、六项、暂存目录、计划、entries、升级各项 old 和 swap 的保护。先完整核验，ready 改名为 intent，更新双进度，再固定进度及阶段对象、验证盘上快照与实际原态。新装不得有不明旧件。|这一阶段才准首次写入，保护跨越回调。原态无须补偿，已知部分或完整新态只恢复变更处，核实原入口后才标记已恢复、逆序保留 undo 并还原文件。陌生或不可读值停止。|
|committed.seal|入口步骤完成并核实新入口、完整六项与恢复材料。`finish` 保留快照，置 `commit_uncertain=true`，同一对象由 intent 无覆盖改名到 committed。**这一次改名是唯一提交点**。再回写 checkpoint 和主日志，读回核对才清除 uncertain。|`committed()` 要求已提交且非不确定。上层遇已提交或不确定均停止补偿，下次从盘联合判定。提交后进度冲突保持受阻，新终态确证后仅向前清理。已核实归属的 v1 旧核心仅提交后清理。|
|rolled.seal|入口及旧文件恢复并核验后由 ready/intent 迁移，在文件应用前也可直接建立回滚终态。新装须核实正式目标不存在。|只核验旧态并清理，禁止重做入口补偿。|
|cleaning-committed / cleaning-rolled-back|先由 `protect_targets` 取得全套保护，再核实和改名，保持至最终证据被消费。目录共享读写、不共享删除，文件仅共享读。顺序为 new、old、swap、undo、阶段对象、入口副本、计划、主日志、checkpoint。清理分支只允许已消费项缺失，其他对象按 ID 与适用摘要核验并同句柄删除。|重新加载须重新获取保护。终态进度留有完整入口字节，已消费 entries 也重核实际入口。最后记录已消费时只认严格空残留，已提交空残留重新核对登记、身份和载荷。新装回滚不放占位，反复枚举，原空根保留，仅删除有本次创建证据的空目录。|
|不一致或不可验证|包括多个事务、阶段互斥、旧日志回放、摘要/ACL/路径/ID 不符、进度不同步、必要材料缺失及外部入口变化。|返回受阻并保留现场。未决事务阻止再次安装越过恢复、驱动重试与卸载。|

每次进度更新独占创建两份 next、写入并同步，先 checkpoint 后 journal，替换前检查旧记录。阶段对象内容固定，路径给出阶段，不能用两个相等的旧进度授权。`verify_phase`、`verify_staging_tree`、`verify_recovery`、`verify_applied` 分别核对阶段、目录、可恢复性和完整终态。发布中断可能保留须人工核查的冲突。保护在终态清理完成后释放，新装空根删除前释放冲突句柄。不存在的对象无法用文件句柄锁住，依赖受信父目录和连续枚举。未声称对保护释放后的修改、全盘和外部入口一致回退、管理员伪造整套证据、注册表与文件跨系统原子性、设备缓存或硬断电提供保证。

**入口与兼容。** `I/flow.rs` 的 `EntrySnapshot::{capture,freeze,validate_recovery,observe,apply_links,restore}`、`I/registry.rs` 的 `planned/validate_plan/check_transition/write_planned` 冻结注册项存在性、13 个固定字段类型与原始字节、日期和估算大小。Publisher 及非受管值保留。`I/shortcuts.rs::planned_bytes` 通过 IPersistStream 的内存流生成一次预期链接字节，实际写同一份，检查用户、允许路径、目标、旧值、预期字节和创建/移除意图。跨账号或不认识的同目标改写均保留。首次核验、写前重核、写后和提交前复查，恢复从盘再次判断。未运行真实 Shell、HKLM 或跨账户场景。

|恢复格式|可证明的行为和边界|
|---|---|
|0 / 2|保留历史空记录和严格空残留、可证明的完整旧记录、新装部分清单和原本应缺失的目标。未记录备份、未知半写、缺旧摘要的歧义升级予以保留。旧格式真实系统入口证据不足时不推定成功。|
|3|按旧计划、目录、ID、实际入口和终态读证。无新链接字节时仅在原链接未变或可证明移除等情形前进。完整应用的同版本歧义和原进度与新入口冲突均保留，不能补造阶段对象。|
|4|当前读写格式。进度、独立阶段、现场、入口共同符合才授权。活动记录不可借用终态内嵌副本。未知格式或多 pending 均拒绝。|

**原测试对应。** 第三轮 WinSock 假 get 曾复用发送方向的网络序，改为独立给出原生值，发送端另断言字节。原 `round2_restart_matrix_preparation_and_cleanup` 中由外部拼出的 `prepare-partial` 与未知半写不可区分，改为保留并在测试撤掉注入后复试，真实创建过程分阶段另测。旧临时名同样缺归属即停。`round2_target_changed_after_entries_never_commits` 的有效改写移至回调保护刚释放的 `entries-applied`，继续要求真实改写保留且不提交。保护窗口内另用删除、替换和写入的实际错误码以及前后对象比对验证拒绝，无干预路径也必须成功。

## 4. 29 组专项验收逐组索引

下列编号均为本地通过。每个 Rust 名称在对应二进制匹配 1 项，表内列出主测和交叉对照，同一名称在其他行复用不累计。核心第 4/3 轮详见 [核心第四轮](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/final-round4-core.log)、[核心第三轮](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/final-round3-core.log)、`final-core-offline.log`，应用详见 [应用第四轮](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/delivery-round4-app.log)、[应用第三轮](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/delivery-round3-app.log)、`final-app-offline.log`。应用第四轮以 `install::transaction::tests::round4::` 或 `install::flow::tests::round4::` 为前缀。`aux_r4_` 只在 `delivery-compat` 隔离副本补强证据，对照见 `delivery-compatibility.log`。应用第四轮 17 个父测试确认 49 次精确子进程退出，89×5、90×2、92×19、93×2、94×9、95×1、96×8、97×1、98×2。子入口核对绝对临时根、直接子目录、随机 ID、重解析链、规范父路径和一次性邀请，父进程复读磁盘。

### S4-01 · 手选网络

`C/src/socket.rs` 的 `configure_interface/checked_interface_option/interface_readback` 在 Windows 边界发送 `index.to_be()`，get 长度必须为 4，以原生 u32 严格等于非零逻辑索引才接受。旧 `from_be` 会把实测 1 误变成 16777216。`dns_udp_socket`、`prepare_tcp` 和 `socket_bind_at` 保持指定源与接口，失败不回退。`C/src/offline.rs` 提供代次和迟到解析替身。未改算法、协议、上线端口或重连时序。

|组|实际匹配入口|观察|
|---|---|---|
|W01|`socket::round4_windows_unicast_loopback_factories` 1|GetBestInterface 只查 127.0.0.1，LUID 类型 24，索引 1。两地址全程 set `00 00 00 01`、get `01 00 00 00`、len=4。127.0.0.1 的原生对照及本地 connect、helper、DNS UDP、会话 UDP 端口依次 57568/57569/57570/57571，127.0.0.2 为 57572/57573/57574/57575。逐个独立读回和校验源。|
|W02|`round4_asymmetric_index_and_errors`、`round3_interface_option_network_order_and_no_fallback` 各 1|0x12345678 发送字节 12 34 56 78，原生值通过。0、相反字节序、其他索引、长度 -1/0/3/5/8 拒绝。set 10013 不 get，get 10022 原样传递。|
|W03|`round4_dns_transport_contract`、`round3_dns_provider_overrides_resolvers_wildcard_and_does_not_fallback`、`round3_loopback_transport_uses_selected_source` 各 1|wildcard 改写到指定源并保留端口，显式冲突、IPv6、选项失败拒绝。两个候选目的地的 TCP 设置和绑定仅注入回调，拒绝时不向下调用。连接后地址和选项见 W01，取消见 W04/W05。无真实 TCP 或 DNS 请求。|
|W04|`round4_late_resolution_during_adapter_reopen`、`selected_guid_survives_duplicate_mac_and_device_reopen`、`round3_selected_transport_rejects_reused_index_and_preserves_configured_policy`、`changed_device_address_retires_both_protocols_before_reopening` 各 1|模拟 VPN 优先、重复 MAC/IP、GUID 固定，旧解析迟到且索引复用，DNS 7→9、UDP 仅 9，Info 源 .2，重开两次和 Logoff 均对应所选设备，停止后端点 0。换址、设备丢失和休眠重开按代次模拟，保留 Configured、UniqueMac、CLI 策略。|
|W05|`round4_port_and_route_limits` 1|虚拟占用和末端成功均尝试 36144–37144 共 1001 次。10051/10065 在原端口各 4 次，等待 500/1000/1500 ms。不可用、选项拒绝、旧绑定各 1 次，取消在等待中 1 次、预取消 0 次。未扫描真实端口，不能据此定位历史 10022。|

### S4-02 · 阶段、提交与恢复

|组|实际匹配入口|观察|
|---|---|---|
|J01|`round4_committed_replay` 1|同卷硬链接保留原 ID，五棵树各确认提交后退出 89。最新组清理，单旧主、单旧 checkpoint、双旧字节、双旧原对象均两次拒绝，保持 0.4.2、六项 ID/内容、新入口和个人哨兵，回调 0，有冲突的 pending 仍在。|
|J02|`round4_decision_identity_and_replay` 1|应用前、末项完成、入口意图、入口完成各 4 种回放共 16 组。提交后再查凭据缺失、同内容异 ID、截断、事务 ID 错和互斥终态共 5 组。每次两次拒绝，放回原件后清理成功。|
|J03|`round4_stateful_entries` 1|共享安装流，意图、创建、删除、部分字段、写完、补偿后再中断、第三方链接、字段类型修改、即时失败 9 路。第三方两组各保留 14 个既有动作，重复检查不新增动作。|
|J04|`round4_publication_interruptions` 1|独占建立、部分写、同步、ready 刚发布、最终标记前、提交改名后、两进度之间、确认后和 old 清完各退出 94。前四组保持旧态受阻，提交前可回滚，改名后及双进度之间保留新版受阻，确认后只向前。清理再退出 95 后可继续。|
|J05|`round4_fresh_identical_and_v1_materials`、`round4_new_root_absence`、`v1_upgrade_commits_v2_and_removes_only_verified_old_core`、`aux_r4_identical_registration_no_links` 各 1|新根、原空根、v1、0.4.1 v2、同版同内容均有正对照。无链接且登记前后完全相同的同版修复先失败 1 次，再成功 2 次，补偿 0，原 ID/SID 保留。旧核心仅核实并提交后清理。|
|J06|`original_format3_samples` 1、`aux_r4_actual_r3_tree`、`aux_r4_unknown_format_multiple_pending` 各 1，另有 `round2_legacy_empty_preparation_and_unknown_tree`、`round3_legacy_fresh_partial_with_manifest_has_known_absent_prestate`、`round3_legacy_partial_records_recover_or_block_unexplained_backups` 各 1|`legacy` 用接手原实现加生成测试实际落盘 4 棵格式 3 树，见 `delivery-legacy-generate.log`。双旧对象 + 新入口两次阻止，正常提交保留新版，活动和回滚均核实旧版。格式 0/2 的完整、空、部分及清理残留走兼容分支。格式 1234 和多 pending 受阻。|

独立 `readback-replay.log` 核验全部 20 份早期及终态记录，包含每个证据目录、事务 ID、对象 ID 和摘要的定位见 `delivery-round4-app.log`。例如双原件组 `extra/tmp/tidelink-tx-d3af4e6c-1ce3-4c03-a785-c98026125b4d`，事务 `5a773386-22a9-49b8-938e-7dd234f7b951`。主记录/检查点索引早期为 9570149210357533 / 9851624187068196，终态为 7318349396672565 / 7881299350093878。各对字节从 10968 字节 `69286c2a85a065ef745963d1cff11bdea5ebc33f57edb53e24397344f90285fb` 变为 11095 字节 `8c5f66306c95f1fd7d5924a65970b7ee487496c3ab9e3b3c6f396ecbcd44bd11`。两份原始进度回位后检查 NTFS 文件索引，独立 committed.seal 仍与原 ID 相符。此为人为回放，不能当作突然掉电或生产 ACL 越权实证。

### S4-03 · 终态保护

|组|实际匹配入口|观察|
|---|---|---|
|K01|`round4_cleanup_protects_uninstaller` 1|提交/回滚各自正常、校验前、改名后 3 路。前置移除成功时错误 2，pending 与备份均在。改名后删除报共享冲突 32，原对象不变，正常和保护生效组均完成。|
|K02|`round4_terminal_handles_and_retry` 1|两终态 × 改名后、删除 old 后、最后证据前 × 六项，共 36 组。写/删/同内容换件 108 次分别报 32/32/5，原 ID 与内容不变。根及 licenses 改名也受拒。|
|K03|`round4_terminal_handles_and_retry`、`round4_publication_interruptions`、`round2_cleanup_locked_record_is_retryable_without_rollback`、`round4_consumed_entry_restart` 各 1|最后目标不兼容写句柄、旧副本锁、只读、日志锁，解除后重试。old 后和最后日志前二次中断，跨进程恢复不重复补偿。|
|K04|`round4_new_root_absence`、`round2_rollback_keeps_material_when_new_root_has_unexpected_data`、`aux_r4_identical_registration_no_links` 各 1|两种根 × 无外物、外来空目录、外来目标共 6 路。保留未知数据，区分原根和本次根，另验证同版连续修复。|
|K05|`round4_long_cleanup_restart`、`round3_utf16_path_boundaries_and_long_upgrade_rollback`、`round3_accepted_long_roots_complete_file_flow` 各 1|中文、空格、代理对 200 UTF-16 单元，提交和回滚改名后各退出 90。含新凭据的实际最长路径仍为 295/297，五载荷加身份核实、pending 清空。保留原 15 组边界和 201 在退出请求前拒绝。|

### S4-04 · 准备区归属

|组|实际匹配入口|观察|
|---|---|---|
|P01|`round4_preparation_collision` 和 `round4_prepare_ownership` 各 1|首次 journal.next 或 checkpoint.next 冲突均真实报 Windows 80。两种对象各经原位及跨进程重载，子进程 93。外来 15 字节 SHA-256 `0a71a114686d6401fb39ed62ebd881375f2f5806dbb4c61bcef6dbb6019e2799` 和原 ID 均保留。|
|P02|`round4_prepare_ownership`、`round4_mixed_preparation_and_stage_conflicts` 各 1|两种 next 各测 0 字节、截断、同名目录、已确认后同字节换 ID、锁，共 10 组重复拒绝。放回原对象才可清理。另测临时目录联接，保留外来哨兵。|
|P03|`round4_prepare_ownership` 1|9 个窗口各退出 92。空 prepare-created、第一份写完、两份同步、发布之间、prepare-persisted、active 可处理。primary-created、checkpoint-created、primary-partial 缺首份完整证据，保持 pending，正式六项未出现。|
|P04|`round4_mixed_preparation_and_stage_conflicts`、`round4_preparation_collision` 各 1|第一份创建成功、第二份冲突仅撤回自己的空文件。准备目录调换、旧 next、联接、新 phase.next 不得改名洗掉归属。仅移除测试注入并放回原对象后再试。|

### S4-05 · 入口授权

|组|实际匹配入口|观察|
|---|---|---|
|E01|`round4_entry_materials` 1|五次独立升级。缺 entries.json、old/uninstall.exe、swap/uninstall.exe、plan.json 各写 0，无错误补偿和提交，重载拒绝。对照实际写 1 次、完成提交。|
|E02|`round4_entry_evidence_matrix`、`round4_fresh_identical_and_v1_materials` 各 1|0.4.1 v2、同版、v1 分别验证 old/swap × 六项 × 缺失、等长改写、同字节异 ID，共 108 次拒绝。新装两个目录注入异物分别拒绝，去除后各组真实完成。|
|E03|`round4_invalid_entries_before_write`、`round4_entry_evidence_matrix`、`round4_entry_materials` 各 1|SID、路径、目标、长度上限、字段数、类型/原态、捕获失败、结构反序列化、缺预期登记、重复路径 10 路。另对 entries、plan、主记录、检查点逐一加锁和破坏内容，缺失另测。均不授权。|
|E04|`round4_entry_guards_span_first_write`、`round4_stateful_entries` 各 1|完整检查后、意图后、首次写前，各对 plan、entries、old、swap 尝试移除和改写，24 次真实报 32，原字节不变，受保护的合法回调完成。部分登记中断经真实读盘恢复。|
|E05|`round4_stateful_entries`、`round4_consumed_entry_restart`、`round2_entry_interruption_restores_across_processes` 各 1|按动作记录创建、移除、field-0/1/3–12 和对应还原。意图未动、仅创建、再删除、部分登记、写完对应正向/逆向为 0/0、1/1、2/2、3/3、14/14。96 后再次补偿退出 97 无重复写，立即失败同为 14/14。已提交和已回滚仅剩 checkpoint 时各退出 98，注入外部改写拒绝，放回后清理无额外写。|

### S4-06 · 停止采样和独立校验

`C/src/offline.rs::smoke/normal_sample/percentiles`、`G/examples/session_smoke.rs` 在生成时按轮和序号划分 `normal`、`fault`、`recovery`。首个 request_stop 前开始计时，仍检查重复请求，确认终止并真正 reap 后只取一次毫秒整数，进入同一行和同一类统计。自动结束或未连上的故障可为 0，含义是当时至回收的剩余时间。BlockedOpen 故意阻塞至少三秒，释放前检查不能假回收。排序后从 0 起，P50 为 n/2、P95 为 ((n−1)×95)/100 的整数下标，最大为 n−1。0 个样本无统计，1 个取自身，2 个依次为 1/0/1，例如 [1,9] 得 9/1/9。小样本只展示实测值。

|组|实际匹配入口|观察|
|---|---|---|
|M01|`offline::round4_normal_excludes_fault_and_recovery` 1|固定远端值 900/901/902 和尾部 None 均被排除，仅有 [0,4]。|
|M02|`offline::round4_percentiles` 1、`scripts/test-verify-session.py` 3|0/1/2/100、重复和边界、零值、四轮独立。`parser-test.log` 含 test_indices、test_four_rounds、test_bad_rows，在 -O 下拒绝 15 种异常，允许预期故障诊断。实测原始日志再做破坏性副本对照，见第 5 节。|
|M03|`scripts/verify-session.py --legacy` 3 个文件，6 轮|`M03-sol.log`、`M03-review.log`、`M03-four.log` 全部退出 0，按前 N 和固定尾序列独立提取，旧报告未修改。|
|M04|最终 `session_smoke` 两次、`verify-session.py` 两次|`delivery-100.log` 113 行场景，`delivery-4.log` 56 行场景。严格校验 100+12+1 和 4×(1+12+1)，轮、角色、完整序号、资源样本和分类汇总一致，端点全为 0。|

## 5. 停止耗时明细与复算

`G/scripts/verify-session.py` 以原始行独立排序，不调用 Rust 统计逻辑。在兼容模式另算 legacy_mixed。两种格式都检查每轮尾序列 ManagerPanic、WorkerPanic、DnsWait、BlockedOpen、NoRoute、NoEap、Night、MissingDevice、PartialSpawn、LogDisabled、LogUnwritable、Rejected、None。Python 校验在 `-O` 下仍生效。`G/scripts/session-evidence.ps1` 保持原用途，工作流新增长测输出复算及解析器自测。以下统计元组均为 样本数 / P50 / P95 / 最大值，时间单位 ms。

|第三轮原始日志与 SHA-256|正常|旧混合|正常累计 ms|
|---|---|---|---:|
|Sol verified2-session-100.log `baee3e1cfbff41c5620195318998755f6f62b51163fc6b6b613c7a7ffff787c2`|100/62/82/424|103/62/75/424|210707|
|复审 smoke.log `73a7a1bbc63f9ac6214abd21405f78ea52eefd422274a4ffc3f74873caaf1f25`|100/61/62/71|103/61/62/72|207979|
|Sol verified2-session-faults.log `24f48c01680ba56526cd1f7a792e98b3a78667058bb2b51e2a1f0d93e7697253`|每轮 1 个，62、61、61、62|各 4 个，详见 M03-four.log|逐轮见日志|

第四轮长测为 Release 离线宿主，使用合成配置及后端，临时根 `sessions-final` 和 `faults-final` 启动前均不存在，stdout / stderr 按进程原始字节保存。可在 G 用 `python -O scripts/verify-session.py <日志> --cycles N --rounds R` 复算。完整命令见 `exits.tsv`。正常和故障宿主与安装回归存在并行编译和文件 I/O，未采集全机利用率。CPU 为进程累计 100 ns 单位。日志故障、工作线程恐慌均属注入，已按各自的预期结局断言。

|运行|正常|故障|恢复|正常累计|正常唤醒中位数 ready/fallback|BlockedOpen|
|---|---|---|---|---:|---|---:|
|100 次|100/62/93/206|12/10/62/3030|1/91/91/91|209284|9/2|3030|
|四轮 1|1/51/51/51|12/10/61/3010|1/62/62/62|2076|9/2|3010|
|四轮 2|1/61/61/61|12/10/62/3020|1/62/62/62|2087|10/1|3020|
|四轮 3|1/71/71/71|12/10/72/3010|1/61/61/61|2139|10/4|3010|
|四轮 4|1/62/62/62|12/10/61/3010|1/72/72/72|2081|9/2|3010|

- [100 次原始行](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/delivery-100.log) SHA-256 `38d449e16cb87eec2078981537c4e62f71d9564e3b854992a9e00c5557c14df6`，[独立复算含全部正常原数](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/verify-delivery-100.log)。`delivery-100.err` 298 字节。
- [四轮原始行](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/delivery-4.log) SHA-256 `a0bcf4cc9afc78c96132278491260572aa7fc800df350c3a3e8222d39d4f611e`，[逐轮复算](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/verify-delivery-4.log)。`delivery-4.err` 1216 字节。
- 另复制 100 次正文，分别重复、漏掉第 26 号场景，篡改轮号、汇总最大值、端点、故障名和截断末尾。`parser-duplicate/missing/round/max/endpoint/wrong-kind/cut` 每项实际退出 1，均为相应 ValueError，保留 `input-*.txt` 和各自日志。原始文件未写入。

|进程和取样点|线程|句柄|私有提交 B|工作集 B|累计 CPU 100 ns|
|---|---:|---:|---:|---:|---:|
|100 次启动前|4|76|884736|5722112|937500|
|完成 cycle 0|4|76|987136|6479872|2187500|
|9|4|76|1048576|6541312|11562500|
|39|1|76|1175552|6717440|47031250|
|79|1|76|1306624|6746112|90937500|
|99|1|76|1306624|6672384|112031250|
|112|1|77|1380352|6819840|125468750|
|四轮启动前|4|76|892928|5726208|937500|
|轮 1 末|5|77|1138688|6705152|16250000|
|轮 2 末|2|77|1179648|6795264|31406250|
|轮 3 末|2|77|1245184|6860800|47031250|
|轮 4 末|2|77|1273856|6889472|62812500|

`resource-check.log` 独立复读 5 组配置，均为合成账号、禁控制台、启用文件、normal-logs、DEBUG。10 份输出日志未命中合成账号或口令哨兵。每轮 stderr 恰有 2 条注入的工作线程故障诊断和 1 条不可写日志目录诊断。两次进程的 LogDisabled / LogUnwritable 首次观察均为 76/77，四轮进程之后三次均 77/77。正常 100 次停止均小于 3000 ms，故障阻塞期间无假回收。四轮末私有提交持续上行，末轮线程为 2。一次句柄 +1 后未继续递增，以上数据不足以判定一定泄漏或排除慢性增长，长时间实机采样仍待授权。

## 6. S4-07 · 命令与最终门禁

默认工作目录 G。下表用 `T` 表示 `cargo +nightly-2026-09-06-x86_64-pc-windows-gnu test --offline --locked --target x86_64-pc-windows-gnu`，`C` 参数为 `--manifest-path ../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/Cargo.toml`，`O` 为 `--features offline-tests --lib`，`B` 为 `--bin drcom4scut-Setup --bin uninstall`，`F` 为 `-- --test-threads=1 --nocapture`。`H` 为同工具链的 `build --offline --locked --release --target x86_64-pc-windows-gnu`。磁盘上的 `exits.tsv` 保留全部展开参数和各次耗时，`.log` 包含 stdout 及未分流的 stderr。S4-07 以原样基线和上列故障为对照，不另虚构红测。

|最终证据名|命令或参数|通过 / 忽略|退出|
|---|---|---|---:|
|final-round4-core / delivery-round4-app|T C O round4_ F / T O round4_ F|7/0、17/0|0、0|
|final-round3-core / delivery-round3-app|T C O round3_ F / T O round3_ F|4/0、15/0|0、0|
|final-core-default|T C|45/1，另 CLI 和 doc 各 0 项|0|
|final-core-library|T C --no-default-features --lib|45/1|0|
|final-core-offline|T C O|52/1|0|
|verified-app-default|T --lib B|232/3、6/1、4/1|0|
|final-app-offline|T O B|233/3、6/1、4/1|0|
|delivery-app-release|T --release --lib|232/3|0|
|parser-test|python -O scripts/test-verify-session.py -v|3/0|0|
|delivery-hosts / delivery-preview-build|H --features offline-tests --example session_smoke --example icon_asset / H --example ui_preview|成功，仅构建预览|0、0|
|delivery-100 / delivery-4|session_smoke.exe --cycles 100 --rounds 1 --out W/sessions-final 及 --cycles 1 --rounds 4 --out W/faults-final|113、56 个场景|0、0|
|verify-delivery-100 / verify-delivery-4|python -O scripts/verify-session.py W/对应日志 --cycles 100 --rounds 1 或 --cycles 1 --rounds 4|两份原始记录|0、0|
|delivery-icon-gen / delivery-icon-probe|icon_asset.exe W/comparison-final.ico 及 --probe-resource W/delivery-icon-probe|十档生成，资源 ID 1 与哨兵通过|0、0|
|delivery-icon-compare / delivery-preview-paths|python scripts/check-icon.py W/comparison-final.ico 和 powershell.exe -NoProfile -File scripts/test-resolve-preview.ps1 -Scratch W/scratch-final|逐帧见下，路径对照通过|0、0|

以同一离线配置的 4 个二进制实际摘要计，**52 + 233 + 6 + 4 = 295 通过、6 忽略、0 失败**。`suite.log` 对比基线完整名称和忽略集合，解析独立第三、四轮筛选及子进程命中。未累加默认、Release、脚本、补充副本、子场景和旧探针。未运行真实设备、驱动下载和签名、本地驱动、删除 Run 项、Setup/卸载离屏快照共 6 个忽略项。编译输出保留已有 manifest 命名、readme 和 Atomic fetch_update 弃用等警告。

- R1–R7、第二轮 T01–T07/N01–N05、第三轮 A01–A04/B01–B07/C01–C04/D01–D06 保留原有离线回归。`repeated_identity_without_success_is_not_authenticated`、EAP relay、UDP reconnect、换址、停止和故障长测覆盖无 Success、旧队列、两协议退役和正常停止。`round2_controller_probe_threads_wait_and_cancel` 与 `round3_actual_timer_and_session_wake_share_network_deadline` 覆盖空枚举 6 次 50 ms 唤醒仅首次预检、零会话、60 秒内至多 31 次及取消。原 2/5/15/30/60 秒退避、5 分钟冷却、夜间等待不变。
- 另核对 `round2_cache_failure_is_a_retryable_installed_result`、`legacy_backups_do_not_block_repeated_upgrade`、`round2_stage_corruption_and_late_missing_file_roll_back`、`round2_missing_staged_file_never_applies_entries`、`round2_restart_matrix_preparation_and_cleanup`、`round2_entry_interruption_restores_across_processes`、`round3_prior_checkpoint_preserves_complete_tree_or_material`、`round3_terminal_checkpoint_conflicts_and_partial_next_are_non_destructive`、`round3_actual_displaced_and_inverse_move_detect_late_writes`、`round3_upgrade_preflight_freezes_all_targets` 和 K05 路径组。静态核对 `src/bin/setup.rs::worker_main` 的 driver_only 分支、`flow.rs::preflight_install_dir/delete_owned/run_uninstall_with` 仍先执行 `Transaction::reject_pending`。共用流程已用替身执行，真实维护入口未运行。
- `.github/workflows/tidelink-windows.yml` 的核心和应用整库测试覆盖新增 Rust 测试，补充离线宿主复算与 Python 自测。只核读本地定义，未触发远端。预览路径用例验证相对、绝对、空格、覆盖、缺失及旧副本共存。
- 图标逐帧差异像素为 16→204/256、20→302/400、24→397/576、32→647/1024、40→856/1600、48→1149/2304、64→1906/4096、96→3209/9216、128→6066/16384、256→16113/65536。生成的 SVG 直栅格化对照与批准 ICO 十档编码均不同。未用对照覆盖批准资源，批准 `resources/app.ico` SHA-256 `9efb26e656a4f62cffc3f559182b801a29d6b556f55f08159fb5653eec0dd892` 与接手一致，发行检查以批准资源为准。实际桌面效果未验。

## 7. 独立构建与候选校验

通过上述本地门禁、原始日志复算和源码重放后，在全新 `prod-target` 使用默认生产特性，子 PowerShell 继承 Cargo 离线环境。`pack.py` 启动以下流程。S4-07 的产物仅在本轮两个交付目录，不更新无版本名文件。所有 PE 只读静态核验。

|证据名|从 G 运行的命令，W 代表本文绝对根|退出与结果|
|---|---|---|
|package-setup|`powershell.exe -NoProfile -File publish-setup.ps1 -BuildDirectory W/prod-target -PayloadDirectory W/payload-delivery -ReleaseDirectory W/release-delivery`|0，依次构建 GUI、卸载载荷、内嵌两者的 Setup|
|package-portable|`powershell.exe -NoProfile -File publish-portable.ps1 -ReleaseDirectory W/release-delivery`|0，便携 ZIP 和原生校验清单|
|package-verify|`python scripts/verify-native-release.py W/release-delivery W/payload-delivery`|0，PE、资源、许可、内容与清单|
|negative / negative-O|`python` 和 `python -O` 各运行 `scripts/test-verify-native-release.py W/release-delivery W/payload-delivery W/scratch`|0、0，分别拒绝 12、12 个反例|
|source-historical|`python scripts/test-verify-source.py 63b76f06e7c3a947d0b97e4e324148cca57883d9 W/scratch`|0，仅历史 0.4.1 的 225 个 Git blob 及 5 个反例|
|verify-bytes|`python W/verify-bytes.py`|0，重读六项及前三轮 18 个文件，比较大小和 SHA-256，复查嵌入字节与哨兵|

`product-from-build.log` 另从 `prod-target/x86_64-pc-windows-gnu/release` 重读构建原件，逐一与交付副本比对，直接解析 PE 机器字段。最终离线宿主 `optimized-target/x86_64-pc-windows-gnu/release/examples/session_smoke.exe` SHA-256 `bc9d7a0328e1d1d7b00f1c4cda9a997f227140987836786e1735f1a4e4c96c95`。反例脚本输出的 Duplicate name 警告来自主动构造的重复 ZIP 条目。

三份 PE 的机器字段均为 AMD64，品牌 TideLink，文件和产品版本 0.4.2.0，PerMonitorV2。GUI 为 requireAdministrator，Setup 和卸载为 asInvoker。十档批准图标、导入、无独立认证核心、系统字体且无两份压缩字库、许可及便携包 9 个条目通过。独立 GUI、安装载荷与 ZIP 唯一 GUI 逐字节相同。Setup 内 GUI 及 uninstall 各精确出现一次。每个 PE 检查 27 个 ASCII 和同组 UTF-16LE 哨兵，覆盖 review_only、各轮子进程/退出开关、合成凭据、模拟后端和测试阶段名，均未发现。具体清单和历史包逐件复核见 [verify-bytes.py](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/verify-bytes.py) 和 [verify-bytes.log](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/verify-bytes.log)。未生成 0.4.2 正式源码包或发布总清单。

### 本地候选六项

[绝对路径清单](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/artifacts.csv) 的摘要由独立 Python 进程重算。

|绝对路径|字节|SHA-256|
|---|---:|---|
|[C:\Users\huzhe\AppData\Local\Temp\tl4-be5e276e\release-delivery\setup\TideLink-Setup-0.4.2.exe](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/release-delivery/setup/TideLink-Setup-0.4.2.exe)|8944128|`588cd4d6ef5f5cdfbac3917fbd1fca5601a9df264fd0b427983b8db660f9399d`|
|[C:\Users\huzhe\AppData\Local\Temp\tl4-be5e276e\release-delivery\SHA256SUMS-native-0.4.2.txt](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/release-delivery/SHA256SUMS-native-0.4.2.txt)|284|`fc4779e2c1f3bc928fac6a97d5a006cfef92ce4e4ead7bc21f4ecbcc064e3054`|
|[C:\Users\huzhe\AppData\Local\Temp\tl4-be5e276e\release-delivery\TideLink-0.4.2.exe](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/release-delivery/TideLink-0.4.2.exe)|3789312|`9c6140b81f1f9bd102594771e22e9f8b4aa8c5523089cd8f9b0a1f8af81b0370`|
|[C:\Users\huzhe\AppData\Local\Temp\tl4-be5e276e\release-delivery\TideLink-Portable-0.4.2-win-x64.zip](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/release-delivery/TideLink-Portable-0.4.2-win-x64.zip)|1887110|`0c3017d2cd2622cd4ee6ca2935c8a2163a540dcf77b55b718013d043b8bbea7d`|
|[C:\Users\huzhe\AppData\Local\Temp\tl4-be5e276e\payload-delivery\drcom4scutGUI.exe](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/payload-delivery/drcom4scutGUI.exe)|3789312|`9c6140b81f1f9bd102594771e22e9f8b4aa8c5523089cd8f9b0a1f8af81b0370`|
|[C:\Users\huzhe\AppData\Local\Temp\tl4-be5e276e\payload-delivery\uninstall.exe](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/payload-delivery/uninstall.exe)|2366464|`dd92bbee2851dec77f53214efd3248c56c6b943c26d37ffdb7411d28df90d38c`|

## 8. 以接手字节为基准的第四轮差异

[原始快照](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/before.csv) 所列 267 项中 257 项未动、修改 10 项、缺失 0，另增源码和脚本 5 项。报告单独新增，长度和 SHA-256 见 [report.csv](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/report.csv)，避免自身递归。实际改动包含 Windows 说明、vendored PATCHES、工作流和下面逐项列出的源码。Git 相对于 0.4.1 的累积差异不能用来代替本表。

|证据|字节|SHA-256|
|---|---:|---|
|[before.csv](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/before.csv)|29620|`76eb149d07f493c65648169c5670a8b36bac5422e76cf9d86163ad81eec0c74d`|
|[transaction-design.md](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/transaction-design.md)|5782|`6e979216211eef8c942614d7c76693c0b2f02d991976950d3176d518bc9c7289`|
|[red.diff](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/red.diff)|17552|`7f27d4b434eeee7f97eec1389d453653a5b33767090f7fec63620ab93d2a3c21`|
|[red-changes.csv](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/red-changes.csv)|671|`b084dff5e2c4ae1723042c2992a8435df30e3ff79dcdd940d36c764604053193`|
|[red-new-files.csv](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/red-new-files.csv)|193|`8d62fd70ede7d14005510f6fe672ca6ada6890e09ecdb6db87143113d64da8b3`|
|[round4-changes.csv](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/round4-changes.csv)|1998|`430f72be7a9fec0487adfd75585b6ddd7c3f0b2eac907f646d39294ca48541d7`|
|[round4-new-files.csv](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/round4-new-files.csv)|686|`7f130144ac3faf6d8914c2e7f776d125ad1a8c4d9c7b96bfc7c1f2d9676470a5`|
|[round4.diff](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/round4.diff)|240616|`479108d5753566d87e640ab151232cfa6e12a9e96bcfb9d2f7725696a820e893`|

|相对仓库路径|原字节 / SHA-256|本轮字节 / SHA-256|
|---|---|---|
|`.github/workflows/tidelink-windows.yml`|5117 / `c2f4033cc0b11287e9776638da6d765d53eed89287d7579b90b57484f7d4d5c4`|5410 / `6fd6ed5046c2c6d3b4a1d9e1fce8baf6ec1f1d91ce5b2a9090cc491ba341bdb2`|
|`drcom4scut-rs/README.md`|12463 / `3dd65be8b6f330df54ea5b6c8c88e93638270bdf34843f8f5ef0ecb65bc8f986`|13179 / `7c843bc2e8ea1d1c2872bbe3b1c1371bc4207ba831a1faedfe52560fad5da65d`|
|`drcom4scut-rs/examples/session_smoke.rs`|3512 / `285f9da23bfd00bef65fdf54a730d4e804481ba6b754493fcc9a835a2501f089`|3519 / `6807479055faf92df2da2dd806030a927a264e531eeecd0b370444a0fb643f37`|
|`drcom4scut-rs/src/install/flow.rs`|104220 / `11173f32d312de0fa817482a790e51fbbbd86cf3d2a51a49d4b18cb331693788`|111777 / `3c567d7cafaea154b184c91e732b32d1e8a0ca8494e8df0dff9797db1061cf9c`|
|`drcom4scut-rs/src/install/registry.rs`|20437 / `f0fcb5f49f8ee973741588cdff7c01acfcc3f4c6950c229851bd9b08e5fb8faa`|23375 / `08077081e770672936bb734ed8e0c0f12d19ab9866ee0c18a78d0810d4c0d0a1`|
|`drcom4scut-rs/src/install/shortcuts.rs`|10389 / `904326539841f28bdd8869a961da57d605f26a69ee20970f3a619c3c3fc5ab9a`|10783 / `0a4e9b7d98392a01ee869012984e3d06d2e06901f50dae3d427c77a1ed6d91fd`|
|`drcom4scut-rs/src/install/transaction.rs`|132049 / `282f01088e6b6b51ffd4fe20a859ebeac1072e2c00878e74a5150dffa272cb38`|143050 / `739a15337c6e19eac1caa8a0dc908e36290729d7effe9a89600d6adbf7a8ce50`|
|`drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/PATCHES.md`|8987 / `6a0bedf5703bf9882e43c0a98432dbce57b81e2915d37ea26cf85dda86cb357b`|10474 / `796b9e598cbbb0983478995b9c6418fe4014d33d6e7599d36867ca38b6f1f6f1`|
|`drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/src/offline.rs`|34046 / `3db129f3c19b457f44ce003df6ffa72cd79f73ae08f73aa7c99cba91bfc40a04`|39371 / `7cd01126bc0ba743b5c8581325eeb31d50329d6a0aa25c9e3492d3a331cbc03c`|
|`drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/src/socket.rs`|19102 / `6c77663377badc9e32a64265e8b3a605dd0d7b3707e3e8c539de9bec1e75cbb7`|28525 / `fa44db3bbfe98d7f8b929d3e01814d3670eb85514050eebfa5602fd2b2f293d2`|
|`drcom4scut-rs/scripts/test-verify-session.py`|新增|3032 / `a90bf85a3402882ce3f101c0470c6d4127e45a5b4474d24ce37ec6838b2738e8`|
|`drcom4scut-rs/scripts/verify-session.py`|新增|4935 / `f31164cbf80746374e57e8b07cc05e78d24b3376ffc8b80e8477a76d6c66c3df`|
|`drcom4scut-rs/src/install/flow/tests/round4.rs`|新增|13839 / `d9c3524e000d484871e19759cb5789fcbcd2d6af5a77c6722dd9302e943fb681`|
|`drcom4scut-rs/src/install/transaction/lifecycle.rs`|新增|13494 / `50c830443ab1bf81121489695808c6a6e62ab56a570453c78c1b5548c34d4b37`|
|`drcom4scut-rs/src/install/transaction/tests/round4.rs`|新增|36268 / `cf0b5b93efa21d90bda61e1290239ac3a8289fece2970582466f2cd482c51c4d`|

**复核方法。** 从 `before/` 再复制无 Git 的 `byte-replay/`，只对副本运行 `git -c core.autocrlf=false apply --whitespace=nowarn --check W/round4.diff` 及去掉 `--check` 的应用命令，退出均为 0。`byte-patch-check.log` 与 `byte-patch-replay.log` 对应两步。此前 `reproduce` 和 `clean-replay` 使用本机 Git 默认换行设置，apply 本身为 0，独立二进制比较因 LF 转 CRLF 未通过。已保留诊断副本，未改变全局 Git 设置。显式关闭该次自动换行后，`python -O W/source-audit.py` 按长度和 SHA-256 重读匹配 272/272。`source-final.log` 另含 `--report` 复核。`git -c core.whitespace=cr-at-eol diff --check`、`git status -sb`、`git rev-parse HEAD`、`git diff --cached --stat` 和 `git check-ignore -v handoff.md` 退出均为 0。`patch-whitespace.log` 对第四轮补丁另执行 `git -c core.autocrlf=false -c core.whitespace=cr-at-eol apply --whitespace=error --check`，含未跟踪新增文件，退出 0。Git 提示既有换行转换警告，暂存区仍空。`socket.rs` 接手为 CRLF，修改后为 LF，补丁记录实际字节。含原始输出、命令表、校验程序与报告摘要的索引见 [evidence.csv](C:/Users/huzhe/AppData/Local/Temp/tl4-be5e276e/evidence.csv)。

## 9. S4-08 未授权验收与发布阻塞

本轮没有该项实测、红绿测或发布结论。须另行授权，先建立可回滚 Windows x64 VM、专用账号、隔离桌面、脱敏日志和获准网络，再分别取证。

1. 干净系统默认长路径策略，管理员和普通用户全新/原空根、0.3.x v1、0.4.0 和 0.4.1 v2 升级、同版修复，实际 GUI/CLI 与 200/201 边界、ACL、所有者、HKLM、跨账号链接、合成 DPAPI 迁移、偏好、自启、卸载和重试。
2. 带快照的故障 VM 上以真实锁、共享冲突、入口局部失败、重启与二次中断复验 J/K/P/E。分开记录普通退出、测试子进程中断、旧记录回放、实际硬断电。恢复 VM 快照本身不能证明产品恢复。
3. 驱动/UAC/桌面上的首次便携、无驱动、缓存失败、只重试驱动、取消和重启，100 次窗口收放、托盘、DPI、主题、Explorer 重建、断网 60 秒后恢复及维护守卫。
4. 双网卡的非回环原生索引和字节序、默认 A 手选 B、同/异 MAC 和 IP、VPN、复用、DHCP、拔插、休眠、端口和取消。分别证实 EAP、DNS、UDP 和 Logoff 真实物理出站。回环、模拟源地址及 Info 不能作此证明。
5. 获准校园网的 EAP Success、UDP 心跳、长期运行、夜间、人工断连重连和历史 10022 定位。远端 CI、最终提交、源码 ZIP、签名方案、总校验清单、标签与正式发布另批，均未执行。

## 10. 回退和退回条件

开发回退需另行确认，以接手快照和本轮独有补丁为依据，保留用户其他未提交工作。A 的 Windows 适配、实测与模拟、说明成组处理。B 的准备、记录、入口授权、提交/补偿、清理和维护守卫整体处理，先盘点格式 4 未决记录和兼容性，勿交由不识别它的旧安装器。C 的采样、输出、解析器、工作流和文档成组处理。现场只使用可验证材料或获准 VM 快照，勿删除事务、清理个人配置或强行覆装旧版。

若 P0/P1 再现、关键零匹配或缺少对照、入口和文件不一致却成功、未知材料被删、回环不能真实绑定或产物无法对应最终源码，退回继续修复。原始统计无法复算则 S4-06 退回。受阻现场优先保全和人工核验，不能把此类情况描述为已成功恢复。

**第四轮本地候选，待独立复审及授权实机验收，禁止正式发布**
