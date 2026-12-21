# TideLink 0.4.2 Windows x64 第七轮定向修复实施报告

**当前状态：第七轮本地候选，待独立复审及授权实机验收，禁止正式发布。**

- **基线检查点**：`main` @ `84cdb536feed96c93a7f4eb0f477b1108a111629`（`feat(windows): checkpoint TideLink 0.4.2 through round 6`）
- **版本与品牌**：继续保持 `0.4.2`、`TideLink`；安装身份与升级兼容契约不变（`PRODUCT_ID=drcom4scutGUI`、`stateVersion=2`、`drcom4scutGUI.exe`、`uninstall.exe`、`installId`、`originSid`、原卸载登记子键、用户数据目录及 DPAPI 熵）
- **本轮任务书**：`docs/SOL_TIDELINK_0.4.2_ROUND7.md`（未修改、未纳入 `round7.diff`）
- **本轮独立证据根 `W7`**：`C:\Users\huzhe\AppData\Local\Temp\tl7-ac9aa2f9`
- **统一设计定稿**：`W7/transaction-design-round7.md`（SHA-256：`c3615d3520ef44786a5c1fae0a26181760181cf13e9fcb7f1f4d158934892fde`，先于生产代码修改完成）
- **隔离声明**：未提交、未推送、未打标签、未签名、未发布、未触发 CI；未启动/停止本机现用客户端，未运行正式 GUI/Setup/卸载器/交互预览，未操作真实 HKLM、快捷方式、用户配置、驱动、网卡、路由或 DNS；历史证据目录（`tl5-4e7c97bb`、`tl6-956496f6`、`tlr5.XVPRQn`、`tlr6.yERPGU`）及原有未跟踪资料（`docs/SOL_SINGLE_PROCESS_0.4.0.md`、`docs/SOL_TIDELINK_0.4.2_ROUND7.md`、`docs/logo-concepts/`、`docs/logo-exploration/`、`handoff.md`）均原样保留或仅更新交接当前区（未进入 `round7.diff`）。

---

## 一、第六轮复审证据核验与红测复现

### 1.1 `P6` 归档核验（`C:\Users\huzhe\AppData\Local\Temp\tlr6.yERPGU`）

- `SHA256-reviewed.txt`（413 份归档文件）：逐项校验 **`ok=413 bad=0 total_lines=413`**（`W7/logs/p6-archive-verify.log`）
- 4 份关键文件摘要与任务书完全一致（`W7/initial/p6-key-hashes.txt`）：
  - `SHA256-reviewed.txt`：`3b355bc4bae17abc93900aa4281a9f8eb55c3b2c4a5e0d9f60446e61f0c08c14`
  - `review-only.diff`：`c7bca6ed38699e61ad119e629fe7af555a8e04c5d451633fadd85e011bcbd43a`
  - `fixtures/r2_source.rs`：`5a6d7ad96594dd4f6d02ad38e55160da4cf8cff04237ba8258ec408b78c8fd4a`
  - `README.md`：`4b5ac2a7ef9bb1b1e6dec7a62d3567bdbdbd6d3ba598ead157dec443da3658da`

### 1.2 基线探针重放（`W7/probe6/src`，无 `.git` 隔离副本）

- 重放 `P6/review-only.diff` + 经哈希核验的 `fixtures/r2_source.rs`，仅筛选 `review6_only_`：
- **修复前基线**（`W7/logs/probe6-baseline-run.log`，退出码 `101`）：`0 passed; 7 failed; 285 filtered out; finished in 69.75s`；6 组对照通过、16 组故障全部命中目标断言（非编译/环境错误）。
- **正式工作树红测**（`W7/red.diff` SHA-256 `54e6c335e919553a2d5f46a81cbe9b4370e0a2df317c6763078a6ffb8d7618eb`，`W7/red/round7-red.log`，退出码 `101`）：新增 10 项 `round7_` 测试在修复前为 `2 passed; 8 failed; 274 filtered out; finished in 59.75s`（`round7_interrupt_driver` 与 `round7_g_long_root_utf16_200_201_evidence` 为辅助/边界基线）。
- 注：`P6/review-only.diff` 与 `r2_source.rs` 仅用于仓库外隔离副本，未进入正式工作树或生产构建。

