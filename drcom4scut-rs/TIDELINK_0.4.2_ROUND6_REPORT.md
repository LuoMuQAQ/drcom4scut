# TideLink 0.4.2 Windows x64 第六轮定向修复报告

**结论：第六轮本地候选，待独立复审及授权实机验收，禁止正式发布。**

- 版本保持 `0.4.2`，名称保持 `TideLink`，工作分支 `main`，未提交、未推送、未打标签、未签名、未发布，未运行正式 GUI / Setup / 卸载器，也未启动、停止或修改本机正在运行的客户端、真实安装、驱动、网卡、路由或系统 DNS。
- 独立证据根 W：`C:\Users\huzhe\AppData\Local\Temp\tl6-956496f6`。本轮未修改独立复审证据根 P：`C:\Users\huzhe\AppData\Local\Temp\tlr5.XVPRQn`，也未覆盖第五轮证据根 `tl5-4e7c97bb`。
- 本轮只修改安装事务、其测试与测试证据；正常校园网认证协议、EAP/UDP 格式、心跳规则、NIC/网络恢复、WinSock 字节序、Win32 紧凑界面、图标、品牌、无关依赖、历史资源与发行目录均未改动。`PRODUCT_ID=drcom4scutGUI`、`stateVersion=2`、`drcom4scutGUI.exe`、`uninstall.exe`、`installId`、`originSid`、原卸载登记子键、用户数据目录和 DPAPI 熵契约保持不变。

## 1. Git 基线、接手快照与独立复审证据

- 接手基线：`git rev-parse HEAD = 8ed9ce2a9a5effacd53863fdedc31cbedf272557`，`main`，`git status -sb` 仅显示任务开始前已有的未跟踪文档 `docs/SOL_SINGLE_PROCESS_0.4.0.md`、`docs/logo-concepts/`、`docs/logo-exploration/`；三者在本轮全程原样保留且不在 `round6.diff` 中。
- 接手快照 `W/before/`：277 个普通文件，无 `.git`、无重解析点；`W/before.csv` 逐文件 bytes + SHA-256，SHA-256 `f8d23dab51fff10bb1078774ed2aa45c044e2d1de72626ae4e3557a7c6307f99`。`W/initial/` 保存接手 Git 状态、HEAD、log、diff、工具链、磁盘与环境记录共 14 文件。
- 独立复审证据 P：403 份归档证据逐项校验通过 403/403，见 `W/logs/p-archive-verify.log`；`SHA256-reviewed.txt` 自身、`review-only.diff` 与 `fixtures/r2_source.rs` 分别校验为任务书给定摘要（`71d554f0…62fb5`、`f0b267c3…c0cd4`、`5a6d7ad9…c8fd4a`）。
- 历史 `review-only.diff` 只在无 `.git`、无重解析点的可丢弃副本中重放，从未应用到正式工作树；历史 `r2_source.rs` 仅存在于原样副本 `W/probe/`、历史探针副本和 `W/legacy6/` 隔离副本，未进入正式测试树或生产构建。正式回归测试重新实现了等价故障语义。
- 独立探针原始基线：8 个父测试，1 passed / 7 failed、261 filtered out、退出码 101，21 组独立磁盘现场（P `results/00–20` 与 `evidence-run.log`）。原始日志保留在 `W/logs/probe-run.log`、`W/probe-exit.tsv` 与 `W/logs/probe-apply.log`。

## 2. R5-A～R5-E 逐项修复情况

| 复审项 | 根因 | 本轮修复（生产代码） | 验证结果 |
| --- | --- | --- | --- |
| **R5-A / S6-01 最终成功边界**（P0） | 清理最后一个 checkpoint 已消费后，`install_files_frozen_inner` 仍直接返回 Ok；内存冻结见证未在成功返回前再核对登记/快捷方式/正式目标，调用方也可能继续运行驱动/迁移/启动回调 | `flow.rs` 新增 `InstallOutcomeKind`、`classify_install_result/message`、`verify_final_registration`、`verify_committed_formal_targets`、`final_committed_disk_check`、`cleanup_rolled_back`、`committed_final_error`、`FollowUpCounts`、`run_gui_worker_followups`、`run_cli_launch`、`verify_driver_only_preflight`；`setup.rs` 与 `cli.rs` 改用共享门控；已提交后清理/复核失败保留现场并返回“新版已提交需核查”，不伪造 pending、不降级为未提交；最后一个日志已合法消费后仍以内存冻结见证复核 | 4 个 timing × 5 类最终复核故障（version/type/missing/publisher/read-failure）均拒绝并保全；成功对照、立即回滚对照、重启后已提交/已回滚清理边界、后续回调门控均通过；`cases` S6-01 记录见 `W/structured-evidence.jsonl` |
| **R5-B / S6-03 验证结果有效期与持续保护**（P1） | 授权/验证与真正调用之间存在窗口；正式调用前未持续持有动作状态、双进度对象与逆向槽位保护，外部可移走 `entry-state.json`、占据 `undo/licenses` 或改进度后再发生入口写入 | `flow.rs` 入口/补偿流程在每条动作武装后调用 `verify_step_preconditions`；`transaction/lifecycle.rs` 新增 `pin_entry_evidence` 与 `step_pins`，在 `entry-state.json` 创建后及每次状态交接（先验证删除旧对象、无替换发布新对象、同步双进度）后重新固定，持有到本步完成；交接窗口由测试点精确覆盖；补偿方向同样复核 | 18 个逆向槽位场景（3 timing × 6 托管文件）均在首个入口副作用前阻断（0 动作、pending=true、外物保留）；18 个动作/进度保护窗口（2 timing × 3 对象 × rename/delete/write）均由 Windows OS 5/32 拒绝注入，原对象 ObjectId/bytes 不变、正常流程完成 14 动作；15 个交接窗口全部覆盖；原 `review_only_undo_slot_before_first_write` 通过 |
| **R5-C / S6-02 动作归属与误补偿**（P1） | `Writing{armed=k}` 且实际已出现 `prefix=k+1` 时，本事务“已写入但未记账”和外部写入相同合法值不可区分；旧实现按合法前缀/armed 推断所有权并自动撤销，会删除外部对象或字段 | `flow.rs` 在 `execute_entry_plan`/`compensate_entry_plan` 前后调用 `verify_step_preconditions`，`verify_entry_prefix_authorized` 规定 `Writing` 只有在 `prefix == completed == armed` 时才拥有自动补偿权；`prefix == armed+1` 视为未确认，禁止自动撤销、禁止继续后续步骤，保全现场并返回明确错误；已确认前缀（`prefix=armed=completed`）仍可自动补偿 | 14 步计划自动枚举 28 个 armed 场景（每步 inject=false 正常补偿 `step` 正 + `step` 逆；inject=true 拒绝且原值保留）、14 个 API 成功未记账场景（`step+1` 正动作、0 逆动作、两次重载拒绝）、14 个前置失败 clean rollback 场景、28 个逆序中断续跑场景（总 28）全部通过；原 `review_only_armed_but_unwritten` 通过 |
| **R5-D / S6-04 旧格式陌生对象覆盖与重载认领**（P1） | 格式 2 旧写者发布 journal 使用 `REPLACE_EXISTING`，清理按名称删除并在重载时从当前磁盘重建可删清单；新读者只在内存持有清单，重载后会同摘要/同名追认新对象 | `transaction/lifecycle.rs` 引入不可变兼容见证 `legacy-state.json`（`LegacyWitness`/`LegacyContinuity`）、`attach_legacy_continuity`、`ensure_legacy_witness`、`verify_legacy_continuity`、`persist_legacy`、`legacy_inventory_from_witness`、`verify_legacy_undo_dir`；日志发布改为严格验证旧对象后 `delete_verified_strict` + `move_unoccupied`，禁止覆盖；清理/重载只删除见证中 ObjectId+hash+len 一致的对象，迟到目录或同内容新对象一律保留；旧读者遇见证文件按未知对象拒绝加载 | D1 外来主日志/发布窗口、D2 迟到 `new/licenses`、D3 同字节不同 ObjectId 替换、硬链接/同名目录冲突、见证创建拒绝及发布中断、部分消费后重复恢复全部通过；原 `review_only_real_legacy_original_controls`、`review_only_real_legacy_publish_collision`、`review_only_real_legacy_retry_inventory` 通过 |
| **R5-E / S6-05 真实格式 2 完整升级兼容**（P1） | 旧格式没有 `owned`/`before`/`entry-state`/`terminal_entries`；回滚保护却要求新字段，清理在最后一次入口复核前就消费了唯一 `entries.json`，导致真实格式 2 完整升级/已回滚清理永久卡死 | `transaction/lifecycle.rs` 按格式分派：`pin_rollback_dirs` 对 `format < 3` 不索取旧格式不存在的 `owned`，新增 `rollback_legacy_files` 使用见证中的承接资格边界/旧副本身份/undo 目录身份先全量预检再移动；清理保留捕获的入口快照到最后一个入口复核完成；格式 0 仅严格清理空残留；未知格式拒绝并保留；不改写旧记录为新格式，只生成独立见证 | 真实 R2 写者生成的 5 个隔离副本测试全部通过（首条活动日志控制与 D1、完整升级 E1、已回滚 E2 重试、迟到目录 D2、同内容新对象 D3，`W/logs/legacy6-real-r2.log` 5 passed / 0 failed / exit 0）；原 `review_only_legacy_upgrade_without_entry_writes` 的 active/rolled 两变体均恢复成功，same-content-new-id 变体保留拒绝；正式事务与 flow 的 E1/E2 测试通过 |

