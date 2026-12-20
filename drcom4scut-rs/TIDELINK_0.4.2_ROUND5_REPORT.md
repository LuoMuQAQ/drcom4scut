# TideLink 0.4.2 Windows x64 第五轮修复报告

**最终状态：第五轮本地候选，待独立复审及授权实机验收，禁止正式发布**

- **依据**：[SOL_TIDELINK_0.4.2_ROUND5.md](../docs/SOL_TIDELINK_0.4.2_ROUND5.md)（S5-01～S5-06；S5-07 实机验收**未授权/未执行**）、[TIDELINK_0.4.2_ROUND4_REPORT.md](TIDELINK_0.4.2_ROUND4_REPORT.md)（SHA-256 `91aacb247fe92462481c7f1d7857f551f0fde544f102b0600f2b05e8c17b58d1`）及本机 `handoff.md`（由 `.git/info/exclude:9` 排除，不提交）。
- **结论概览**：第四轮独立复审指出的 4 项安装事务缺陷（`R4-A` P0、`R4-B` P1、`R4-C` P1、`R4-D` P1）均已在**统一设计**下完成本地修复、红绿闭环、36 组专项验收、跨版本交叉验证、既有全量回归（**309 通过、6 忽略、0 失败**）、两组 Release 长测及本地未注入生产候选打包与独立校验。**仍阻塞**：`S5-07`（隔离 VM 真实安装、真实注册表/快捷方式/ACL/驱动/交互桌面/物理双网卡/校园网与硬断电）未授权/未执行；独立复审、最终提交、远端 CI、签名与正式发布均未进行。
- **操作边界**：全程未操作当前电脑正在使用的客户端、真实用户配置、HKLM/HKCU 产品登记、快捷方式、物理网卡、驱动及生产入口；未运行正式 GUI、Setup、卸载器或 `ui_preview`；未提交、未推送、未打标签、未触发远端 CI、未覆盖历史发布目录或前四轮交付物。

---

## 1. 证据位置、接手快照与基线核验

- **第五轮证据与本地候选根 `W`**：`C:\Users\huzhe\AppData\Local\Temp\tl5-4e7c97bb`（短 ASCII、NTFS、无重解析点）。
- **第四轮证据（只读，未修改）**：独立复审根 `C:\Users\huzhe\AppData\Local\Temp\tlr4.OUlWVb`；Sol 第四轮交付根 `C:\Users\huzhe\AppData\Local\Temp\tl4-be5e276e`。
- **接手基线**：仓库根 `C:\Users\huzhe\Desktop\Internet`，`main` 分支 `HEAD` 为 `63b76f06e7c3a947d0b97e4e324148cca57883d9`（0.4.1），69 个跟踪文件存在未提交修改，暂存区为空。完整接手快照保存于 `W/before/` 与 `W/before.csv`（共 **274 项，22,717,480 字节**，零重解析点；较第四轮末 273 项仅新增 `docs/SOL_TIDELINK_0.4.2_ROUND5.md` 与更新 `handoff.md`），原始 git/环境状态记录于 `W/initial/`（`00-git-status.log`～`16-longpaths.log`）。
- **工具链**：`rustc +nightly-2026-09-06-x86_64-pc-windows-gnu`（`1.100.0-nightly f248f4038`）、GNU Binutils 2.45（`E:\mingw64\bin`）、Python 3.12.10、Pillow 12.3.0。
- **第四轮证据完整性核验**：`tlr4.OUlWVb` 的 `SHA256-reviewed.txt`（自身 `8948933e...`，201/201）、`baseline-SHA256.txt`（自身 `9b174358...`，11/11 对照 `W/probe/`）、`input-SHA256.txt`（1/1）全部通过；第四轮 Sol 交付 6/6 候选与 178/178 证据项核验无缺漏。
- **原样离线基线（`W/plain/` + `W/run-plain/`）**：
  - `plain-core-offline`：退出码 0（79.11s），**52 passed; 0 failed; 1 ignored**（`round4_`=7，`round3_`=4）。
  - `plain-app-offline`：退出码 0（340.15s），**233/3 lib + 6/1 `drcom4scut-Setup` + 4/1 `uninstall`**（`round4_`=17，`round3_`=15）。
  - 合计 **295 通过、6 忽略、0 失败**，完整测试名与忽略项保存于 `W/run-plain/plain-tests.json`。

---

## 2. 四个原反例（19 组现场）修复前后对照

独立探针在无 `.git` 的可丢弃副本 `W/probe/` 中应用 `tlr4.OUlWVb/review-only.diff`（SHA-256 `80404d64...`，`round4.rs` 校验为 `41f265a8...`）并拷入 `tlr4.OUlWVb/fixtures/r2_source.rs`（SHA-256 `5a6d7ad9...`），执行 `review_only_` 退出码 **101（`0 passed; 4 failed`）**，19 组现场全部复现并与 `tlr4.OUlWVb/extra.log` 一致（见 `W/probe.log`、`W/probe-checks.log`、`W/probe-exit.tsv`）。随后在**未注入**工作树编写正式失败红测（`W/red.diff`、`W/run-red/red-app-3.log`，退出码 **101，`0 passed; 4 failed`**），确认四个行为红测真实失败且正常对照为绿。