---

## 二、S7-01～S7-07 根因、修复与设计边界

| 编号 / 复审项 | 根因与修复要点 | 主要涉及文件 |
| --- | --- | --- |
| **S7-01 / R6-A**<br>格式 2 末日志重启与终态见证消费次序 | **A1**：`is_empty_residue()` 严格要求 `self.residue && self.journal.format != 0 && self.legacy.is_none() && !journal.json.exists() && !legacy-state.json.exists() && check_tree(&self.staging, &[]).is_ok()`；`committed_record_consumed()` 改为 `self.journal.committed && self.is_empty_residue()`。`LegacyWitness`（保持 `format: 1` 与 `deny_unknown_fields`）新增可选字段 `data_sid`、`manifest`、`previous`、`next`、`entries_started`、`entries_completed`、`files_started`、`committed`、`rolled_back`，并在单见证 `load_pending` 校验后还原到内存 `Journal`（同时从 `targets` 还原 `changes`），使真实 `SnapshotObserver`、`cleanup_rolled_back`、`cleanup_committed` 与 `install_package` 分支均可完成核验与清理；单见证 `cleanup` 删前再核对目标文件终态哈希。<br>**A2**：格式 2 `cleanup()` 在删除 `legacy-state.json` **之前**执行 `verify_legacy_remaining` 与 `entries.verify(self, EntryExpectation::Terminal)?`，并在 `ensure_legacy_witness(false)?` 后立即在 `legacy_witness.is_none()` 时调用 `persist_legacy()`，确保 `journal.json` 存续期即绑定 `legacy-state.json` 的 `ObjectId`（修复红测首轮 `green/round7-green-attempt1.log` 中 `replaced-id-with-journal` 发现的真实缺口）。 | `transaction.rs`<br>`transaction/lifecycle.rs` |
| **S7-02 / R6-B**<br>补偿重启持续句柄保护 `step_pins` | 新增 `ensure_step_pins(&mut self)` 与 `check_step_pins_held(&self)`：凡 `format == 4` 在 `apply_step`/`undo_step` 之前（无论首次武装还是重启续跑），`step_pins` 必须持有 `journal.json`、`checkpoint.json`、`entry-state.json` 三个 `FILE_SHARE_READ` 句柄且 `object_id` 与内存一致；移除 `start_entry_compensation` 与 `arm_undo_step` 中绕过锁获取的提前 `return Ok(())`，并在 `verify_step_preconditions` 内部强校验三句柄齐全与匹配。保护边界说明见 `W7/transaction-design-round7.md` 第 3 节（`_dir_pins` 持 `share_mode=3` 防止回滚目录改名/删除）。 | `transaction/lifecycle.rs`<br>`transaction.rs` |
| **S7-03 / R6-C**<br>逆向补偿武装歧义与快捷方式 `ObjectId` | **C1**：提升 `transaction::ObjectId` 与 `object_id` 为 `pub(in crate::install)` 并新增 `path_object_id`。`LinkSnapshot` 增加可选 `origId`（`#[serde(default, skip_serializing_if = "Option::is_none")]`），`EntryState` 增加可选 `linkIds: BTreeMap<usize, ObjectId>`；两者均保留 `#[serde(deny_unknown_fields)]`，确保旧读者 fail-closed 拒收而不误删。`shortcuts.rs` 新增 `replace_link_if_identity` 与 `remove_if_identity`（零 TOCTOU `share_mode(0)` + `FileDispositionInfo`）；`EntryBackend` 保留原 `apply_step`/`undo_step` 签名兼容探针并新增默认 `apply_step_with_id`/`undo_step_with_id`（`RealEntryBackend` 覆写）。`execute_entry_plan` 在 `LinkWrite` 后经单一 `FILE_SHARE_READ` 句柄捕获 `written_id` 并持久化到 `entry-state.json` 与双进度；`committed` 只读复核对旧记录不强制 `link_ids` 非空。<br>**C2**：对称收敛 `Compensating { undo_armed_step: Some(k) }`：`prefix == k` 可直接补记；`prefix == k + 1` 仅当步骤 `k` 为 `LinkWrite(i)` 且磁盘 `ObjectId == es.link_ids[&i]` 时允许安全重试撤销，`LinkRemove`、`RegSetField`、`RegCreateKey` 或 `ObjectId` 缺失/不符一律拒绝并保全现场（`pending=true`，0 额外动作）。 | `flow.rs`<br>`shortcuts.rs`<br>`transaction.rs`<br>`transaction/lifecycle.rs` |
| **S7-04 / R6-D**<br>格式 2 `entries_started=true` 原态恢复 | `verify_entry_prefix_authorized` 首行检查 `if !tx.modern()`：对于格式 2/3，使用 `entries.observe(&tx.dest)?` 校验完整原态且 `!tx.ambiguous_legacy()`，成立时直接返回 `Ok(0)` 而不要求不存在的 `planned` 字段；若入口已偏离则持续拒绝。`mark_entries_restored` 改为在修改 `self.journal.entries_restored = true` **之前**调用 `ensure_legacy_witness(true)?`（排查全部 `persist()` 调用点，仅此一处存在倒序）。 | `flow.rs`<br>`transaction.rs` |
| **S7-05 / R6-E**<br>格式 3 事务完整兼容 | 将 `terminal_entries` 的保留、`owned`/`entries_hash` 与 ACL 校验逻辑由 `format == 4` 扩展至 `format >= 3`；格式 3 `cleanup()` 在删任何成员/文件前（当 `journal.json` 与 `checkpoint.json` 完整且 `entries_hash` 存在）将 `terminal_entries` 写入双进度，重启续跑沿用该凭证直至删除 `checkpoint.json` 与空目录；缺失双进度或被篡改/替换时持续拒绝并保留现场；`format == 3` 的 `modern()` 仍为 `false`，未知格式仍拒绝保留。 | `transaction.rs`<br>`transaction/lifecycle.rs` |
| **S7-06 / R6-F**<br>终态分类与错误文案 | `InstallOutcomeKind` 新增 `RolledBackFinalEntryUnconfirmed`，与 `CommittedFinalEntryUnconfirmed` 明确区分；新增 `final_entry_status_note` 与 `committed_final_error_for`，按 `Transaction::has_pending` 实际结果输出文案：`pending == false` 说明“事务记录已清理，请核查系统入口状态”，`pending == true` 说明“已保留现场”；后续 GUI/CLI 门控对所有未确认错误保持 0 回调。 | `flow.rs` |
| **S7-07 / S6-06**<br>验收真实性与验证器收紧 | 重写 `X5-02` 为真实并发双故障（同时缺 `undo/licenses` + 外来字段 12）并验证 `dir-first` 与 `field-first` 两种解除顺序；`X5-04` 绑定真实 `S7-07-longroot-{200-commit,200-rollback,201-rejected}`（不再借用 `S6-05-`）；补齐 `RegCreateKey`（`existed: false -> true`）全 15 步生命周期、真同字节不同 `ObjectId`（`LinkWrite` 新建/覆盖、`LinkRemove` 及 `shortcuts.rs` 直测）、`bwd-before:0` 重启与新武装 `step 12` 的 18 组 OS 5/32 保护矩阵。`validate_round7.py` 与 `cases_manifest.json` 强化每行 `Evidence` 日志归属、`allowed_groups`/`allowed_scenarios` 与 `log_required` 强校验；`test_validator_negatives.py`（`python -O`）扩展到 15 项反例并全部拒绝。 | `flow/tests/round5.rs`<br>`flow/tests/round7.rs`<br>`transaction/tests/round7.rs`<br>`W7/validate_round7.py`<br>`W7/test_validator_negatives.py`<br>`W7/cases_manifest.json` |

