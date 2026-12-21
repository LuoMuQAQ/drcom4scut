# TideLink 0.4.2 Windows x64 第八轮定向修复实施报告

**当前状态：第八轮本地候选，待独立复审及授权实机验收，禁止正式发布。**

- **基线检查点**：`main` @ `43402149966784cf2498b1b31c120a23e49bdb99`（`feat(windows): checkpoint TideLink 0.4.2 through round 7`，开发检查点，非发布版）
- **版本与品牌**：继续保持 `0.4.2`、`TideLink`；安装身份与升级兼容契约不变（`PRODUCT_ID=drcom4scutGUI`、`stateVersion=2`、`drcom4scutGUI.exe`、`uninstall.exe`、`installId`、`originSid`、原卸载登记子键、用户数据目录及 DPAPI 熵）
- **本轮任务书**：`docs/SOL_TIDELINK_0.4.2_ROUND8.md`（未修改、未纳入 `round8.diff`）
- **本轮独立证据根 `W8`**：`C:\Users\huzhe\AppData\Local\Temp\tl8-0c826aa4`
- **统一设计定稿**：`W8/transaction-design-round8.md`（SHA-256：`4256bdcdaf36fa392199969bb1d9669584c44edde0b40b7be1a52d8e5b66102c`，先于生产代码修改完成）
- **隔离声明**：未提交、未推送、未打标签、未签名、未发布、未触发 CI；未启动/停止本机现用客户端，未运行正式 GUI/Setup/卸载器/交互预览，未操作真实 HKLM、快捷方式、用户配置、驱动、网卡、路由或 DNS；历史证据目录（`tl5-4e7c97bb`、`tl6-956496f6`、`tl7-ac9aa2f9`、`tlr5.XVPRQn`、`tlr6.yERPGU`、`tlr7.R7REV`）及原有未跟踪资料（`docs/SOL_SINGLE_PROCESS_0.4.0.md`、`docs/SOL_TIDELINK_0.4.2_ROUND7.md`、`docs/SOL_TIDELINK_0.4.2_ROUND8.md`、`docs/logo-concepts/`、`docs/logo-exploration/`、`handoff.md`）均原样保留或仅更新交接当前区（未进入 `round8.diff`）。

---

## 一、第七轮复审证据核验与红测复现

### 1.1 `P7` 归档核验（`C:\Users\huzhe\AppData\Local\Temp\tlr7.R7REV`）

- `SHA256-reviewed.txt`（397 份归档文件）：逐项校验 **`ok=397 bad=0 total_lines=397`**（`W8/logs/p7-archive-verify.log`）
- 4 份关键文件摘要与任务书完全一致（`W8/initial/p7-key-hashes.txt`）：
  - `SHA256-reviewed.txt`：`78a8b568fa3f8e04aaee9f3455b8a6ee6313697cbab0a2dc8afa674f6f01914b`
  - `review-only.diff`：`76b6eec569d9d27198a74eaa78206249514344ce62ef70deb836c0d09ee3f0c3`
  - `fixtures/r2_source.rs`：`5a6d7ad96594dd4f6d02ad38e55160da4cf8cff04237ba8258ec408b78c8fd4a`
  - `README.md`：`c7740a052a546d5fa4a99379fdcfadc1514ab6d925284a4b121bae0bf625c5d0`

### 1.2 基线探针重放（`W8/probe7-baseline/src`，无 `.git` 隔离副本）

- 重放 `P7/review-only.diff` + 经哈希核验的 `fixtures/r2_source.rs`，仅筛选 `review7_only_`：
- **修复前基线**（`W8/logs/probe7-baseline-run.log`，退出码 `101`）：`1 passed; 3 failed; 295 filtered out; finished in 56.73s`；18 组独立磁盘现场中 11 组对照全部通过、7 组故障全部命中目标断言（`R7-A` 3 组、`R7-B` 2 组、`R7-C` 2 组，非编译或环境错误）。
- **正式工作树红测**（`W8/red.diff` `117,152` 字节，SHA-256 `69ee4acbe41f1ea5f2e5f1a7e98c4b3508e50afe9a899c82345a98b9373c7fcf`；`W8/red/round8-red.log`，退出码 `101`）：修复前红测 `1 passed; 12 failed; 284 filtered out; finished in 25.69s`（唯一通过项为 `round8_s802_before_final_mark_pins_block_swap` 既有句柄保护基线）。
- 注：`P7/review-only.diff` 与 `r2_source.rs` 仅用于仓库外隔离副本，未进入正式工作树或生产构建。