| 缺陷 | 独立探针 / 正式红测 | 复现与红测观察（`probe.log` / `red-app-3.log`） | 修复后实证（`run-final-3/round5-app.log` / `cross-r2-and-gen-2.log`） | 状态 |
|---|---|---|---|---|
| **R4-A / S5-01**（P0） | `review_only_commit_entry_window`（7 现场）/ `round5_a_commit_and_cleanup_entry_windows` | 5 组冲突：`before-final-mark` 改 `new.lnk=external` 后 `committed=Some(true)`；`cleanup-renamed` / `cleanup-after-old` / `cleanup-before-last` 改 `new.lnk=external` 仍 `Ok(()) / pending=false`；`cleanup-renamed` 写回旧 `DisplayVersion=0.4.1` 仍 `Ok(()) / pending=false` | `entries-applied` 注入成功但被拒绝（`committed=Some(false) pending=true`）；后续 5 个链接窗口被 `link_pins`（`FILE_SHARE_READ`）直接阻断（`Err(os error 32)`，`link="new"`）；`cleanup-renamed` 写回 `DisplayVersion=0.4.1` 注入成功，但被新鲜复读拒绝（`obs=(false,false) pending=true`，未消费最后凭据） | **本地闭环** |
| **R4-B / S5-02**（P1） | `review_only_missing_undo`（3 现场）/ `round5_b_missing_undo_precondition` | 2 组失败：对照 `actions=28 ver=0.4.1 gui=old-gui pending=false`；在 `after-replace-install-state.json` 或 `entry-before-write` 移除 `undo/licenses` 后均执行 28 次正反动作，身份变 `0.4.1` 而 GUI 仍 `gui-bytes`，报错 `0x80070003`，两次重试仍失败 | 对照仍 `actions=28 ver=0.4.1 gui=old-gui pending=false`；`after-replace-install-state.json` 移除 `undo/licenses` 后在首次入口写入前被 `RollbackPlan` 拦截（`actions=0 ver=0.4.2 gui=gui-bytes pending=true`）；`entry-before-write` 因目录保护句柄（`share_mode=3`）阻止删除（`removed=false`），原目录仍在，随后完整回滚成功（`actions=28 ver=0.4.1 gui=old-gui pending=false`） | **本地闭环** |
| **R4-C / S5-03**（P1） | `review_only_unreachable_entry_state`（4 现场）/ `round5_c_unreachable_entry_state` | 2 组误撤销：3 次 `intent` 子进程退出 96，`unchanged` 与 `unknown=2` 正确；但 `out-of-order`（仅 `values[12]=1`）与升级零写后重载均错误执行 `undo-field-12\n` 并清空 `pending=false` | `unchanged` 正常 `Ok / ops="" / pending=false`；`unknown=2`、`out-of-order`、`upgrade reload=1`、`upgrade reload=2` 全部 `Err / ops="" / pending=true`（零 `undo-field-12`），`ConflictUnwritten` 跨重启保持 | **本地闭环** |
| **R4-D / S5-04**（P1） | `review_only_format2_late_unknown`（5 现场）/ `round5_d_format2_late_unknown` + `cross_real_r2_format2_late_unknown` | 3 组陌生对象被删：`control` 正常；`cleanup-renamed/journal.next` 正确拒绝；但 `cleanup-after-old/journal.next`、`cleanup-after-old/restore.tmp`、`cleanup-renamed/entries.json` 三件 15 字节 `FOREIGN-CONTENT` 被删且 `Ok / pending=false` | 最小夹具及**真实 `r2_source.rs` 生成的格式 2 树**均一致：`control` `Ok / pending=false`；其余 4 组迟到对象均被保留（原位置、字节、`ObjectId` 不变，`pending=true`，报错 `"旧格式清理发现未授权对象，已保留：..."`） | **本地闭环** |

### 可独立读回的四类关键实证摘录（`run-final-3/round5-app.log` & `cross-r2-and-gen-2.log`）

- **错版登记（R4-A）**：`R5A registration DisplayVersion=0.4.1 phase=cleanup-renamed result=Err("新版已提交，事务清理受阻（请勿回滚或重复安装）：入口与事务阶段不一致或旧证据不足，请保留材料并使用匹配的维护工具核查") obs=(false, false) pending=true`
- **缺失 undo（R4-B）**：`R5B timing=after-replace-install-state.json removed=true actions=0 ver=0.4.2 gui=gui-bytes pending=true err=Some("回滚必需目录缺失：undo/licenses；回滚预检未通过，已保留现场：回滚必需目录缺失：undo/licenses")`
- **零写乱序冲突（R4-C）**：
  - `R5C mode=out-of-order accepted=false ops="" pending=true err=Some("系统入口状态不符合既定执行顺序（疑似外部乱序或局部写入），已保留现场")`
  - `R5C upgrade reload=1 accepted=false ops="" pending=true err=Some("系统入口状态不符合既定执行顺序（疑似外部乱序或局部写入），已保留现场")`
  - `R5C upgrade reload=2 accepted=false ops="" pending=true err=Some("系统入口状态不符合既定执行顺序（疑似外部乱序或局部写入），已保留现场")`
- **旧格式外物（R4-D，真实 `r2_source.rs`）**：
  - `CROSS-R2 timing=control name=journal.next kept=false pending=false err=None`
  - `CROSS-R2 timing=cleanup-after-old name=journal.next kept=true pending=true err=Some("旧格式清理发现未授权对象，已保留：journal.next")`
  - `CROSS-R2 timing=cleanup-after-old name=restore.tmp kept=true pending=true err=Some("旧格式清理发现未授权对象，已保留：restore.tmp")`
  - `CROSS-R2 timing=cleanup-renamed name=entries.json kept=true pending=true err=Some("旧格式清理发现未授权对象，已保留：entries.json")`