**关于原复审探针 `review_only_missing_state_before_first_write` 的说明**：该历史测试的注入代码直接 `fs::rename(entry-state.json)` 并 `unwrap()`，假定文件可被外部移走。修复后 `entry-state.json` 从创建/武装起受共享锁持续保护，Windows 在注入点返回 OS 32，注入器自身在到达产品逻辑前 panic；这是“外部移除已被阻止”的直接证据，不是产品未处理该故障。任务书 S6-03 明确要求：“如果新增保护使原先的注入操作被 Windows 拒绝，必须记录实际故障点命中及具体系统错误码，核实原对象仍然存在且身份正确。”正式测试 `round6_b_action_state_and_progress_are_continuously_protected` 对 `entry-before-write` 与 `entry-state-persisted` 两个 timing × `entry-state.json` rename/delete/write 窗口逐项记录：实际故障点命中（attempted=true, hit=true）、注入被拒 succeeded=false、Windows OS 32、原 ObjectId/bytes 身份核实不变、无入口异常动作且正常 14 步完成；其余六个保护窗口（journal/checkpoint 的 rename/delete/write）同样被拒且记录 OS 5/32。本轮未删除、未改写历史探针测试；其原始失败日志保留在 `W/logs/final-review-probe.log`。

## 3. S6-01～S6-06 实际完成情况

1. **S6-01（R5-A）**：完成最终成功边界与已提交/已回滚后的终态复核；成功仅在仍可信冻结见证核查登记、快捷方式、正式载荷与身份一致后返回；提交后任何清理或最终复核失败均给出“已提交需核查/清理受阻”分类，保留材料、不降级、不伪造 pending、不触发后续驱动/迁移/启动。CLI 与 Setup 共用门控；`reserve_for_install` 等待取消和 `verify_driver_only_preflight` 由安全替身/合成互斥量动态验证，不触及运行中的正式客户端。
2. **S6-02（R5-C）**：完成 `Writing{armed}` 的严格授权判定与全矩阵测试；已确认未写前缀仍可自动补偿，未确认的 `armed+1` 与未知写入永久保全；所有正向/逆序动作按实际 `EntryActionPlan` 自动枚举，无手工挑选索引。
3. **S6-03（R5-B）**：完成动作证据/双进度持续保护与交接；进入每个真实调用前重新验证六个逆向槽位与回滚能力；原对象在注入失败时保持不变；正常合法流程与合法确认前缀恢复保持可用。
4. **S6-04（R5-D）**：完成不可变兼容见证与跨重载约束；旧日志发布不覆盖、清理只消费见证内身份一致对象；外来/迟到/同内容新对象在首次和重复重载均保留拒绝。
5. **S6-05（R5-E）**：完成格式 0/2/3/4/未知分派与真实格式 2 完整升级/回滚清理；旧副本身份和入口见证保留到最后一次需要它的操作；真实 R2 写者样本经隔离副本验证。
6. **S6-06 验收真实性**：
   - `flow/tests/round5.rs` 的 X5-02 重写为完整动态场景：已确认 5 步前缀 → 移走 `undo/licenses` 首次恢复拒绝且动作保持 5 → 原对象归位并注入外来登记值再次拒绝且动作仍 5 → 仅恢复登记后完成剩余 5 步逆序补偿，总动作恰为 10、原态恢复、`pending=false`。
   - X5-06 动态调用 `verify_driver_only_preflight`、`reserve_for_install` 取消路径（含真实命名互斥与合成安全替身）、`run_cli_launch` 与 `run_gui_worker_followups`，验证 pending 场景阻断清理/卸载/安装/驱动预检，以及错误结果下驱动/迁移/启动回调计数全为 0；成功门控分别验证 launch/need_reboot/no-notice 计数。
   - A5-08 覆盖四类入口结果：最终标记冲突（已提交但需核查、v1 core 保留、pending、无后续回调）、正常成功（v1 core 在提交后移除、CLI/GUI 后续计数正确且 launch 受控）、入口前冲突（0 动作、v1 core 保留、无回调）、最后一步 API 成功未记账（保全、14 动作不撤销、v1 core 保留、无回调）。
   - 正向/逆向从实际计划自动枚举 14 步；新增 `round6_b_armed_unconfirmed_step_is_preserved_not_undone`（28 场景）、`round6_b_api_success_without_bookkeeping_is_unconfirmed`（14 场景）、`round6_c_auto_enumerated_reverse_and_partial_failures`（正向失败 14 + 逆向续跑 28 场景）。
   - 32 掩码从分类器扩展为真实调度/磁盘矩阵测试 `round6_b_32mask_scheduler_authority_and_disk_terminal`：32 个掩码全部执行真实事务与独立读盘；可达前缀掩码 `{0:0,1:1,3:2,7:3,15:4,31:5}` 授权恢复，正/逆动作恰为 `k/k`，原态恢复、marker 0.4.1、pending=false；其余 26 个非前缀掩码拒绝恢复，0 动作、`pending=true`、连续两次重载一致、外部部分状态保留。
   - 旧格式跨版本测试不再运行嵌套历史模块；历史混跑失败日志保留说明（R5 `cross-r2-and-gen-2.log` 中 15 passed/2 failed/exit101，两失败为旧 R2 模块作为嵌套模块在 `cross_r2_source` 下运行时的历史测试环境问题，不能算作 D 五场景通过，也不直接等同于产品缺陷；其目标 D 五场景当时绿）。本轮用真实 R2 写者生成隔离副本、仅执行 5 个新的明确筛选测试 `W/legacy6`，5 passed / 0 failed / exit 0；正式测试树不含 `r2_source.rs`。
   - 独立验证器 `W/validate_round6.py` 从真实 JSONL 记录与原始 cargo 日志生成 36 组 `W/cases.csv`，不用手写固定 PASS；12 个反例在 `python -O` 下均被拒绝（见 §5）。