---

## 二、S8-01～S8-03 根因、修复与设计边界

| 编号 / 复审项 | 根因与修复要点 | 主要涉及文件 |
| --- | --- | --- |
| **S8-01 / R7-A**<br>活动格式 2 回滚单见证重启闭环 | 明确 `legacy-state.json` 是“变更前冻结快照”而非“终态日志”。在 `lifecycle::validate_sole_witness_structure` 中建立唯一合法单见证方向矩阵：`.tidelink-cleaning-committed-<id>` 仅接受 `committed == Some(true) && rolled_back != Some(true)`；`.tidelink-cleaning-rolled-back-<id>` 要求 `committed == Some(false)`，允许 `rolled_back == Some(true)`（历史已回滚）**或** `Some(false)`（活动旧事务经本版回滚进入清理）。新增 `lifecycle::verify_sole_witness_disk` 在加载与清理阶段对全部 6 个 `witness.targets` 做哈希与对象身份（`Original -> adopted.id`、`AppliedNew/Absent -> old/<rel>.id`、新装回滚缺席）核验及新装根目录清洁校验（兼容已存在的纯空目录且拒绝链上重解析点与任何文件/非空目录，不越权删除 `dest` 根目录）；反伪造半回滚（未回滚文件即误改名为 cleaning 目录）直接在 `load_pending` 拒绝并保留 `legacy-state.json`。同步在 `verify_recovery()` 中为真实 R2 部分应用升级（`format == 2`、`previous.is_some()`、`files_started`、`!committed`、完整 6 项 `manifest`、未记录目标存在且未消费 `new/<rel>` 完整）放行合法部分前缀，使真实 R2 部分升级回滚与单见证重启均能收敛。 | `transaction.rs`<br>`transaction/lifecycle.rs` |
| **S8-02 / R7-B**<br>提交前快捷方式对象身份闭环与精确捕获 | **1. 消除二次读取捕获窗口**：`EntryBackend::apply_step_with_id` 返回 `Result<Option<transaction::ObjectId>, String>`（默认实现委托 `apply_step(...).map(|_| None)` 兼容历史探针），`RealEntryBackend` 对 `LinkWrite(i)` 直接返回 `shortcuts::replace_link_if_identity(...)` 产出的 `Ok(Some(new_id))`；`execute_entry_plan` 交叉校验 `returned_id == link_ids_after[i]`，不符立即拒绝记账并保留现场。<br>**2. 执行期持续复核**：`execute_entry_plan` 在每个 `idx > 0` 步骤武装前以及全部步骤结束后、`mark_entry_written` 之前，对已完成前缀调用 `check_written_link_ids(..., require_recorded=true)`，检测到同字节换对象立即停止后续步骤且不标记 `Written`。<br>**3. 提交前唯一防线**：`SnapshotObserver::verify(EntryExpectation::Updated)` 在 `tx.modern()` 且 `tx.load_entry_state()?` 返回 `Some(es)` 时强制执行 `check_written_link_ids(&plan, &entries, &link_ids, &es, plan.steps.len(), true)?`，覆盖 `complete_entries` 与 `finish`（持有 `_link_pins` 之后、`intent.seal -> committed.seal` 唯一提交点之前）；拦截时绝不发布 `committed.seal`、绝不置 `committed = true`、绝不删除 v1 `old_core`、完整保留外部替换对象与待恢复事务材料。清理阶段删去 `entry-state.json` 后 `load_entry_state()` 对终态清理合法返回 `Ok(None)`，与 `final-entry-check` 完全自洽；覆盖型 `LinkWrite` 与 `LinkRemove` 四阶段对称。 | `flow.rs` |
| **S8-03 / R7-C**<br>单见证结构不变量、未变更目标核验与非空残留区分 | **1. 修正 `needs_snapshot()`**：单见证（`self.legacy.is_some()`）不再因 `residue == true` 静默跳过入口核验；凡 `files_started || !changes.is_empty() || entries_started || committed` 一律返回 `true`，仅真正空残留（`is_empty_residue()`）或非活动最小见证可返回 `false`。<br>**2. 完整结构自洽校验（`validate_sole_witness_structure`）**：强制 `format == 1`、`journal_id == journal.id`、`targets.len() == 6` 且路径顺序严格匹配 `MANAGED_FILES`、`changed` 与 `LegacyTargetState::Unchanged` 严格对应；已提交时要求 `next.is_some()`、`files_started/entries_started/entries_completed == Some(true)`、6 项全 `changed == true`、有效 64 位 `new_hash`、`old_hash.is_some() == previous.is_some()`、`state != Absent` 且 `adopted` 存在且哈希等于 `new_hash`；回滚时禁止新装带 `old_hash`、禁止 `files_started == Some(false)` 却含变更或 `entries_started == Some(true)`；`manifest` 仅允许空（仅非活动回滚）或严格 6 项有效 64 位摘要（拒绝长度 `1..=5` 与 `>6`）；凡活动或已提交要求有效 `data_sid` 与 `entries.is_some()`（且 `entries.evidence` 摘要/长度一致）；核验 `next`（`APP_VERSION`/`STATE_VERSION`/目录/`origin_sid`）与 `previous` 身份一致性。<br>**3. 加固单见证清理与部分目标保护（`protect_sole_witness_targets`）**：单见证与格式 < 3 清理统一按 `cont.witness.targets` 对 `dest` 根目录、全部存在目标（含 `changed == false` 未变更项，要求 `actual == t.adopted` 完整 `ObjectId+len+hash`）与 `entries.pin_links(self)` 持有 `FILE_SHARE_READ` 句柄，支持 0..6 项部分变更，并在删 `legacy-state.json` 前重新核验 `verify_sole_witness_disk` 与 `entries.verify(Terminal)`。 | `transaction.rs`<br>`transaction/lifecycle.rs` |