---

## 3. 统一事务设计、决策表与可观察边界

正式编码前已在 `W/transaction-design.md` 固化设计。保持 `format = 4`、`stateVersion = 2`、版本 `0.4.2`、品牌 `TideLink`、内部文件名（`drcom4scutGUI.exe`、`uninstall.exe`）、`PRODUCT_ID`、`installId`、`originSid`、DPAPI 熵、`%LOCALAPPDATA%\drcom4scutGUI` 及 `data/users/<SID>` 不变；不另造第二提交点（唯一提交点仍为 `intent.seal → committed.seal` 无覆盖改名）。

### 核心机制

1. **受保护入口状态记录 `entry-state.json`（S5-03）**：在 `start_entries()`（`ready.seal → intent.seal` 前）独占创建并纳入 `owned` / ACL / `ObjectId` / SHA-256 绑定（`journal.json` 与 `checkpoint.json` 同步记录 `entryStateId`、`entryStateHash`、`entrySeq`），使用 `#[serde(deny_unknown_fields)]` 表达 `ArmedNone`、`Writing`、`Written`、`Compensating`、`Restored`、`ConflictUnwritten` 六态。**跨版本拒绝实证（`W/cross-r4-reader.log`）**：用未修改的第四轮 `W/before/` 构建真实第四轮读者打开第五轮生成的 `armed_none`、`conflict_unwritten`、`writing` 三棵树，均在 `check_tree()` 立即拒绝（`"事务目录包含未知对象，已保留：...entry-state.json"`），零误补偿。
2. **统一动作计划与严格逆序调度（S5-03）**：`EntryActionPlan` 从冻结 `EntrySnapshot` 确定性生成实际变更步骤（`LinkWrite` 组 → `LinkRemove` 组 → `RegCreateKey` → `RegSetField(0..13)`，跳过 no-op 与未变 `Publisher`）。生产 `RealEntryBackend` 与测试 `MockEntryBackend` 共用 `execute_entry_plan` / `compensate_entry_plan`，逆向严格按 `steps.iter().rev()` 执行。
3. **回滚能力前置预检与目录保护（S5-02）**：`RollbackPlan` 将六项文件分类为 `NotApplied`、`DisplacedOnly`、`AppliedNew`、`UndoStaged`、`Restored`，拒绝任何缺失/异 ID/文件/重解析/占用槽位；`probe_movable`（`DELETE` + `share_mode=7`）在获取文件 `FILE_SHARE_READ` 保护之前运行避免自锁。`undo` 与 `undo/licenses` 通过 `require_owned_dir` + 目录句柄（`share_mode=3`）固定到入口写入/逆向移动完成。
4. **提交与清理内部实时入口观察（S5-01）**：收窄 `Transaction::{start_entries, complete_entries, mark_entries_restored, finish, rollback, rollback_files, cleanup}` 为 `pub(super)` 并要求显式 `&dyn EntryObserver`（`EmptyTestObserver` 严格限于 `#[cfg(test)]`）。`finish()` 在 `before-final-mark` 之后、`commit_uncertain = true` / `move_seal` 之前复读全量 13 项注册表原始值/类型/键存在性与全部链接原始字节/目标，并在 `decision-renamed → persist` 后再次复读。`cleanup()` 在入口、`cleanup-renamed`、各批材料前后、`cleanup-after-old`、消费 `seal` 前及消费最终日志（含 `cleanup-before-last`）前全程持 `link_pins` 并复读 `EntryExpectation::Terminal`（`entries.json` 已删后从 `journal.terminal_entries` 核验摘要重建）。`shortcuts::remove_if_bytes` 通过单句柄 `GENERIC_READ | DELETE` + `share_mode(0)` + `IPersistStream::Load` + `FileDispositionInfo` 实现零间隙原子删除。
5. **旧格式安全消费清单（S5-04）**：移除 `transaction.rs` 中死代码按名 `remove_file()`；`format < 3` 构建 `LegacyInventory`，仅纳入初检真实存在且合法的精确对象及 `ObjectId`（`journal.next`、`restore.tmp`、`checkpoint.json`、`plan.json` 永不进入授权清单；`!entries_started && !files_started && entries_hash.is_none()` 时拒绝 `entries.json`），全部删除改走 `delete_verified_strict` 并在每次删除及最终 `journal.json` 前重新扫描目录。`format < 3` 创建 `restore.tmp` 改用独占 `durable_write`。

### 阶段/动作决策表