### 2.1 显式声明：单末见证冷重启 `ObjectId` 边界

当 `journal.json` 仍存在时，`legacyWitness` 在 `journal.json` 内绑定 `legacy-state.json` 的 `ObjectId`（`replaced-id-with-journal` 冷启动即拒）。一旦 `journal.json` 已被合法删除且清理目录中仅剩唯一末文件 `legacy-state.json`，冷启动前磁盘上不再存在外部 `ObjectId` 锚点（与格式 4 末份 `checkpoint.json` 性质相同）。此时依赖恢复 ACL 防护非特权替换，并在 `load_pending` 核验 `staging_id`、`root_id`、`transaction_id`、`install_dir`、`data_sid`、`targets`、`entries` 摘要及终态标志，同时在加载后至删除前全程校验 `cont.witness_ev.id`（`replaced-id-after-load` 必拒）。

### 2.2 对既有测试文件的调整说明

保留第六轮全部 **333 项**既有测试函数名（0 删除、0 改名），仅因 S7-03 安全语义收敛与结构字段新增做如下必要调整：
- `drcom4scut-rs/src/install/flow/tests/round4.rs`：结构体字面量补 `orig_id: None`。
- `drcom4scut-rs/src/install/flow/tests/round5.rs`：结构体字面量补 `orig_id: None`；`C5-04` 按 S7-03 C2 收紧——`bwd-after:{0..13}` 与可凭 `ObjectId` 证明的 `bwd-before:0` 仍须以 28 动作完成，无法区分“未撤销”与“已撤销后外部同值写入/删除”的 `bwd-before:{1..13}` 改为断言拒绝、保全现场、0 额外动作且两次重载仍拒绝；`X5-02` 重写为双故障并发与双解除顺序验证。
- `drcom4scut-rs/src/install/flow/tests/round6.rs`：结构体字面量补 `orig_id: None`；同样按 S7-03 C2 收紧 `round6_c` 中不可证 `bwd-before:{1..13}` 预期，保留 `bwd-after:{0..13}` 与 `bwd-before:0` 完整恢复对照。