### 2.1 对设计细节与既有测试的说明

- **空目录兼容细化**：定稿 `W8/transaction-design-round8.md` 1.3 节最初写明新装回滚禁止根目录含空目录；实施时按任务书第六节第 2 条（“必要时兼容已存在的空目录约束，确保不误删用户数据”）在 `verify_sole_witness_disk` 中通过 `empty_dirs_only` 兼容纯空子目录（链上逐级 `check_path` 拒绝重解析点），同时对任何文件或非空子目录严格拒绝并保留现场（由 `S8-03-fresh-root-stray-rejected` / `repaired` 及真实 R2 新装回滚验证）。
- **已提交单见证 `adopted` 强约束**：终审收紧 `validate_sole_witness_structure`、`verify_sole_witness_disk` 与 `protect_sole_witness_targets`，要求已提交单见证的 6 项目标均具备与 `new_hash` 一致的 `adopted` 对象证据，消除“置 `adopted: null` 绕过已提交同字节换对象核验”的残余边界（新增 `S8-03-committed-sole-tamper-target-adopted-null` 覆盖）。
- **既有测试零删改**：完整保留第七轮全部 **343 项**既有测试函数名（0 删除、0 改名、0 既有测试文件修改），仅新增 `drcom4scut-rs/src/install/flow/tests/round8.rs`（8 项 `round8_`）与 `drcom4scut-rs/src/install/transaction/tests/round8.rs`（6 项 `round8_`），净增 **14 项**正式测试。

---

## 三、隔离重放对照（修复前 vs 修复后）

### 3.1 第七轮 4 个 `review7_only_` 探针（`W8/probe7-after/src`，未修改探针）

- 修复前基线（`W8/logs/probe7-baseline-run.log`，`56.73s`，exit `101`）：`1 passed; 3 failed; 295 filtered out`（18 组现场：11 对照通过，7 缺陷全命中）。
- 修复后重放（`W8/logs/probe7-after-run.log`，`64.55s`，exit **`0`**）：**`4 passed; 0 failed; 0 ignored; 309 filtered out; finished in 54.27s`**，全部 18 组独立磁盘现场转绿：
  - `review7_only_active_legacy_rollback_last_log_restart`：**ok**（`control-already-rolled`、`active-e1-upgrade`、`active-entries-started`、`active-fresh-install` 四变体全部收敛，`pending=false`）
  - `review7_only_precommit_link_id_swap_commits_and_bricks`：**ok**（`control-no-swap` 提交通过；`swap-at-entries-applied` 与 `swap-after-step0` 均在提交前拦截，`committed_seal=false`、`old_core_exists=true`、`pending=true`，外部替换快捷方式完整保留）
  - `review7_only_sole_witness_validation_bypass`：**ok**（`control-intact-drifted` 拒绝保留；`tampered-null-entries-only` 与 `tampered-empty-targets-and-null-entries` 均在 `load_pending` 即直接拒绝，`pending=true`）
  - `review7_only_additional_boundaries_controls`：**ok**（全部 8 组额外边界对照继续通过）