| 磁盘与入口事实 | 允许 | 禁止 |
|---|---|---|
| `ArmedNone` + 原态（`prefix == 0`） | 0 写补偿，标记 `Restored` 后按文件进度回滚 | 将意图标志当作已写入副作用 |
| `ArmedNone` / `ConflictUnwritten` + 任意非原态 | 持久化 `ConflictUnwritten`，0 新写，永久保全 | 仅凭值为计划新值就撤销或重启洗白 |
| `Writing(k, Some(k))` + `prefix ∈ {k, k+1}` 且 `RollbackPlan` 通过 | 仅逆序撤销可达前缀至 0，核验原态后回滚文件 | 补偿未发生动作、跳过 undo 预检 |
| `Written(N)` + `prefix == N`（`finish` 内复读通过） | 发布 `committed.seal`，随后只向前 | 提交前冲突仍发布；由原新相等推断阶段 |
| `committed.seal` 已发布或 `commit_uncertain` | 只向前核验/清理；入口或树冲突则保留最后凭据 | 按旧日志降级、回滚或继续覆装 |
| `Compensating` + 匹配剩余前缀与 `undo_armed_step` | 幂等继续撤销剩余步骤 | 重复写已还原项、越权撤销 |
| 已回滚 / 清理中 / `entries.json` 已消费 | 由 `terminal_entries` 重建预期，仅清理可证对象 | 入口冲突下消费最后 `checkpoint.json` |
| 严格空 `cleaning-*` 残留 | 按 `EmptyResidue` 仅核验空目录并明确报告无入口快照 | 虚构入口证据或伪装为新安装成功 |
| `format < 3` 发现清单外/迟到/换 ID 对象 | 立即停止并保留陌生对象与剩余 `journal.json` | 按名删除、递归清理或下次重试追认 |

### 可观察边界与残余风险（如实声明）

- **Windows 注册表无句柄级共享读锁**：`finish()` / `cleanup()` 对 HKLM 依赖新鲜重读与边界复核，无法物理阻止其他管理员进程在最后一次读取返回后、`MoveFileExW` / `FileDispositionInfo` 到达内核前的极微秒窗口修改注册表。
- **`shortcuts::replace_link_if_bytes` 替换间隙**：`MoveFileExW(MOVEFILE_REPLACE_EXISTING)` 前必须释放 `FILE_SHARE_READ` 保护句柄（否则 Win32 拒绝替换自身），故“释放→替换完成”间存在理论并发窗口；替换后立即重读核验，不符则报错保留事务。删除链接（`remove_if_bytes`）则为单句柄零间隙原子删除。
- **非承诺范围**：不承诺抵御任意管理员伪造整套事务文件 + NTFS `ObjectId` + 外部入口一致回退，也不承诺真实硬断电持久性。
- **旧格式固有局限**：`format 0/2` 历史记录不含 `ObjectId` / `entries_hash`，初次加载只能基于结构、阶段、摘要和外部观察绑定当次所见对象；一旦拒绝或发现迟到固定名对象，后续重载不会将其追认为原物。
- **测试替身 vs 生产路径**：生产 `install_package()` 全程使用 `RealEntryBackend` + `SnapshotObserver`；`EmptyTestObserver` 仅 `#[cfg(test)]` 存在；`install_files_frozen_inner` 仅在 `#[cfg(test)] && entries.is_none() && skip_acl` 时使用 `EmptyTestObserver`，且 `tx.entries_completed() && backend.is_none() && entries.is_some()` 禁止在旧回调路径盲目调用 `restore_entries()`。
- **无关编译警告**：`ObjectId` 的 `private_interfaces` 提示、测试辅助函数 `compensate` / `MockBackend.dir` 未使用提示及既有 `drcom4scut` `fetch_update` 弃用提示均不影响功能或安全，本轮未扩大改动范围。

---

## 4. 36 组专项验收索引（`W/cases.csv`）

新增正式测试共 **14 项唯一测试函数**（`flow/tests/round5.rs` 7 项、`transaction/tests/round5.rs` 7 项；`run-final-3/round5-app.log` 串行全过，共 56 次子进程退出验证），**交叉引用不重复累计通过数**。全部 36 组详情见 `W/cases.csv`：