## 4. 八个独立探针、21 组磁盘现场前后对照

基线凭证：`W/probe-run.log` = FAILED，1 passed / 7 failed / 261 filtered，exit 101；归档现场 P `results/00–20`。最终源码隔离副本 `W/final_probe` 重新编译仅运行 `review_only_`：`W/logs/final-review-probe.log` = 7 passed / 1 failed（上述注入被 OS 32 阻止的 `review_only_missing_state_before_first_write`），exit 101；该失败不是产品行为失败，21 组场景的正确处理如下（最终探针日志 + 正式等价动态测试）：

| 现场 | 复审意图 | 修复前（P `results/00–20`） | 修复后（本地隔离探针/正式动态测试） |
| --- | --- | --- | --- |
| 00 | 已武装 step0 未注入对照 | 正常恢复 Ok、0 写 | 保持正常恢复 Ok、0 写（`final-review-probe.log`） |
| 01 | 外部写入 next planned new.lnk | 自动 `remove-new` 删除外物后 Ok/pending=false | 判定未确认，拒绝并保留外物与 pending，0 撤销写 |
| 02 | 外部写入 DisplayName 同值 | 自动 `undo-field-0/restore-old/remove-new` | 判定未确认，拒绝、保全、不撤销 |
| 03 | 外部写入最后字段 NoRepair 同值 | 完整逆序撤销 14 步后 Ok | 判定未确认，拒绝、保全、不写入口 |
| 04 | cleanup-before-last 改旧 DisplayVersion | Err 且 pending=true（已是正确拒绝） | 仍 Err，保留现场与 pending |
| 05 | cleanup-last-log 改旧 DisplayVersion | **错误 Ok、pending=false、登记 0.4.1 却称成功** | Err“新版已提交，但系统入口或正式目标最终复核不一致”，pending=false（不伪造），观察 (false,false) |
| 06 | 真实 format2 active 完整六文件升级 | Err 回滚保护缺少目录归属 old | Ok，恢复旧文件与登记、清理完成（`FULL2 variant=active`） |
| 07 | 真实 format2 rolled 已回滚清理 | Err 缺少可验证系统入口凭据 | Ok，入口见证保留到终态后消费完成（`variant=rolled`） |
| 08 | 真实 format2 same-content-new-id 重载 | 首次拒绝，重载后删除替换对象并卡入口凭据 | 首判 Err，两次重载均 Err，替换对象保留、pending=true（`variant=same-content-new-id`） |
| 09 | entry-before-write 移走 entry-state | 移动成功后仍执行 14 入口动作才报错 | 注入被 OS 32 阻止，entry-state 原对象不变；正式保护窗口测试正常完成 14 动作 |
| 10 | entry-state-persisted 移走 entry-state | 移走后仍创建入口动作，下一次记账才失败 | 注入被 OS 32 阻止，原对象不变；正式保护窗口测试正常完成 |
| 11 | real legacy 正常对照 | Ok、清理、无 pending | Ok、清理（`REAL2 timing=control`） |
| 12 | cleanup-renamed 注入 journal.next | Err 保留外物 pending=true | Err 保留外物 pending=true |
| 13 | cleanup-after-old 注入 journal.next | Err 保留 | Err 保留 |
| 14 | cleanup-after-old 注入 restore.tmp | Err 保留 | Err 保留 |
| 15 | cleanup-renamed 注入 entries.json | Err 保留 | Err 保留 |
| 16 | legacy journal 发布碰撞 primary-created | **错误 Ok，外来 journal 被覆盖消失，pending=false** | Err，外来 journal 保留，pending=true |
| 17 | cleanup-after-old 注入 new/licenses 后重试 | 首次拒绝，重载后删除新目录并成功 | 首次 Err，重试仍 Err，目录保留，pending=true |
| 18 | undo 槽位占据 after-replace | 已是 Err、0 动作、旧态保留 | 保持 Err、0 动作、旧态保留（`SLOT`） |
| 19 | undo 槽位占据 entry-before-write | **14 动作后才报错，新入口/新文件留下** | Err、0 动作、旧态观察 (true,false)、pending=true、两次重试拒绝 |
| 20 | undo 槽位占据 entry-state-persisted | **14 动作后才报错** | Err、0 动作、旧态保留、pending=true、两次重试拒绝 |

结论：五组独立复审问题在本地离线/模拟范围内均真正收敛；21 组现场均得到正确处理（其中 09/10 是从源头阻止注入，而不是让注入成功后再恢复）；探针历史测试脚本未改写，7 个父测试通过，另 1 个因注入被保护句柄阻止而由注入器 panic，已由正式保护窗口动态证据补足说明。