### 3.2 第六轮 `review6_only_` 与第五轮 `review_only_` 探针（零回归）

- `W8/probe6-after/src`（`W8/logs/probe6-after-run.log`，`59.05s`，exit `101`）：**5 passed; 2 failed; 309 filtered out**（与第七轮完全一致：仅 `review6_only_comp_restart_unpinned_evidence` 与 `review6_only_legacy_witness_sole_credential_restart` 两项因既有修复令原探针前提失效，零回归）。
- `W8/probe5-after/src`（`W8/logs/probe5-after-run.log`，`38.05s`，exit `101`）：**7 passed; 1 failed; 309 filtered out**（与第六/七轮完全一致：仅 `review_only_missing_state_before_first_write` 因目标持续句柄保护使注入器自身在 `round5.rs:1763` 命中 Windows `Os { code: 32 }`，零回归）。

### 3.3 真实 R2 扩展隔离兼容性套件（`W8/legacy8/src`）

- `W8/logs/legacy8-real-r2.log`（`54.44s`，exit **`0`**）：**`7 passed; 0 failed; 0 ignored; 309 filtered out; finished in 41.21s`**：
  - `legacy8_r2_active_rollback_sole_witness_restart ... ok`（覆盖真实 R2 活动 E1 六文件升级、活动 `entries_started=true`、活动六文件新装、部分应用 2/6 升级、已回滚对照及 `cleanup-before-last` 对照）
  - `legacy8_r2_last_log_drift_refuses_preserves_converges ... ok`（`cleanup-last-log` 发生 `DisplayVersion` 与快捷方式漂移拒绝保留、修复后收敛）
  - `legacy8_r2_forged_half_rollback_sole_witness_rejected ... ok`（真实 R2 升级/新装未回滚误改名反伪造，两次重载拒绝保留）
  - `legacy8_r2_real_sole_witness_tamper_rejected ... ok`（真实 R2 单见证 `entries: null`、`targets: []` + 畸形 `manifest` + 错 `journalId` + GUI 损坏等篡改拒绝保留）
  - `legacy8_r2_sole_witness_and_drift ... ok`、`legacy8_r2_entries_started_and_mark_restored ... ok`、`legacy8_r2_d1_d2_d3_no_regression ... ok`

---

## 四、全量离线回归、长稳冒烟与独立验证

工具链（`W8/logs/toolchain-final8.log`）：`rustc 1.100.0-nightly (f248f4038 2026-09-05)`，`x86_64-pc-windows-gnu`，`--locked --offline`，独立 `CARGO_TARGET_DIR`/`TEMP`/`TMP`/`LOCALAPPDATA`，清除了测试环境变量前缀。`W8/run-final8/exits.tsv` 全部 **25 个步骤一次全部 exit `0`**。