---

## 三、隔离重放对照（修复前 vs 修复后）

### 3.1 第六轮 7 个 `review6_only_` 探针（`W7/probe6-after/src`，未修改探针）

- 基线：`0 passed; 7 failed; 285 filtered out`（exit `101`）
- 修复后（`W7/logs/probe6-after-run.log`，`145.55s`，exit `101`）：**5 passed / 2 failed / 295 filtered out**：
  - `review6_only_comp_armed_external_same_value`：**ok**（step 0 无注入 `Ok`；step 0/2/13 注入均拒绝并保全，0 额外动作、`pending=true`）
  - `review6_only_format3_cleanup_bricks_on_entries`：**ok**（`rolled`、`committed`、`active` 三变体均 `Ok(())`、`pending=false`）
  - `review6_only_legacy_entries_started_recovery`：**ok**（`control`、`r2-no-planned`、`mark-restored-persist` 三变体均 `Ok(())`、`pending=false`）
  - `review6_only_outcome_classification_rolledback`：**ok**（`kind=RolledBackFinalEntryUnconfirmed`，`pending=false` 文案准确为“事务记录已清理，请核查系统入口状态”）
  - `review6_only_same_bytes_different_link_object`：**ok**（`replace_obj=false` `Ok`；`replace_obj=true` 拒绝并保留外来同字节文件，0 误删）
  - `review6_only_comp_restart_unpinned_evidence`：**原探针前提失效（预期）**：探针从 `bwd-before:13`（`RegSetField`）重启，现被 S7-03 C2 在执行前拒绝并保全现场（`0` 额外动作、`pending=true`），未进入探针步骤 12 钩子；重启保护句柄由正式测试 `round7_b_comp_restart_pins_and_registry_rejection` 完整覆盖（`bwd-before:0` 链接步 + 新武装 `step 12`，18/18 返回 OS 5/32）。
  - `review6_only_legacy_witness_sole_credential_restart`：**原探针前提失效（修复已生效）**：第 2390 行 `tx1.cleanup(&EmptyResidueObserver)` 按预期拒绝，随后第 2392 行真实 `cleanup_rolled_back(&mut tx2, &src)` 已成功收敛并删除清理目录（`pending=false`）；原探针第 2393 行强行执行 `tx3 = Transaction::load_pending(&d, true).unwrap().unwrap()` 命中 `None`。已回滚/已提交末日志重启与漂移保留均由 `round7_a` 及真实 R2 `legacy7_r2_sole_witness_and_drift` 完整验证通过。