## 5. 第五轮 36 组验收缺口补测结果

- 第五轮 `cases.csv` 36 行 PASS 是静态映射，不足以证明每个子场景动态执行。本轮 `cases_manifest.json` 明确每组完整测试函数名、动态/静态性质、证据字段要求；`validate_round6.py` 读取真实 `W/structured-evidence.jsonl` 与全部原始日志，逐条验证记录唯一性、`dynamic=true`、测试名确实在原始日志中 `ok`、动作计数/顺序、注入命中与失败原因（OS 5/32）、未知文件未消失、成功/恢复预期、pending/重载、独立读盘布尔值以及必需场景 ID 全集，再生成 `W/cases.csv`。
- 独立验证器反例（`python -O` 运行 `W/test_validator_negatives.py`）：**12/12 个反例全部被独立验证器以显式 `VALIDATION ERROR` 拒绝（返回码 2）**，覆盖零匹配、零记录、场景缺失、重复记录、错误动作计数、注入未命中、注入失败无 OS 码、未知文件消失、错误成功、不完整恢复 pending、伪造 OS 码、日志缺失测试 ok 行；`negative-summary.tsv` 全部 PASS，脚本用显式 raise（未依赖可被 `-O` 关闭的 `assert`）；结果见 `W/validator-negatives/negative-summary.tsv`、`W/validator-negatives/negative-results.json`。
- 最终 36 行验收表：**36/36 行 `Status=PASS`**；36 组共匹配 67 个不同测试函数（各在指定原始日志恰好 x1：`round6-serial-final.log` 24 + `legacy6-real-r2.log` 5 + `run-final6/app-round4.log` 17 + `run-final6/core-round4.log` 7 + `run-final6/round5-app.log` 14），189 条结构化动态记录、19 类场景；其中 29 组由 JSONL 动态记录驱动并在 `cases.csv` 输出实际 injection/OS 码/动作/六项文件观察/pending/重载/独立读盘字段，7 组原有矩阵测试无 JSONL 发射器，由 `run-final6/round5-app.log` 原始 `ok` 行及 5 组打印的全部 12 条必需语义 trace 行验证（其余 2 组为断言失败即中止且 manifest 注明 log_source），明确标注 `dynamic-raw-log` / `raw-log-only (no JSONL record)`，不伪造结构化字段；所有列无空值。输出文件 `W/cases.csv`，字段包括 `CaseID, Item, Tests, MatchedTests, MatchCount, Verification, Scenarios, FaultPoints, Injection, OSCodes, Actions, ManagedFiles, EntryObserve, Pending, Reloads, IndependentDiskRead, Status, Observed, Evidence`，每行 `Status` 由实际匹配数与结构化验证计算，`Evidence`/`Observed` 指向真实日志与记录。
- 动态补测重点：X5-02 完整动作/目录/外来字段/两种解除顺序/重载；X5-06 reserve/preflight/followup 门控动态计数；A5-08 四类入口结果与后续回调；14 步自动枚举正逆向；32 掩码真实调度与磁盘终态；旧格式仅精确筛选真实 R2 兼容样本并保留旧失败日志说明。

## 6. 根因、涉及文件、函数与设计取舍

- **根因归纳**：旧实现把“文件已提交/日志已消费/入口前缀看似合法/旧记录摘要相同”当作超出其证明能力的授权证据；同时把成功返回当成清理结束的简单布尔结论，未区分“已提交需核查”与未提交；历史格式能力分派缺位且清理集合仅存内存。
- **S6-01 设计取舍**：不试图阻止最终观察之后的外部改动（不可承诺），而是在本进程最后一次可用冻结见证处复核并返回显式已提交需核查错误，保留材料、不降级、不伪造 pending；后续回调只在已验证成功时运行。涉及 `flow.rs`、`bin/setup.rs`、`install/cli.rs`、`install/registry.rs`（拆分 `verify_registration_snapshot` 供冻结见证核对）。
- **S6-02 设计取舍**：不引入不可靠的“猜测作者”机制。已确认的未写步（`armed=completed=prefix`）可自动撤销，仍保证合法恢复；`prefix=armed+1` 不可区分，只能保全并报告，代价是极少数“API 成功但记账前崩溃/响应丢失”场景不再自动清理，需要人工/匹配维护工具；这是安全优先的明确取舍。
- **S6-03 设计取舍**：通过共享读保护句柄与每步复核把可预见外部干扰变成 OS 拒绝；提交/状态交接的多文件非原子窗口不能承诺全原子，因此每次交接按“验证旧对象→无替换发布→验证新对象/双进度→重新加锁”处理，任何窗口失配只保全、不扩权。涉及 `flow.rs`、`transaction/lifecycle.rs`。
- **S6-04/S6-05 设计取舍**：不把旧日志改写为新格式、不全局跳过身份检查；在完成旧格式既有认证与承接资格证明后生成独立不可变见证 `legacy-state.json`，使新实现能证明“哪些对象是承接时被授权的”；旧读者无法理解见证文件时会按未知对象拒绝而非删除，形成安全的混合状态边界。格式 0 只做严格空残留清理；格式 3 无入口状态机能力，不授予自动入口补偿；未知格式不猜。涉及 `transaction.rs`、`transaction/lifecycle.rs`。
- **对旧测试语义调整的逐项说明**（均因 S6-02 安全要求，未降低安全断言，且保留更强的正常恢复对照）：
  - `round5.rs` C5-03：原 `fwd-after` 期望自动撤销 API 已应用但未记账的步；该期望违反“armed≠已执行、不可区分不得误撤销”，现断言 `verify_disk_entries` 拒绝、恢复拒绝、动作不增、两次重载保全；同时 `fwd-before` 全 14 步正常补偿保留。
  - `round4.rs` `round4_stateful_entries`：原 `create/delete/partial/written/again/immediate` 期望写后未记账崩溃被自动回滚；现全部断言拒绝、pending、动作保持、外物/新入口保留；`again` 跨进程重复拒绝；新增 `pre-fail` 无副作用失败对照断言 13 正 + 13 逆 = 26 动作恢复旧态、无 pending、随后成功安装与修复 install_id 一致。
  - `round4.rs` `round4_consumed_entry_restart`：原 immediate 分支期望回滚清理 checkpoint；现用 `pre-fail` 保留已提交与已回滚两种 checkpoint-only 恢复对照（篡改入口被拒、恢复后可清理），并新增独立 immediate 跨进程断言 14 动作保全、两次重载拒绝。
  - `round5.rs` `round5_b_missing_undo_precondition`：原 immediate 控制期望 28 动作自动回滚；改为 `pre-fail` 无副作用失败控制（26 动作、旧态、pending=false），仍验证 after-replace 缺目录在 0 动作时阻断、entry-before-write 移除失败后正常回滚；不掩盖原 immediate 保全语义（由 A5-08 等测试覆盖）。
  - `transaction.rs` `round2_legacy_empty_preparation_and_unknown_tree`：原测试在内存中把现代事务改成 format0 后调用 `persist()`，会绕过新兼容见证所需的真实磁盘原记录；改为直接写回旧写者格式 0 最小 `journal.json` 构造真实残留（format0 无见证），继续验证未知对象/journal.next 保留与最终清理。
  - 其余强化项 X5-02、X5-06、A5-08 为补强非放宽；第五节列出的新增 evidence 字段不改变生产逻辑。