| 组号 | 对应 | 测试函数 | 匹配 | 状态 | 核心断言与证据 |
|---|---|---|---|---|---|
| A5-01 | R4-A | `round5_a_commit_and_cleanup_entry_windows` | 1 | PASS | 6 链接时机（5 项 `os error 32` 锁拦、`entries-applied` 阻断 `committed=false`）+ `DisplayVersion=0.4.1` 复读阻断 |
| A5-02 | R4-A | `round5_a_matrix_fields_links_windows_and_entry_points` | 1（共享） | PASS | 0 步同版修复及 `entries-applied` 外部改写阻断；原新相等不推断阶段 |
| A5-03 | R4-A | 同上 | 共享 | PASS | `before-final-mark` 未发布 `committed.seal`；`decision-renamed`/`between-logs`/`final-mark` 均保持已提交且拒回滚 |
| A5-04 | R4-A | 同上 | 共享 | PASS | 4 个清理窗口（含仅剩 `checkpoint.json`）均阻断并保最后凭据，恢复后可续清 |
| A5-05 | R4-A | 同上 | 共享 | PASS | 逐项改全部 13 个登记字段与删键均拒绝；非受管值与子键无损 |
| A5-06 | R4-A | 同上 | 共享 | PASS | 链接缺失/新增/同目标异字节/换身份/目录替身/不可读均拦截且不覆外物 |
| A5-07 | R4-A | 同上 | 共享 | PASS | 消费 `entries.json` 后由 `terminal_entries` 重建；严格空残留不伪造快照 |
| A5-08 | R4-A | 同上 | 共享 | PASS | 四类调用入口冲突一致、后续启动/驱动 0 次、保留 v1 旧核心与数据 |
| B5-01 | R4-B | `round5_b_missing_undo_precondition` | 1 | PASS | 对照 28 步回滚；`after-replace` 缺 `undo/licenses` 拦截（`actions=0`）；`entry-before-write` 目录锁阻删 |
| B5-02 | R4-B | `round5_b_undo_directory_anomalies` | 1 | PASS | `undo` 与 `undo/licenses` × 5 异常（10 组）均在翻转身份前拦截并在恢复后通过 |
| B5-03 | R4-B | `round5_b_undo_slot_collisions_and_race` | 1 | PASS | 6 槽位 × 4 异常（24 组，含移动前竞态）零覆盖并保留 `pending=true` |
| B5-04 | R4-B | `round5_x_cross_cutting_interactions` | 共享 | PASS | 入口写入后失效的即时/重启/首步前预检均停在安全位置 |
| B5-05 | R4-B | `round5_b_reverse_interruption_matrix` | 1（24 子进程=91） | PASS | 6 项 × 升级/新装 × 移动前后（24 组）崩溃后均幂等收口 |
| B5-06 | R4-B | `round5_b_historical_half_rollback_recovery` | 1 | PASS | 历史半回滚：缺目录与同名新建假目录均拒；移回原 `ObjectId` 目录后恢复 |
| B5-07 | R4-B | `round5_b_partial_apply_and_repair_cycles` | 1 | PASS | 部分应用不强求 `undo/licenses`；句柄释放与重复修复正常 |
| C5-01 | R4-C | `round5_c_unreachable_entry_state` | 1（3 子进程=96） | PASS | `unchanged` Ok；`unknown=2`、`out-of-order`、升级零写 reload 1/2 均拒（`ops=""`） |
| C5-02 | R4-C | `round5_c_exhaustive_action_order_and_interruptions` | 1（共享） | PASS | `ArmedNone`/`ConflictUnwritten` 面对外部改首步/链接/合法前缀/新态均 0 写保全 |
| C5-03 | R4-C | 同上 | 共享（10 子进程=96） | PASS | 正向步骤 0/1/2/3/13 前后中断：零写不补偿，API 已完成可对账 |
| C5-04 | R4-C | 同上 | 共享（16 子进程=96/97） | PASS | 逆向步骤 13/2/1/0 前后二次中断：经 `undo_armed_step` 幂等续跑 |
| C5-05 | R4-C | 同上 | 共享 | PASS | 5 步可观察组合 32 种位掩码穷举：`reachable=6, unreachable=26`（26 种均 0 新写） |
| C5-06 | R4-C | 同上 | 共享 | PASS | no-op、`Publisher` 保留、跨日冻结 `InstallDate` 及链接创建/移除顺序正确 |
| C5-07 | R4-C | 同上 | 共享 | PASS | 步间外部篡改与注入失败即停并保留外物，精确补偿已执行的 4 步 |
| C5-08 | R4-C | 同上 + `cross_r4_reader_rejects_r5_trees` | 共享 + 1 跨读 | PASS | 截断/同字节错 `ObjectId`/缺失均拒；真实第四轮读者拒收全部 3 棵第五轮树 |
| D5-01 | R4-D | `round5_d_format2_late_unknown` + `cross_real_r2_format2_late_unknown` | 1 + 1 真实 r2 | PASS | 5 组原现场（最小夹具与真实 `r2_source.rs` 一致）：对照清，4 件外物全保 |
| D5-02 | R4-D | `round5_d_legacy_inventory_matrix` | 1 | PASS | 最小 format 0 空记录（对照、迟到 `journal.next`/`entries.json`、篡改）与 format 2 变体；区分版本守卫 |
| D5-03 | R4-D | 同上 | 共享 | PASS | format 2 各清理点注入固定名（`journal.next`/`restore.tmp`/`entries.json`/`checkpoint.json`/`plan.json`等）均保留 |
| D5-04 | R4-D | 同上 | 共享 | PASS | 已授权成员原位改内容、绑定后同字节换 `ObjectId`、硬链接、目录替身、共享锁均拒且保哨兵 |
| D5-05 | R4-D | 同上 | 共享 | PASS | 外物滞留期间两次重载绝不追认为原所有 |
| D5-06 | R4-D | `app-round4` 17 项 + 同上 + `cross_r4_reader_rejects_r5_trees` | 既有 17 + 共享 | PASS | format 3/4 兼容保留，拒绝降级与冒领 |
| D5-07 | R4-D | `round5_d_legacy_inventory_matrix` | 共享 | PASS | 预存 `restore.tmp` 不覆、format 4 最后日志前迟到外物、多 pending、未知 `format=99` 均拒 |
| X5-01 | S5-05 | `round5_x_cross_cutting_interactions` | 1（共享） | PASS | A×C 交叉：先判提交方向再判归属，计划值不触发自动补偿 |
| X5-02 | S5-05 | 同上 | 共享 | PASS | B×C 交叉：目录/字段任一未满足均零新增破坏，均恢复后仅执行剩余动作 |
| X5-03 | S5-05 | 同上 | 共享 | PASS | A×D 交叉：入口与暂存树双冲突互不掩盖，全解除前不删最后凭据 |
| X5-04 | S5-05 | `round5_x_long_root_entry_state_and_handles` | 1（共享） | PASS | 兼容、双日志发布、句柄释放与重复修复正常 |
| X5-05 | S5-05 | 同上 | 共享（2 子进程=90） | PASS | 200 UTF-16 根（中文/空格/代理对）提交 `entry-state=283`、最长 `295`，回滚最长 `297`，均正常恢复 |
| X5-06 | S5-05 | `round5_x_cross_cutting_interactions` | 共享 | PASS | 维护守卫（`reserve_for_install`/`worker_main` `driver_only`/`delete_owned`/`run_uninstall_with`）受阻零副作用 |