### 3.2 第五轮 8 个 `review_only_` 探针（`W7/probe5-after/src`）

- `W7/logs/probe5-after-run.log`（`128.62s`，exit `101`）：**7 passed; 1 failed; 295 filtered out**（与第六轮完全一致）：仅 `review_only_missing_state_before_first_write` 因目标受持续句柄保护，注入器自身在 `round5.rs:1763` 被 Windows `Os { code: 32 }` 阻止，零回归。

### 3.3 真实 R2 隔离兼容性套件（`W7/legacy7/src`）

- `W7/logs/legacy7-real-r2.log`（`114.95s`，exit `0`）：**`3 passed; 0 failed; 295 filtered out; finished in 20.45s`**：
  - `legacy7_r2_d1_d2_d3_no_regression ... ok`
  - `legacy7_r2_entries_started_and_mark_restored ... ok`
  - `legacy7_r2_sole_witness_and_drift ... ok`

---

## 四、全量离线回归、长稳冒烟与独立验证

工具链（`W7/logs/toolchain-final7.log`）：`rustc 1.100.0-nightly (f248f4038 2026-09-05)`，`x86_64-pc-windows-gnu`，`--locked --offline`，独立 `CARGO_TARGET_DIR`/`TEMP`/`TMP`/`LOCALAPPDATA`，清除了测试环境变量前缀。

| 步骤 | 结果（退出码 `0`） | 耗时 | 原始日志（`W7/run-final7/`） |
| --- | --- | --- | --- |
| `core-offline` | **52 passed / 0 failed / 1 ignored**（第六轮 53 项 0 缺失、0 新增） | 67.78s | `core-offline.log` |
| `app-offline` | GUI **281/0/3** + Setup **6/0/1** + uninstall **4/0/1**（合计 **343 passed / 6 ignored / 0 failed**；第六轮 333 项 0 缺失，新增 10 项 `round7_`） | 679.05s | `app-offline.log` |
| `round7-serial-final2` | **10 passed / 0 failed**（`r7-evidence-final2.jsonl` 57 条，已将 `round7.rs:1282/1332` 硬编码 `observe` 改为实时 `observe(&d)`） | 332.56s | `round7-serial-final2.log` |
| `round6-serial-final` | **24 passed / 0 failed**（`r6-evidence.jsonl` 189 条） | 714.53s | `round6-serial-final.log` |
| `round5-app` | **14 passed / 0 failed**（含 `X5-02` `dir-first` 与 `field-first` 双跟踪行） | 497.88s | `round5-app.log` |
| `core-round4` / `app-round4` | **7/0** / **17/0** | 5.50s / 100.14s | `core-round4.log` / `app-round4.log` |
| `core-round3` / `app-round3` | **4/0** / **15/0** | 0.38s / 174.42s | `core-round3.log` / `app-round3.log` |
| `core-default` / `core-library` | **45/0/1** / **45/0/1** | 14.31s / 23.86s | `core-default.log` / `core-library.log` |
| `app-default` | GUI **280/0/3** + Setup **6/0/1** + uninstall **4/0/1** | 712.99s | `app-default.log` |
| `app-release-attempt2` | **280 passed / 0 failed / 3 ignored** | 720.81s | `app-release-attempt2.log` |
| `hosts` / `preview-build-only` | `session_smoke`、`icon_asset`、`ui_preview` 仅构建成功 | 35.95s / 35.23s | `hosts.log` / `preview-build-only.log` |
| `session-100` / `verify-100 (-O)` | 232 行，`endpoints=0`；正常 `100` 次 `61/62/63 ms`，故障 `12` 次，恢复 `62 ms`，句柄 `77→78`，私有提交 `1.01 MB → 1.37 MB` | 231.89s / 0.25s | `session-100.log` / `verify-100.log` |
| `faults-4` / `verify-4 (-O)` | 134 行，`endpoints=0`；四轮正常 `51/51/51/61 ms`，恢复 `62/61/62/62 ms`，句柄 `77→78 / 78 / 78 / 78` | 81.78s / 0.08s | `faults-4.log` / `verify-4.log` |
| `parser-tests (-O)` | `Ran 3 tests in 0.003s OK` | 0.31s | `parser-tests.err` |
| `icon-generation` / `icon-resources` / `icon-comparison` | 10 档（16–256 px）资源 ID 1 校验通过（与历史基准按预期有差异记录） | 0.08s / 0.05s / 0.42s | `icon-*.log` |
| `preview-paths` | 相对/绝对路径、空格、覆盖、缺失、旧副本共存全 PASS | 0.53s | `preview-paths.log` |