## 7. 动作授权及不可区分状态处理原则

- **自动恢复只接受可证明归属**：现代事务文件仅按冻结 `manifest`/`owned` ObjectId 与不含替换的移动处理；入口正向步骤在 `Writing{armed=completed=k}` 且实际前缀恰 `k` 时才拥有补偿权，补偿方向要求 `Compensating` 前缀与游标严格一致，旧值恢复后前缀精确递减；历史格式只有在见证绑定、身份/内容/目录资格与旧副本身份全量预检通过后才回滚/清理。
- **不可区分状态一律保全**：`Writing{armed=k}` 下 `prefix=k+1`（本事务 API 成功未记账 vs 外部相同合法值）禁止自动撤销、禁止继续后续入口步骤；未知写入/等待验证之外的入口改写进入冲突；旧日志发布窗口原 journal 身份改变拒绝覆盖；迟到目录/同内容新替身/硬链接/缺失目录/被占用槽位拒绝消费并保留外物；已提交后的清理/复核异常不降级为未提交、不伪造 pending。
- **合法不可区分但终态等价的特例**：`Compensating{undo_armed=k}` 下实际前缀已为 `k` 时，本事务撤销成功未记账与外部已恢复同一旧值终态一致且无需写外部内容，可补记完成；其余前缀一律保全。
- **对外行为**：所有拒绝返回可理解错误并保持 `pending=true`（除已合法消费最后凭据的已提交/已回滚终态外），重复加载幂等拒绝；正常安装、升级、同版修复、合法确认前缀回滚、清洁失败回滚均验证不受影响。

## 8. 历史格式兼容与无法自动恢复边界

- **格式 0**：仅空准备残留，严格清理，不创建入口副作用，不授予旧格式不存在的回滚能力。
- **格式 2**：旧 R2 写者布局。首次恢复前必须通过既有校验并满足承接资格边界，再绑定不可变 `legacy-state.json` 见证（files/dirs/entries/targets/adopted ObjectId/hash/len 与 journal 身份）。E1 完整六文件升级、已修改尚未入口时允许按见证明细恢复旧副本；E2 已回滚树清理保留入口快照到最终复核完成；清理/重载不追认见证外对象；旧读者（R2/R5 实现）看到见证文件按未知对象拒绝，需同版或匹配维护工具继续处理。
- **格式 3**：按既有现代结构校验，无 `entry-state` 时不授予新的自动入口补偿，原态可证才允许回滚；**格式 4**：完整入口状态机、凭据与最终反馈；**未知格式（如未来版本）**：拒绝并保留，不猜测迁移。
- **无法自动恢复（保留并报告）**：提交后清理或最终复核失败（含最后凭据已消费后的最终观察偏差）；入口未确认步、未知入口改写、动作/进度/见证丢失或被替换、保护句柄/互斥获取失败；逆向槽位占用、目录缺失/换对象、旧副本身份不符、旧格式见证缺失/损坏/未确认临时文件；重解析点、无法证明归属的硬链接/替换物；以及最终观察返回之后发生的外部修改。上述边界不承诺多文件跨对象原子性，任何窗口异常只保留、不改写历史证据或未知内容。

## 9. 实际命令、匹配数、退出码和原始证据

主要执行命令（工具链 `+nightly-2026-09-06-x86_64-pc-windows-gnu`，目标 `x86_64-pc-windows-gnu`，`--locked --offline`，离线 `CARGO_NET_OFFLINE=true`，各任务独立 `CARGO_TARGET_DIR`/`TEMP`/`TMP`/`LOCALAPPDATA`；失败与重试日志均保留）：

```
cargo +nightly-2026-09-06-x86_64-pc-windows-gnu test --locked --offline --target x86_64-pc-windows-gnu --features offline-tests --lib round6_ -- --test-threads=1 --nocapture
cargo +nightly-2026-09-06-x86_64-pc-windows-gnu test --locked --offline --target x86_64-pc-windows-gnu --features offline-tests --lib review_only_ -- --test-threads=1 --nocapture
python -O validate_round6.py --evidence structured-evidence.jsonl --log <all raw logs> --manifest cases_manifest.json --cases-out cases.csv --summary-out validator-summary.json
python -O test_validator_negatives.py --evidence structured-evidence.jsonl --log <round6 raw log> --validator validate_round6.py --outdir validator-negatives
python tools/run_final6.py
python tools/run-prod6.py
```