*注：`D5-02` 的 format-0 用例为最小等价空记录夹具，非历史 0.3.x 真实二进制现场；历史版本号不匹配仍由版本守卫拒绝。真实 `r2_source.rs` 交叉校验仅在隔离 `W/legacy-gen/` 完成，未进入仓库或发布构建。*

---

## 5. 最终离线门禁、长测复算与失败轮次记录

### 失败与中断记录（均原样保留于 `W/`）

- `W/run-final/`：被 `/compact` 与服务重启中断（`core-offline` 已过 52/1，`app-offline` 未完成）。已另起批次，未混入结果。
- `W/run-final-2/`：`app-offline` 检出 1 处真实回归失败——`round2_target_changed_after_entries_never_commits`（`flow.rs:2660`，`compensated` 为 0 而非 1）。定位为 `flow.rs:984` 对 `tx.entries_completed()` 一刀切短路了未提交阶段的合法 `DisplacedOnly` 回滚。最小收窄为 `if tx.entries_completed() && backend.is_none() && entries.is_some()` 后（有 `EntryBackend` 时仍由 `compensate_entry_plan` 严格校验 `Written` 前缀，偏离即 0 写保全），`W/run-green/fix-r2-target-changed.log` 复测该用例及两组 `R5-A` 全部通过（exit 0）。
- `W/run-final-3/`：前 12 步（`toolchain` 至 `app-default`）全过（exit 0）；`app-release` 编译完成后运行中途遇服务重启中断（原输出保留为 `interrupted-app-release.{log,err}`）。确认零源码变动后由 `W/run-final-3-resume.py` 续跑完成 `app-release` 至 `preview-paths` 全部 12 步（`resume-exits.tsv`，全部 exit 0）。

### 最终离线门禁（`W/run-final-3/`，全部 exit 0）

| 步骤 | 配置 / 参数摘要 | 耗时 (s) | 退出码 | 结果（实际匹配） |
|---|---|---:|---:|---|
| `core-offline` | `--manifest-path ...0.3.2/Cargo.toml --features offline-tests --lib` | 68.88 | 0 | **52 passed; 0 failed; 1 ignored** |
| `app-offline` | `--features offline-tests --lib --bin drcom4scut-Setup --bin uninstall` | 402.73 | 0 | **247/3 lib + 6/1 Setup + 4/1 uninstall**（合计 **309/6/0**） |
| `round5-app` | `--features offline-tests --lib round5_ -- --test-threads=1 --nocapture` | 274.41 | 0 | **14 passed; 0 failed**（236 filtered） |
| `core-round4` / `app-round4` | `--features offline-tests --lib round4_ -- --test-threads=1 --nocapture` | 3.74 / 80.73 | 0 / 0 | **7/0** / **17/0** |
| `core-round3` / `app-round3` | `--features offline-tests --lib round3_ -- --test-threads=1 --nocapture` | 0.52 / 169.84 | 0 / 0 | **4/0** / **15/0** |
| `core-default` / `core-library` | 默认特性 / `--no-default-features --lib` | 6.70 / 20.73 | 0 / 0 | **45/1** / **45/1** |
| `app-default` | `--lib --bin drcom4scut-Setup --bin uninstall` | 312.64 | 0 | **246/3 + 6/1 + 4/1** |
| `app-release` | `--release --lib` | 291.05 | 0 | **246/3** |
| `hosts` / `preview-build-only` | Release `session_smoke`+`icon_asset` / `ui_preview`（仅构建） | 28.28 / 33.42 | 0 / 0 | 构建成功 |
| `session-100` / `faults-4` | `--cycles 100 --rounds 1` / `--cycles 1 --rounds 4` | 232.24 / 82.28 | 0 / 0 | 113 行 / 56 行，`endpoints=0` |
| `verify-100` / `verify-4` / `parser-tests` | `python -O verify-session.py` / `test-verify-session.py -v` | 0.23 / 0.11 / 0.33 | 0 | 全过（3 parser tests OK） |
| `icon-generation` / `icon-resources` / `icon-comparison` | 10 档生成、资源探针、SVG vs 批准 ICO 对比 | 0.12 / 0.05 / 0.39 | 0 | 资源 ID 1 十档 PASS；未覆写 `resources/app.ico` |
| `preview-paths` | `test-resolve-preview.ps1 -Scratch ...` | 0.75 | 0 | PASS |

- **逐名核对（`W/run-final-3/independent-audit.json`）**：对比 `W/run-plain/plain-tests.json`，核心 52 项、应用 243 项及 6 项忽略（`device::test_device` 及 5 项应用忽略）**0 缺失、0 变更**，仅新增精确 14 项 `round5_`。
- **CI 核查**：`.github/workflows/tidelink-windows.yml` 运行 `cargo test --lib --bin drcom4scut-Setup --bin uninstall --features offline-tests` 与 `cargo test --release --lib`，已自动涵盖本轮全部新增 `round5_` 测试（未触发远端 CI）。

### 两组长测与资源采样（Release 离线宿主，`python -O` 独立复算，显式 `ValueError` 检查）