| 步骤 | 结果（退出码 `0`） | 耗时 | 原始日志（`W8/run-final8/`） |
| --- | --- | ---: | --- |
| `round8-serial-final` | **14 passed / 0 failed**（`W8/r8-evidence.jsonl` 82 条，覆盖 `S8-01`、`S8-02`、`S8-03`） | 89.81s | `round8-serial-final.log` |
| `round7-serial-final` | **10 passed / 0 failed**（`W8/r7-evidence.jsonl` 57 条） | 246.02s | `round7-serial-final.log` |
| `round6-serial-final` | **24 passed / 0 failed**（`W8/r6-evidence.jsonl` 189 条） | 697.48s | `round6-serial-final.log` |
| `round5-app` | **14 passed / 0 failed** | 543.50s | `round5-app.log` |
| `core-offline` | **52 passed / 0 failed / 1 ignored**（第七轮 53 项 0 缺失、0 新增） | 74.00s | `core-offline.log` |
| `app-offline` | GUI **295/0/3** + Setup **6/0/1** + uninstall **4/0/1**（合计 **357 passed / 6 ignored / 0 failed**；第七轮 343 项 0 缺失，净增 14 项 `round8_`） | 745.92s | `app-offline.log` |
| `core-round4` / `app-round4` | **7/0** / **17/0** | 6.16s / 121.45s | `core-round4.log` / `app-round4.log` |
| `core-round3` / `app-round3` | **4/0** / **15/0** | 0.47s / 173.09s | `core-round3.log` / `app-round3.log` |
| `core-default` / `core-library` | **45/0/1** / **45/0/1** | 9.08s / 20.88s | `core-default.log` / `core-library.log` |
| `app-default` | GUI **294/0/3** + Setup **6/0/1** + uninstall **4/0/1** | 689.80s | `app-default.log` |
| `app-release` | **294 passed / 0 failed / 3 ignored**（首跑一次通过） | 789.61s | `app-release.log` |
| `hosts` / `preview-build-only` | `session_smoke`、`icon_asset`、`ui_preview` 仅构建成功 | 30.11s / 34.75s | `hosts.log` / `preview-build-only.log` |
| `session-100` / `verify-100 (-O)` | 232 行，`endpoints=0`；正常 `100` 次 `61/62/72 ms`，故障 `12` 次（`10/62/3020 ms`），恢复 `61 ms`，句柄 `77→78`，私有提交 `0.97 MB → 1.21 MB` | 231.09s / 0.28s | `session-100.log` / `verify-100.log` |
| `faults-4` / `verify-4 (-O)` | 134 行，`endpoints=0`；四轮正常 `61/60/61/62 ms`，恢复 `61/62/62/62 ms`，句柄 `77→78 / 78 / 78 / 78` | 81.72s / 0.08s | `faults-4.log` / `verify-4.log` |
| `parser-tests (-O)` | `Ran 3 tests in 0.004s OK` | 0.31s | `parser-tests.err` |
| `icon-generation` / `icon-resources` / `icon-comparison` | 10 档（16–256 px）资源 ID 1 校验通过（与历史基准按预期有差异记录） | 0.09s / 0.03s / 0.39s | `icon-*.log` |
| `preview-paths` | 相对/绝对路径、空格、覆盖、缺失、旧副本共存全 PASS | 0.81s | `preview-paths.log` |

- **历史失败与重试记录（原样保留，未覆盖）**：
  - `W8/green/`：开发阶段分批绿测日志（捕获过测试夹具与 `protect_sole_witness_targets` 细节，逐步收敛至 14/14）。
  - `W8/logs/legacy8-retry{1,2,3}-runner.log`：真实 R2 部分应用 2/6 升级用例在首两轮暴露 `verify_recovery()` 对真实 R2 合法部分变更前缀的过度拒绝，已按统一不变量修复为 `legacy_partial_upgrade` 并在后续全量隔离套件中 7/7 一次通过。
  - `W8/run-final8-interrupted1/`：首轮全量链在执行到 `round7-serial-final` 途中因会话切换中断；终审收紧 `lifecycle.rs` 已提交单见证 `adopted` 强校验并修正 `round8` 测试未变更目标索引（`licenses/GPL-3.0.txt`）与字段标注后，重新归档中断日志并完整重跑了全部 4 组隔离套件与 25 步 `W8/run-final8/` 门禁（100% 一次通过）。
- **独立验证器（`python -O`）**：
  - `W8/structured-evidence.jsonl`：**328 条唯一记录**（`r6` 189 + `r7` 57 + `r8` 82），SHA-256 `af3a7130bce75d6a4d5b1935d1f74ff7ecba4505a53928c8252ec8a4a72bb52b`。
  - `W8/cases_manifest.json`（**46 行**，继承第七轮全部 43 组 + 新增 `S8-01`、`S8-02`、`S8-03`，SHA-256 `7a7cc7eaaa6d38cb0438327655bee1b089b14713b94ef89fc2f100bbba0dda65`）→ `W8/cases.csv`（46 行，SHA-256 `284181bce957b5a01553225860d0580e3a29018e024d188fe1c94b3c5a66e975`）。
  - `W8/validator-summary.json`：`{"cases": 46, "cases_pass": 46, "groups": ["S6-01", "S6-02", "S6-03", "S6-04", "S6-05", "S6-06-32MASK", "S7-01", "S7-02", "S7-03", "S7-04", "S7-05", "S7-06", "S7-07", "S8-01", "S8-02", "S8-03"], "log_ok_occurrences": 79, "log_tests_ok": 79, "records": 328, "scenarios": 46, "valid": true}`（exit `0`）。
  - `test_validator_negatives.py -O`（`W8/validator-negatives/negative-results.json`）：**`{"cases": 18, "all_rejected": true}`**（exit `0`，继承第七轮全部 15 项并新增 `missing_s8_tamper`、`s8_swap_did_not_stop_early`、`s8_wrong_group_borrowing` 3 项第八轮负例）。