- **最终结构化证据**：`W/structured-evidence.jsonl`；`W/logs/validator-final.log` exit 0；`W/validator-summary.json` 为 `{"cases": 36, "cases_pass": 36, "groups": ["S6-01", "S6-02", "S6-03", "S6-04", "S6-05", "S6-06-32MASK"], "log_ok_occurrences": 67, "log_tests_ok": 67, "records": 189, "scenarios": 19, "valid": true}`；原始串行日志 `W/logs/round6-serial-final.log`（exit 0，24 passed），`test result: ok. 24 passed; 0 failed; 0 ignored; 0 measured; 250 filtered out; finished in 1121.32s`；189 条 JSONL 记录全部通过 schema、语义、精确必需 ID、OS 码、重载与独立读盘校验。
- **探针与兼容原始日志**：基线 `W/logs/probe-run.log`（8 父测试，1 passed / 7 failed，261 filtered，exit 101；`W/logs/probe-apply.log` 记录补丁与 r2_source 哈希）；最终探针 `W/logs/final-review-probe.log`（7 passed / 1 injector-blocked failed，285 filtered，exit 101，详见 §2 说明）；真实 R2 副本 `W/logs/legacy6-real-r2.log`（5 passed / 0 failed / 284 filtered，exit 0）。
- **中途失败/重试原始日志（保留，不覆盖）**：`W/logs/round6-serial-attempt1-stopped.log`、`round6-serial-attempt2-stopped.log`、`W/run-final6-attempt1-failed/`（其中 `app-offline.log` 暴露旧测试预期与 instrumentation marker 问题；已逐项修复并重跑，见 §6 及 `W/logs/debug-*.log`）；最终全量回归的前半段在 `app-default` 阶段触及工具后台 30 分钟上限被终止，原始驱动日志 `W/logs/run-final6-killed-driver-after-core-library.log` 与终止时部分输出 `run-final6-killed-app-default.log/.err` 保留，随后用 `W/tools/resume_final6.py` 在同一隔离 target 重跑 `app-default` 至 `preview-paths` 全部剩余步骤并追加进 `run-final6/exits.tsv`（`run-final6-resume-driver.rc=0`）；独立验证器初次运行因等待尚未生成的 round4/round5 日志、解析 `--nocapture` 交错输出、manifest 一个旧前缀 ID 失败，三次中间日志 `validator-final-missing-log-attempt.log`、`validator-final-parse-nocapture-attempt.log`、`validator-final-manifest-id-attempt.log` 均保留，最终 `validator-final.log` exit 0；`W/logs/legacy6-build-first.log`、`legacy6-e2-debug.log` 等也保留。最终报告只使用最终通过运行与已解释探针日志，不把失败重试混为通过。
- **红绿日志**：`W/red/round6-red.log`（初始新增回归 1 passed / 12 failed / exit 101）、`W/green/round6-green.log`（对应 13 passed / exit 0）；后续补齐 24 项全量由最终串行与全量回归覆盖。`W/red.diff` 为红测阶段 diff，SHA-256 `17ff7454…42dd9`。
- **统一退出记录**：`W/exits.tsv` 汇总全部步骤、退出码、时间、日志路径与说明（含历史失败与最终通过）；各运行目录另有原始 `exits.tsv`（`run-final6/exits.tsv`、`prod-logs/exits.tsv`）。
- **磁盘终态独立读证**：所有记录 `disk.independent_disk_read=true`、`unknown_file_disappeared=false`，由测试在返回后重新打开真实临时目录/文件读取托管文件、链接、登记 mock 与 pending/重载状态，并写入 `structured-evidence.jsonl`；`cases.csv` 逐行汇总 `ManagedFiles/EntryObserve/Pending/Reloads/IndependentDiskRead`。没有使用内存状态或手写常量替代读盘。

## 10. 全量回归、长测、候选包及 SHA-256

**最终离线全量回归（`W/run-final6/exits.tsv`，全部 exit 0）**：

| 步骤 | exit | 测试结果（passed / failed / ignored） | 耗时 | 原始日志/说明 |
| --- | --- | --- | --- | --- |
| `core-offline` | 0 | 52 / 0 / 1（filtered 0，35.46s） | 71.05s | `run-final6/core-offline.log`；test-offline |
| `app-offline` | 0 | 块1 271/0/3；块2 6/0/1；块3 4/0/1（合计 281/0/5） | 708.23s | `run-final6/app-offline.log`；test-offline |
| `round5-app` | 0 | 14 / 0 / 0（filtered 260，534.22s） | 538.99s | `run-final6/round5-app.log`；test-offline-serial |
| `core-round4` | 0 | 7 / 0 / 0（filtered 46，3.1s） | 6.34s | `run-final6/core-round4.log`；test-offline-serial |
| `app-round4` | 0 | 17 / 0 / 0（filtered 257，94.15s） | 95.14s | `run-final6/app-round4.log`；test-offline-serial |
| `core-round3` | 0 | 4 / 0 / 0（filtered 49，0.0s） | 0.39s | `run-final6/core-round3.log`；test-offline-serial |
| `app-round3` | 0 | 15 / 0 / 0（filtered 259，162.83s） | 163.28s | `run-final6/app-round3.log`；test-offline-serial |
| `core-default` | 0 | 块1 45/0/1；块2 0/0/0；块3 0/0/0（合计 45/0/1） | 10.00s | `run-final6/core-default.log`；test-default |
| `core-library` | 0 | 45 / 0 / 1（filtered 0，0.27s） | 19.42s | `run-final6/core-library.log`；test-library |
| `app-default` | 0 | 块1 270/0/3；块2 6/0/1；块3 4/0/1（合计 280/0/5） | 498.94s | `run-final6/app-default.log`；test-default |
| `app-release` | 0 | 270 / 0 / 3（filtered 0，528.24s） | 668.50s | `run-final6/app-release.log`；release-test |
| `hosts` | 0 | 构建成功（exit 0，不启动 GUI/预览） | 27.88s | `run-final6/hosts.log`；release-offline-host |
| `preview-build-only` | 0 | 构建成功（exit 0，不启动 GUI/预览） | 33.97s | `run-final6/preview-build-only.log`；release-build-only |
| `session-100` | 0 | exit 0（详见原始日志） | 232.39s | `run-final6/session-100.log`；release-offline-host |
| `faults-4` | 0 | exit 0（详见原始日志） | 82.44s | `run-final6/faults-4.log`；release-offline-host |
| `verify-100` | 0 | 独立校验/脚本 exit 0（详见下文） | 0.26s | `run-final6/verify-100.log`；python-O |
| `verify-4` | 0 | 独立校验/脚本 exit 0（详见下文） | 0.09s | `run-final6/verify-4.log`；python-O |
| `parser-tests` | 0 | 独立校验/脚本 exit 0（详见下文） | 0.33s | `run-final6/parser-tests.log`；python-O |
| `icon-generation` | 0 | 独立校验/脚本 exit 0（详见下文） | 0.08s | `run-final6/icon-generation.log`；release-offline-host |
| `icon-resources` | 0 | 独立校验/脚本 exit 0（详见下文） | 0.05s | `run-final6/icon-resources.log`；release-offline-host |
| `icon-comparison` | 0 | 独立校验/脚本 exit 0（详见下文） | 0.39s | `run-final6/icon-comparison.log`；python |
| `preview-paths` | 0 | 独立校验/脚本 exit 0（详见下文） | 0.66s | `run-final6/preview-paths.log`；powershell |