| 批次 | 日志字节 / SHA-256 | 行数 / 样本 | normal `stop_ms` (n/p50/p95/max) | fault `stop_ms` (n/p50/p95/max) | recovery | `BlockedOpen` | 句柄区间 / 线程区间 | 唤醒中位 (ready/fallback) |
|---|---|---|---|---|---|---|---|---|
| `session-100` | 24,875 / `64722ff9...` | 113 / 114 | 100 / **61 / 62 / 72** | 12 / 10 / 62 / 3010 | 1 / 62 | 3010 ms | 76–77 / 1–4 | 9.0 / 2.0 |
| `faults-4` R1 | 13,325 / `678af3e8...` | 56 / 57 | 1 / 61 / 61 / 61 | 12 / 10 / 61 / 3010 | 1 / 62 | 3010 ms | 76–77 / 4–4 | 9 / 2 |
| `faults-4` R2 | 同上 | 同上 | 1 / 51 / 51 / 51 | 12 / 10 / 61 / 3020 | 1 / 61 | 3020 ms | 77–77 / 1–4 | 10 / 1 |
| `faults-4` R3 | 同上 | 同上 | 1 / 51 / 51 / 51 | 12 / 10 / 62 / 3010 | 1 / 61 | 3010 ms | 77–77 / 1–1 | 9 / 2 |
| `faults-4` R4 | 同上 | 同上 | 1 / 51 / 51 / 51 | 12 / 10 / 61 / 3010 | 1 / 62 | 3010 ms | 77–77 / 1–1 | 9 / 2 |

- 全部正常停止均远小于 3000 ms，`BlockedOpen` 均 ≥ 3000 ms，`endpoints=0`，合成凭据哨兵命中 0；首轮 `LogUnwritable` 后句柄 76→77，在 R2–R4 稳定于 77 不累积（私有提交 `session-100`: 884,736→1,388,544 B；工作集 5,722,112→7,356,416 B）。
- 独立解析器在 `python -O` 下拒收全部 6 类负例：`missing_row`、`dup_row`、`bad_endpoints`、`bad_blocked`、`wrong_p50`、`zero_rows`。
- 图标逐帧对比（`check-icon.py`，批准 `resources/app.ico` 未改写）：16px 差异 204/256、20px 302/400、24px 397/576、32px 647/1024、40px 856/1600、48px 1149/2304、64px 1906/4096、96px 3209/9216、128px 6066/16384、256px 16113/65536（与既往渲染基线预期一致）。

---

## 6. 独立生产构建与六项本地候选（§9.3，`W/prod-logs/`）

在全新默认特性 `W/prod-target/`、`W/payload-delivery/`、`W/release-delivery/`（清空测试/覆盖变量，未用 `-UpdateUnversioned`）下构建与校验，全部 exit 0：

- `setup-package` (155.30s)、`portable-package` (0.73s)、`native-verification` (0.59s)、`negative-cases` (10.92s，**12/12 PASS**)、`optimized-negatives` (9.34s，**12/12 PASS**)、`historical-source-verifier` (12.55s，0.4.1 的 **225 个 Git blob** + 5 负例 PASS，**不冒充 0.4.2 源码包验证**)。
- 末尾 Git 检查：`git -c core.whitespace=cr-at-eol diff --check`（exit 0，无输出）、`git diff --cached --stat`（exit 0，暂存区空）、`git check-ignore -v handoff.md`（exit 0，`.git/info/exclude:9:/handoff.md`）。

| 候选绝对路径 | 字节 | SHA-256 |
|---|---:|---|
| `C:\Users\huzhe\AppData\Local\Temp\tl5-4e7c97bb\release-delivery\TideLink-0.4.2.exe` | 3,789,312 | `4dd1d056e878fcb1204051ca95a8f3f87a84701c1d8324065f3dfbb0463837c5` |
| `C:\Users\huzhe\AppData\Local\Temp\tl5-4e7c97bb\release-delivery\setup\TideLink-Setup-0.4.2.exe` | 9,032,704 | `daa1180564abd523ad5678687d860076cac33ee4085d489438ca2eb632433b07` |
| `C:\Users\huzhe\AppData\Local\Temp\tl5-4e7c97bb\release-delivery\TideLink-Portable-0.4.2-win-x64.zip` | 1,887,103 | `b496142a32d14c380a95ed6cdb1dab7b083fd4d9e754cced22faa7233c668c23` |
| `C:\Users\huzhe\AppData\Local\Temp\tl5-4e7c97bb\release-delivery\SHA256SUMS-native-0.4.2.txt` | 284 | `fc01ce23d1532ae98bccd383baffb90a9aa86643937d582219e76f02c38087c2` |
| `C:\Users\huzhe\AppData\Local\Temp\tl5-4e7c97bb\payload-delivery\drcom4scutGUI.exe` | 3,789,312 | `4dd1d056e878fcb1204051ca95a8f3f87a84701c1d8324065f3dfbb0463837c5` |
| `C:\Users\huzhe\AppData\Local\Temp\tl5-4e7c97bb\payload-delivery\uninstall.exe` | 2,366,464 | `df0d7bedc5ccef8ca073fb3f47dc13827bbfc6c776df5ff152744673582576cb` |