- **失败与重试记录（原样保留，未覆盖）**：
  - `W7/green/round7-green-attempt1.log`：首轮绿测 `7 passed; 3 failed`，其中 `round7_a` 捕获到 `cleanup()` 未在 `journal.json` 存续时持久化 `legacyWitness` 的真实缺陷（已修复），`round7_e`/`round7_f` 为测试夹具笔误。
  - `W7/run-final7/app-release-attempt1.{log,err}`（`exit 101`，749.48s）：并行 Release 测试中 `round7_a_legacy_sole_witness_restart_and_drift` 的 `committed=false` 对照在 `move_unoccupied(&self.staging, &cleaning)` 阶段偶发一次 `0x80070005`（`拒绝访问`）；逐行核查 `collect_legacy_initial`、`ensure_legacy_witness`、`persist_legacy`、`evidence`、`delete_verified_strict` 无句柄泄漏且 `tmp()` 均为独立 UUID，单独 Release 复跑（`16.19s`，exit `0`）与全量并行 `app-release-attempt2`（`280/0/3`，exit `0`）均未复现。
  - `W7/run-final7/round7-serial-final.log` 与 `W7/r7-evidence.jsonl`（attempt1）：被 `validate_round7.py -O` 检出 `round7.rs:1282` 一处硬编码 `"observe": [false, false]`，已改为实时 `observe(&d)` 并重跑为 `round7-serial-final2.log` 与 `r7-evidence-final2.jsonl`。
- **独立验证器（`python -O`）**：
  - `W7/structured-evidence.jsonl`：246 条唯一记录（`r6` 189 + `r7-final2` 57），SHA-256 `ed07e25e54e7d9b550b0c5310269c83c42345365f9cb6bbfad17f79b69a8f3cd`。
  - `W7/cases_manifest.json`（43 行，SHA-256 `4700f84a522dad3a66c0a7751e11e600116688fc2b8290cfc5aaf8e385153249`）→ `W7/cases.csv`（43 行，SHA-256 `ad052ec515d5b568e4d27a994d20c365465cccb94ce5e54938fedf71f769b047`）。
  - `W7/validator-summary.json`：`{"cases": 43, "cases_pass": 43, "log_ok_occurrences": 72, "log_tests_ok": 72, "records": 246, "scenarios": 34, "valid": true}`（exit `0`）。
  - `test_validator_negatives.py -O`：`{"cases": 15, "all_rejected": true}`（exit `0`，含日志归属错配、虚列 JSONL、借用无关分组等反例）。

---

## 五、全新默认特性生产候选包与源码重放