- **旧测试逐名对照**：按日志逐函数名比对第五轮 `tl5-4e7c97bb/run-final-3/`：核心基线 52 个 ok 名称在最终核心日志全部存在（缺失 0，新增 0）；GUI/Setup/uninstall 基线 257 个 ok 名称（GUI 库 247 + Setup 6 + uninstall 4）在最终日志全部存在（缺失 0，保留率 100%），新增 24 个全部为 `round6_` 正式测试（flow 13 含辅助 driver 测试 `round6_c_interrupt_driver` + transaction 11：`round6_d_*` 7、`round6_e_*` 3、`round6_structured_legacy_evidence_snapshot` 1）；0 删除、0 改名。
- **新增与保留计数**：生产正式测试从第五轮 309 passed / 6 ignored / 0 failed 增加到 **333 通过、6 忽略、0 失败（`core-offline` 52/1/0；`app-offline` GUI 库 271/3/0 + Setup 6/1/0 + uninstall 4/1/0）**；新增 24 项（`round6_` GUI 库测试 13 flow + 11 transaction），保留旧测试 0 删除、0 改名；不同 profile、重复运行、探针副本 8 项、真实 R2 隔离副本 5 项均**不累计**为新增正式通过数。Setup 6/1、卸载器 4/1、核心 52/1 与旧基线一致。
- **串行专项**：`round6_` 24 passed（`W/logs/round6-serial-final.log`）；`round5_` 14 passed / 0 failed / 0 ignored / 260 filtered / 534.22s（exit 0；manifest 所有打印 trace 行均从 `run-final6/round5-app.log` 实读匹配）；`round4_` core 7 passed / 0 failed、app 17 passed / 0 failed（原第四轮 19 组场景随套件覆盖）；`round3_` core 4 passed / 0 failed、app 15 passed / 0 failed；长路径 200/201 UTF-16 边界在 round3/round5 测试中为 ok；已有备份、旧日志回放、同名对象保护均包含在 round3/4/5/6 与真实 R2 测试中。
- **Release 离线会话长测**（`python -O scripts/verify-session.py` 独立复算原始日志）：
  - `session-100.log`：113 行 `scenario`，全部 `endpoints=0`（113/113），角色分布 normal=100 / fault=12 / recovery=1；正常 `stop_ms` 汇总 max=72 ms <3000（`verify-100.log` 重算 normal=(100, 61, 71, 72)，即 p50=61 / p95=71 / max=72）；`verify-100.log` exit 0，摘要 `session-100.log 52ccb66ec5da91726339b795718b9d2f987cbb1923261d7eceb2ef398284036c`，fault=(12, 10, 61, 3010)，recovery=(1, 61, 61, 61)，`normal_elapsed_ms=207812`，`blocked_ms=3010`，`wakes_median=[9.0, 2.0]`，`log_handles=[76, 77]`；BlockedOpen 等待释放后在 3010 ms 内回收。
  - `faults-4.log`：56 行 `scenario`，全部 `endpoints=0`（56/56），角色分布 normal=4 / fault=48 / recovery=4；四轮正常 `stop_ms` max 分别为 61 / 52 / 62 / 51 ms，均 <3000；`verify-4.log` exit 0，四轮重算：round 1 normal=(1, 61, 61, 61)、fault=(12, 10, 62, 3010)、recovery=(1, 62, 62, 62)、blocked_ms=3010；round 2 normal=(1, 52, 52, 52)、fault=(12, 10, 62, 3010)、recovery=(1, 61, 61, 61)、blocked_ms=3010；round 3 normal=(1, 62, 62, 62)、fault=(12, 10, 61, 3020)、recovery=(1, 61, 61, 61)、blocked_ms=3020；round 4 normal=(1, 51, 51, 51)、fault=(12, 10, 61, 3010)、recovery=(1, 61, 61, 61)、blocked_ms=3010；原始日志保留在 `run-final6/session-100.log`、`faults-4.log` 与 `verify-100.log`、`verify-4.log`。
- **其他专项**：
  - `hosts` / `preview-build-only`：release 离线构建 `session_smoke`、`icon_asset`、`ui_preview` 成功（exit 0），不启动 GUI 或交互预览。
  - `parser-tests`（`python -O scripts/test-verify-session.py -v`，exit 0，stderr 输出）：`test_bad_rows ... ok; test_four_rounds ... ok; test_indices ... ok; Ran 3 tests in 0.004s; OK`。
  - `icon-generation`（exit 0）：`Rendered 10 PNG frames from app.svg (locked resvg, default usvg options, direct per-size rasterization)`；`icon-resources`（exit 0）：`PASS: resource ID 1 at ten sizes; absent/cache sentinels unchanged (no shell registration)`；`icon-comparison`（exit 0）：脚本按 10 档逐一报告当前 SVG 直出 PNG 与批准 ICO 的像素差（如 16: 204/256、48: 1149/2304、256: 16113/65536，`encoding identical=False`），与第五轮同脚本基线一致，仅比较只读不替换；批准 `resources/app.ico` 与 SVG 未改动，`native-verification.log` 三 EXE 均 `10 approved frames`。
  - `preview-paths`（PowerShell 安全替身路径解析，exit 0）：输出相对/绝对目标、含空格路径、显式覆盖、缺失路径与旧副本共存，末行 `PASS: relative/absolute target, spaces, explicit override, absent path, old copy coexistence`，未启动预览。
- **本地候选包**（严格在全部关键回归通过后使用全新默认特性生产 target 构建，未覆盖第五轮候选；`W/artifacts.csv`、`W/prod-logs/prod-audit.json`、`W/prod-logs/exits.tsv`）：**六项候选文件独立复核（`W/artifacts.csv`、`prod-logs/prod-audit.json`，均由 `run-prod6.py` 在全部回归 exit 0 后全新 target 生成，未覆盖第五轮候选）**：

| 文件（相对 W） | bytes | SHA-256 |
| --- | ---: | --- |
| `payload-delivery/drcom4scutGUI.exe` | 3789312 | `f7d940fdea459bbd863816be3553c0a4296342a4326e5a8fbeb4e260a5f0d35d` |
| `payload-delivery/uninstall.exe` | 2366464 | `78ad7d13d2a4ffc15cd9ea56ca5f62bc44e0c1ed4b9526518f5084a266759f8e` |
| `release-delivery/setup/TideLink-Setup-0.4.2.exe` | 9125376 | `5d9ef8c4343bc1a73ac6e1f25b222b1f730fc5b60cce4c76c1b7c51338417bfd` |
| `release-delivery/SHA256SUMS-native-0.4.2.txt` | 284 | `5b6ce61dbd4cd8a86a2d24b49285fa00043afe5cc25caa7d91364045d6b80f55` |
| `release-delivery/TideLink-0.4.2.exe` | 3789312 | `f7d940fdea459bbd863816be3553c0a4296342a4326e5a8fbeb4e260a5f0d35d` |
| `release-delivery/TideLink-Portable-0.4.2-win-x64.zip` | 1887101 | `06494782afbc1f8837a53349f4acdafb4b35a99a671b09c5c345a269fe06a2b5` |