- **逐项一致性与 PE 检查**：`GUI` 外发件、载荷件、`prod-target` 原件与 Portable ZIP 唯一入口字节完全一致；`Setup` 内嵌 `GUI` 与 `uninstall.exe` 各 **1 次**；三 PE 均 AMD64、`0.4.2.0`、PerMonitorV2、10 档批准图标、系统字体/许可/导入正确、无独立认证核心；Manifest 权限 GUI 为 `requireAdministrator`、Setup/卸载为 `asInvoker`。
- **测试哨兵扫描（ASCII + UTF-16LE）**：对三个 PE 扫描 `review_only_`、`round5_`、`round4_`、`round3_`、`TIDELINK_ROUND4_CHILD`、`TIDELINK_ROUND2_ENTRY_ROOT`、`r2_source`、`mock-registration`、`FOREIGN-CONTENT`、`EmptyTestObserver`、`test_phase`、`entry-before-write`、`cleanup-after-old`、`cleanup-before-last`、`before-final-mark` 共 15 项，命中数均为 **0**。

---

## 7. 源码差异与逐字节重放校验

以 `W/before/`（274 项）为基准生成 `W/round5-changes.csv`、`W/round5-new-files.csv`、`W/round5.diff`（**289,710 字节，SHA-256 `190f46df15520202d002c4b281daab1f98af8a94544271066c57d738fed0a8c5`**，不含本报告本身；本报告另记于 `W/report.csv`）：

- **未变**：266 项；**缺失**：0 项；**修改**：8 项（7 个源码/测试文件 + `handoff.md`）；**新增**：2 项。
- **独立重放**：从 `W/before/` 复制到无 `.git`、无重解析点的 `W/byte-replay/`，执行 `git -c core.autocrlf=false -c core.whitespace=cr-at-eol apply --whitespace=error --check W/round5.diff`（exit 0）并实际应用后，**276/276 文件大小与 SHA-256 逐字节完全一致**。

| 文件 | 状态 | 前字节 / SHA-256 | 后字节 / SHA-256 |
|---|---|---|---|
| `drcom4scut-rs/src/install/flow.rs` | modified | 111,777 / `3c567d7c...` | 138,042 / `32557ab1...` |
| `drcom4scut-rs/src/install/transaction.rs` | modified | 143,050 / `739a1533...` | 155,623 / `bdcb5cb7...` |
| `drcom4scut-rs/src/install/transaction/lifecycle.rs` | modified | 13,494 / `50c83044...` | 50,897 / `4edb2374...` |
| `drcom4scut-rs/src/install/registry.rs` | modified | 23,375 / `08077081...` | 31,642 / `b3d600ac...` |
| `drcom4scut-rs/src/install/shortcuts.rs` | modified | 10,783 / `0a4e9b7d...` | 17,117 / `90e6e560...` |
| `drcom4scut-rs/src/install/flow/tests/round4.rs` | modified | 13,839 / `d9c3524e...` | 18,278 / `67ce3a30...` |
| `drcom4scut-rs/src/install/transaction/tests/round4.rs` | modified | 36,268 / `cf0b5b93...` | 37,195 / `87f3ace1...` |
| `handoff.md` | modified | 11,241 / `5720d835...` | 12,065 / `47b1728d...` |
| `drcom4scut-rs/src/install/flow/tests/round5.rs` | added | — | 60,960 / `f1ba230d...` |
| `drcom4scut-rs/src/install/transaction/tests/round5.rs` | added | — | 30,216 / `02a87b08...` |

**模块依赖**：`A/B/C` 共用 `lifecycle.rs`（`EntryState`、`RollbackPlan`、`EntryGuards`）、`transaction.rs`（`EntryObserver`、`finish`/`cleanup`/`rollback` 守卫）与 `flow.rs`（`EntryActionPlan`、`EntryBackend`、`SnapshotObserver`）；`D` 共用 `transaction.rs` 的 `delete_verified_strict` 与 `lifecycle.rs` 的 `LegacyInventory`；均未改动认证核心、UI、统计、图标或依赖。

---

## 8. S5-07 未验证边界与回退要求

- **S5-07 隔离 VM 实机验收（未授权/未执行）**：真实管理员/标准用户/跨账号、真实 64 位 HKLM 视图、真实 NTFS ACL、公共与用户桌面/开始菜单快捷方式、200/201 路径边界真实系统调用、真实驱动缓存失败与重试、UAC/重启、交互桌面托盘/DPI/100 次窗口收放/Explorer 重建、物理双网卡出口（EAP/DNS/UDP/Logoff）、校园网心跳与夜间等待、历史 10022 定位、真实硬断电、远端 CI、最终提交、源码包、签名、标签与发布均未执行。
- **回退要求**：
  - **开发回退**：仅经用户确认后按 `W/round5.diff` 逆向操作并对照 `W/before/`，禁止对未提交工作树执行 `git clean/reset/restore`。
  - **现场回退**：若任何测试机或未来环境存在 `entry-state.json`、`format=4` 未决事务、`pending` 目录或 `stateVersion=2` 数据，**禁止**用不认识它们的旧版安装器覆盖、删除 `pending` 目录或清理用户数据；应先完整保全事务目录与用户数据，使用匹配的第五轮或更新维护工具核查处理。
- **退回条件核查**：本轮无“入口不一致却成功/清最后证据”、“提交后降级”、“未写动作被补偿”、“缺 undo 先写入口/翻身份”、“陌生对象被删”、“一刀切禁正常恢复”、“重启扩权”、“零匹配/删用例/候选失配”情形；但因尚待独立复审与 `S5-07` 授权实机验收，**禁止正式发布**。