使用全新 `W7/prod-target7`、`W7/payload-delivery`、`W7/release-delivery`、`W7/prod-scratch`、`W7/prod-logs` 构建（未覆盖第五/六轮候选）：

| 交付文件（`W7/` 下） | 字节数 | SHA-256 |
| --- | ---: | --- |
| `release-delivery/TideLink-0.4.2.exe` | 3,789,312 | `fa810b668eb504b360566486bc2705b5ad218c7db66e2af3bd2a9b3fec39fd10` |
| `payload-delivery/drcom4scutGUI.exe` | 3,789,312 | `fa810b668eb504b360566486bc2705b5ad218c7db66e2af3bd2a9b3fec39fd10` |
| `payload-delivery/uninstall.exe` | 2,366,464 | `192e3b577cbf0056da0fd14a95f963120f9b55e06de4aaaac73ded0c96e06673` |
| `release-delivery/setup/TideLink-Setup-0.4.2.exe` | 9,157,120 | `8e11aac45bdcc065c533ad75a0be4cc1d4715772cc574ec34521f727ee88ea62` |
| `release-delivery/TideLink-Portable-0.4.2-win-x64.zip` | 1,887,101 | `c348faf6ca09215b9040e0a2cf01508ca39f8fb9fbe91116fd03885408789713` |
| `release-delivery/SHA256SUMS-native-0.4.2.txt` | 284 | `39df3e114011cab80301fefa66693be2fc23827156ddb95c7a255384fd74604b` |

- **打包与审计（`W7/prod-logs/prod-audit.json`）**：全部步骤 exit `0`；GUI 三处及便携包内副本逐字节一致；便携包不含 `drcom4scut.exe`；Setup 内嵌 GUI 与卸载器各恰好 `1` 次；GUI/Setup/卸载器 ASCII + UTF-16LE 测试哨兵 **0 命中**（已加入 `round7_`、`legacy7_`、`TIDELINK_R7_EVIDENCE`、`r7_emit`、`r7_fixture_entries`、`r7_registered_upgrade`、`review6_only_` 等）；`verify-native-release.py` PASS；普通与 `-O` 发行负例各 `12/12` PASS；历史源核验（`63b76f06e7c3a947d0b97e4e324148cca57883d9`，225 Git blobs + 5 反例）PASS。
- **变更与逐字节重放**：
  - `W7/before.csv`（252 文件）：SHA-256 `a497a0934222cb5de57e2444d3c147d2f9363a653841c460ea262b09c8d28f62`
  - `W7/round7.diff`（7 修改 + 2 新增，不含报告与既有未跟踪文档）：`172,992` 字节，SHA-256 `98efe2c128de7daa7b04fb1193a5061113943d777dfc186be0e486343fb5c0ff`
  - 在无 `.git` 全新副本 `W7/byte-replay7/` 上执行 `git apply --whitespace=error --check`（exit `0`）并应用后：**`254/254` 文件逐字节完全一致**。
  - Git 检查：`diff --check`（`cr-at-eol`）exit `0`、暂存区空、`.git/info/exclude:9:/handoff.md` 有效。

---

## 六、未验证实机边界与回退说明

- **未授权/未执行的实机验收**：真实 Windows 安装/升级/卸载、HKLM 与真实 Shell COM `.lnk`、管理员 ACL 与 UAC、Npcap 驱动、交互桌面、物理双网卡、真实校园网 EAP/UDP 长期认证、休眠唤醒及硬断电；以上未验证项与代码签名、提交、推送、CI、正式发布均待用户另行授权。
- **回退方式**：当前所有改动均为未提交工作区变更（基线 `84cdb536feed96c93a7f4eb0f477b1108a111629`），且 `W7/before/` 保存了完整接手快照；若需回退，可在用户确认后按 `W7/round7-changes.csv` 反向应用 `W7/round7.diff` 或从 `W7/before/` 恢复，不得执行破坏性全局清理命令。
- **交接结论**：**第七轮本地候选，待独立复审及授权实机验收，禁止正式发布。**