- 逐字节一致：`release-delivery/TideLink-0.4.2.exe` = `payload-delivery/drcom4scutGUI.exe` = 生产 target `drcom4scutGUI.exe`（GUI SHA-256 `f7d940fdea459bbd863816be3553c0a4296342a4326e5a8fbeb4e260a5f0d35d`）；`payload-delivery/uninstall.exe` 与生产 `uninstall.exe` 一致（`78ad7d13d2a4ffc15cd9ea56ca5f62bc44e0c1ed4b9526518f5084a266759f8e`）；`setup/TideLink-Setup-0.4.2.exe` 与生产 `drcom4scut-Setup.exe` 一致（`5d9ef8c4343bc1a73ac6e1f25b222b1f730fc5b60cce4c76c1b7c51338417bfd`）。便携 ZIP 精确包含一份 GUI 且摘要一致、无 core CLI；ZIP SHA-256 `06494782afbc1f8837a53349f4acdafb4b35a99a671b09c5c345a269fe06a2b5`；`SHA256SUMS-native-0.4.2.txt` SHA-256 `5b6ce61dbd4cd8a86a2d24b49285fa00043afe5cc25caa7d91364045d6b80f55`。
- Setup 嵌入计数（原始字节搜索）：GUI `1`、卸载器 `1`；ASCII+UTF-16LE 哨兵扫描 GUI / Setup / Uninstall 命中均为 0（`review_only_`, `round6_`, `legacy6`, `round5_`, `r6_emit`, `TIDELINK_R6_EVIDENCE`, `r2_source`, `mock-registration` 等 19 项全部零命中）。
- 原生校验（`prod-logs/native-verification.log`，exit 0）：

```
manifest TideLink-0.4.2.exe: amd64 0.4.2.0 PerMonitorV2 requireAdministrator
manifest TideLink-Setup-0.4.2.exe: amd64 0.4.2.0 PerMonitorV2 asInvoker
manifest uninstall.exe: amd64 0.4.2.0 PerMonitorV2 asInvoker
icon TideLink-0.4.2.exe: 10 approved frames
icon TideLink-Setup-0.4.2.exe: 10 approved frames
icon uninstall.exe: 10 approved frames
  3789312  f7d940fdea459bbd863816be3553c0a4296342a4326e5a8fbeb4e260a5f0d35d  TideLink-0.4.2.exe
  9125376  5d9ef8c4343bc1a73ac6e1f25b222b1f730fc5b60cce4c76c1b7c51338417bfd  setup/TideLink-Setup-0.4.2.exe
  2366464  78ad7d13d2a4ffc15cd9ea56ca5f62bc44e0c1ed4b9526518f5084a266759f8e  uninstall.exe
  1887101  06494782afbc1f8837a53349f4acdafb4b35a99a671b09c5c345a269fe06a2b5  TideLink-Portable-0.4.2-win-x64.zip
PASS: single-process PE payloads, imports, fonts, manifests and SHA256SUMS
```

- 发行反例：普通模式 `prod-logs/negative-cases.log` 12 项全部 PASS（exit 0）；`python -O` 模式 `prod-logs/optimized-negatives.log` 12 项全部 PASS（exit 0）；历史源核验 `historical-source-verifier.log`（提交 `63b76f06e7c3a947d0b97e4e324148cca57883d9`，exit 0）：

```
PASS source 63b76f06e7c3a947d0b97e4e324148cca57883d9: 225 Git blobs
PASS source negative: missing or extra source entries
PASS source negative: duplicate source entries
PASS source negative: missing or extra source entries
PASS source negative: missing or extra source entries
PASS source negative: source content mismatch
```

- 尾部 Git 检查：`git -c core.whitespace=cr-at-eol diff --check` exit 0；`git diff --cached --stat` 为空（无暂存）；`git check-ignore -v handoff.md` 输出 `.git/info/exclude:9:/handoff.md`；`prod-logs/git-status.log`：

```
## main...origin/main [ahead 1]
 M drcom4scut-rs/src/bin/setup.rs
 M drcom4scut-rs/src/install/cli.rs
 M drcom4scut-rs/src/install/flow.rs
 M drcom4scut-rs/src/install/flow/tests/round4.rs
 M drcom4scut-rs/src/install/flow/tests/round5.rs
 M drcom4scut-rs/src/install/registry.rs
 M drcom4scut-rs/src/install/transaction.rs
 M drcom4scut-rs/src/install/transaction/lifecycle.rs
?? docs/SOL_SINGLE_PROCESS_0.4.0.md
?? docs/logo-concepts/
?? docs/logo-exploration/
?? drcom4scut-rs/TIDELINK_0.4.2_ROUND6_REPORT.md
?? drcom4scut-rs/src/install/flow/tests/round6.rs
?? drcom4scut-rs/src/install/transaction/tests/round6.rs
```


## 11. 仍然存在的风险、未测试事项及回退要求

- **未授权/未执行的实机验收**：真实 Windows 安装/卸载/升级、真实 HKLM/COM 注册、真实管理员 ACL、UAC 提权、真实驱动/服务、交互桌面/托盘/资源管理器通知、物理双网卡与真实校园网 EAP/UDP 长时会话、休眠唤醒、硬断电/突然掉电、真实用户配置改动均未执行；本地测试均使用合成临时根、`skip_acl=true` 与 mock registration/安全替身。软件回环测试仅限此前授权范围，未做新的真实外网验证。
- **未执行**：未启动/操作本机正在运行的客户端，未请求管理员，未运行正式 GUI/Setup/卸载器/交互预览，未提交、推送、打标签、签名、触发远程 CI 或发布。
- **残余风险**：多文件状态交接（journal/checkpoint/entry-state/witness 替换）不保证跨文件原子，崩溃仍可能留下需保全并由匹配工具处理的状态；最终成功观察是本进程返回前的最后一次观察，之后外部修改超出边界；受保护对象上的外部强制/内核级或管理员越权操作不在本地句柄防护保证内；历史格式混合态需由理解见证的新版本维护工具继续，旧读者会安全拒绝；`review_only_missing_state_before_first_write` 历史注入器无法在 OS 32 保护下继续注入，故其脚本自身 panic 保留为证据而非产品失败。
- **回退要求**：所有改动仍未提交于工作树。回退时应按 `W/before/` 或 `round6.diff` 逆向恢复上述 8 个受跟踪源码/测试文件与 `handoff.md`，移除两个新增正式测试文件与第六轮报告；不得删除或覆盖 W/P/第五轮历史证据、用户数据目录或历史发行目录。若独立复审或实机验收发现阻塞，应保留 `W` 现场并回到基线 `8ed9ce2a9a5effacd53863fdedc31cbedf272557` 重新评估，禁止使用旧候选填充交付。