---

## 五、全新默认特性生产候选包与源码重放

使用全新 `W8/prod-target8`、`W8/payload-delivery`、`W8/release-delivery`、`W8/prod-scratch`、`W8/prod-logs` 构建（未覆盖第五/六/七轮候选）：

| 交付文件（`W8/` 下） | 字节数 | SHA-256 |
| --- | ---: | --- |
| `release-delivery/TideLink-0.4.2.exe` | 3,789,312 | `f5694cc5d29ecbfbec74fae9d52a834a351a31382a4e67e2bd3a338b3f193c12` |
| `payload-delivery/drcom4scutGUI.exe` | 3,789,312 | `f5694cc5d29ecbfbec74fae9d52a834a351a31382a4e67e2bd3a338b3f193c12` |
| `payload-delivery/uninstall.exe` | 2,366,464 | `d16fefddf02d43d938303c690aba46967b89519c80c9eba461958fb1f739f1e0` |
| `release-delivery/setup/TideLink-Setup-0.4.2.exe` | 9,169,920 | `0e7105677fd0bbd0bea675e56f44258c3d8f6a0fa47d1f1f02876208950b1bc9` |
| `release-delivery/TideLink-Portable-0.4.2-win-x64.zip` | 1,887,102 | `54c3155c9d393a4aa5e561cb1ca106a630c0cdcabad726483a9bec186737694f` |
| `release-delivery/SHA256SUMS-native-0.4.2.txt` | 284 | `f1764722935b3bf8999a9fcaaa9ca944e93c3eca219f7e47c87f959ee91bbb6b` |

- **打包与审计（`W8/prod-logs/prod-audit.json`）**：全部 10 个步骤 exit `0`；GUI 三处及便携包内副本逐字节一致；便携包不含 `drcom4scut.exe`；Setup 内嵌 GUI 与卸载器各恰好 `1` 次；GUI/Setup/卸载器 41 项 ASCII + UTF-16LE 测试哨兵 **0 命中**（覆盖 `review7_only_`、`round8_`、`legacy8_`、`TIDELINK_R8_EVIDENCE`、`r8_emit`、`r8_tx_emit`、`R8Backend`、`R8TxObserver`、`R8_S801_`、`R8_S802_`、`R8_S803_`、`cleanup-before-witness-removed` 等）；`verify-native-release.py` PASS；普通与 `-O` 发行负例各 `12/12` PASS；历史源核验（`63b76f06e7c3a947d0b97e4e324148cca57883d9`，225 Git blobs + 5 反例）PASS。
- **变更与逐字节重放**：
  - `W8/before.csv`（255 文件）：SHA-256 `380e3dabd2f5a66d41cb491aaf0e03b8f40e0519764db83eab2f2ee20662028c`
  - `W8/round8.diff`（3 修改 + 2 新增，纯 LF，不含报告与既有未跟踪文档）：`160,038` 字节，SHA-256 `c4a5550525cb63c725bf94457d1fda64bcaad2e396927c0cbd8a271988c60c1d`
  - 在无 `.git` 全新副本 `W8/byte-replay8/` 上执行 `git -c core.autocrlf=false apply --whitespace=error --check`（exit `0`）并应用后：**`257/257` 文件逐字节完全一致**。
  - Git 检查：`diff --check`（`cr-at-eol`）exit `0`、暂存区空、`.git/info/exclude:9:/handoff.md` 有效。

---

## 六、未验证实机边界与回退说明

- **未授权/未执行的实机验收**：真实 Windows 安装/升级/卸载、HKLM 与真实 Shell COM `.lnk`、管理员 ACL 与 UAC、Npcap 驱动、交互桌面、物理双网卡、真实校园网 EAP/UDP 长期认证、休眠唤醒及硬断电；以上未验证项与代码签名、提交、推送、CI、正式发布均待用户另行授权。
- **回退方式**：当前所有改动均为未提交工作区变更（基线 `43402149966784cf2498b1b31c120a23e49bdb99`），且 `W8/before/` 保存了完整接手快照；若需回退，可在用户确认后按 `W8/round8-changes.csv` 反向应用 `W8/round8.diff` 或从 `W8/before/` 恢复，不得执行破坏性全局清理命令。
- **交接结论**：**第八轮本地候选，待独立复审及授权实机验收，禁止正式发布。**
