# TideLink 0.4.2 · Windows x64 第五轮修复任务书（Sol）

**状态：第四轮独立复审未通过。本文是第五轮实施计划，不是修复结果，也不是发布授权。** 接手的是未提交的第四轮最终工作树。只修安装事务及其必要的测试、说明，不重新设计认证、网络、界面或品牌。不要把本轮候选装到当前电脑。

执行人：Sol。独立复审由原审查方另做。先读本机 `handoff.md`、[第四轮实施报告](../drcom4scut-rs/TIDELINK_0.4.2_ROUND4_REPORT.md) 第 2–10 节、[第四轮任务书](SOL_TIDELINK_0.4.2_ROUND4.md) 第 4–7、9–11 节和本任务书全文。原兼容契约见[第一轮](SOL_TIDELINK_0.4.2.md)、[第二轮](SOL_TIDELINK_0.4.2_ROUND2.md)、[第三轮](SOL_TIDELINK_0.4.2_ROUND3.md)。本文中的行号是第四轮末定位，变更后按函数查找。下文 `G/` = `drcom4scut-rs/`，`I/` = `G/src/install/`，`C/` = `drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/`，`W/` = 第五轮新建的仓库外证据根。

## 1. 交付目标、顺序与不可更改的边界

| 编号 | 优先级 | 需要证明的结果 | 验收 |
|---|---|---|---|
| S5-01 / R4-A | P0 | 发布提交决定时核实真实入口；清理期间能发现冲突，在最后可用凭据被消费前停止，不以混合状态报成功 | §4，A5-01～08 |
| S5-02 / R4-B | P1 | 首次写入口和开始补偿前，回滚所需目录及逆向目的地确实可用；不能先恢复身份才发现许可目录缺失 | §5，B5-01～07 |
| S5-03 / R4-C | P1 | 以实际动作顺序和可信执行证据判断可恢复状态；不能将未写过的字段当成本事务的副作用 | §6，C5-01～08 |
| S5-04 / R4-D | P1 | 格式 2 及关联兼容路径不删除迟到或被调换的陌生对象；仍能处理有充分证据的旧事务 | §7，D5-01～07 |
| S5-05 | 必做 | 在共享流程交叉验证崩溃、重试、兼容、长路径和维护守卫，提供独立读盘结果 | §8，X5-01～06 |
| S5-06 | 必做 | 既有回归、两组长测、发行验证、独立生产构建、报告和可重放差异 | §9、§11 |
| S5-07 | 另行授权 | 隔离 VM 的真实安装、入口、用户数据、驱动、桌面和网络验收 | §10，默认不执行 |

**顺序：** 快照 → 原样基线 → 独立复现四个反例 → 在未注入的当前源码上增加正式失败测试及正常对照 → 保存统一设计 → 先封住 A 的错误成功路径，同时明确 C 的动作模型 → B 的回滚预检和保护 → C 的恢复授权 → D 的旧格式消费 → 将 A 接通即时、重启、重试所有路径 → X 交叉故障 → 全量验收 → 生产打包 → 交付。A、B、C 共用同一套事实和授权规则；D 复用安全删除原语，但不替旧事务虚构新字段。每步保留阶段差异和测试结果，无需提交 Git。任一关键失败不得包装为通过的候选。

- 版本保持 `0.4.2`，品牌 TideLink，内部 `drcom4scutGUI.exe`、`uninstall.exe`、`PRODUCT_ID`、卸载子键、`installId`、`originSid`、`stateVersion=2` 不变。保留 `%LOCALAPPDATA%\drcom4scutGUI`、`data/users/<SID>`、`settings.v1.dat`、DPAPI 熵、任务和 Run 值、单实例互斥及唤醒/退出事件。兼容 v1→v2、同版修复、便携版。不要改正常 EAP/UDP、心跳、等待、端口、手选策略、故障恢复时序、单进程、托盘、按需窗口、352 × 392 DIP、系统字体或原生绘制。
- 预期改动集中于 [flow.rs](../drcom4scut-rs/src/install/flow.rs)、[transaction.rs](../drcom4scut-rs/src/install/transaction.rs)、[lifecycle.rs](../drcom4scut-rs/src/install/transaction/lifecycle.rs)、[registry.rs](../drcom4scut-rs/src/install/registry.rs)、[shortcuts.rs](../drcom4scut-rs/src/install/shortcuts.rs) 和对应测试。可抽小型内部模块；不要为四个故障各写一套恢复器。若改维护提示、CLI 或工作流，给出必须改的调用证据。不改无关依赖、旧资源、图标、根目录上游 CLI、认证核心或已通过的统计实现。发现独立新问题另记，不顺带重构。
- 当前电脑可能依赖现用客户端联网。**不启动/关闭/唤醒/接管现用客户端，不运行正式 GUI、Setup、卸载器和交互预览，不安装驱动，不写真实产品注册表、快捷方式、用户配置、凭据或系统网络。** 不请求管理员权限，不用维护事件试探现用程序。所有新增入口测试用合成数据、隔离临时树和替身；`TEMP`、`TMP`、`LOCALAPPDATA` 重定向不隔离 HKLM、已知文件夹、全局事件或驱动。逐个审查测试的真实副作用，禁止无筛选 `--ignored`。
- 唯一允许的真实套接字边界沿用第四轮：已核实 Windows 软件回环类型 24、显式 `127.0.0.1` / `127.0.0.2`、临时端口，仅 bind、接口选项 set/get 和 UDP 本地 connect，不发送应用层报文，不查询真实 DNS，不做外部 TCP、认证、抓包或物理网卡操作。其他网络、驱动、超时、重试均用既有离线后端。
- 不提交、推送、签名、打标签、触发远端 CI 或发布，不覆盖旧发行物和任何一轮候选。不得 `git clean/reset/restore`，不得撤销他人未提交改动、清除未跟踪资料、删除旧证据或改全局 Git 配置。保留 `handoff.md` 的本地排除、前四轮任务书及报告、`docs/SOL_SINGLE_PROCESS_0.4.0.md`、`docs/logo-concepts/`、`docs/logo-exploration/` 及 0.4.1 历史记录。

## 2. 先把第四轮基线和四个失败现场固定下来

### 2.1 接手与分离

1. 在仓库根保存 `git status -sb`、`git rev-parse HEAD`、`git log -4 --oneline`、`git diff --stat`、`git diff --cached --stat`、未跟踪/忽略项清单、`git check-ignore -v handoff.md`、工具链和 C 盘余量。计划编写前本机为 `main`、`63b76f06e7c3a947d0b97e4e324148cca57883d9`（0.4.1）、69 个跟踪文件有修改、暂存区空。第四轮末按 `git ls-files -co --exclude-standard -z` 加 `handoff.md` 共 273 项；**第五轮任务书加入后预计 274 项**，与第四轮末相比另有交接区更新。以实际清单为准；若又有变动先说明差异，不用旧快照回填。
2. 在短 ASCII、NTFS、非仓库且无重解析祖先的新建 `W/` 保存完整 `before/`、`before.csv`（相对路径、字节、SHA-256）、`initial/` 和空间预算。按工作树磁盘字节保存，含未跟踪实现；不得只复制 `git diff`、`git archive HEAD`、旧标签或任何前轮 `before/`。检查文件和父链，拒绝越界或外部链接，不跟随历史产物目录。复制后独立重读。计划时 C 盘约余 8 GiB，开工重查；分批建 target，遇空间不足先停，不删他人缓存和证据。
3. `plain/` 为未注入的原样离线副本，`probe/` 为只复现历史反例的另一份无 `.git` 副本，`legacy-gen/` 按需另建，正式红绿测试与生产构建均不用这些注入树。每批独立临时目录、进程环境、`CARGO_TARGET_DIR`；用后只可释放本轮已确认无进程占用、无链接、可重建的构建输出，先保存日志和必要样本。不要复用旧脚本中的绝对目录。检查并清除继承的测试子进程、故障、载荷覆盖和重定向变量，确保离线缓存可用；缺依赖时报告阻塞，不临时联网。
4. 在 `plain/` 按 §9 同一离线配置复跑核心库、应用库、Setup/卸载测试二进制。第四轮参考为 **52/1、233/3、6/1、4/1**（通过/忽略），共 **295 通过、6 忽略、0 失败**，`round4_` 核心 7、应用 17，`round3_` 核心 4、应用 15。保存全部测试名、忽略原因和实际退出码；有差异先定位，不从第五轮改后状态反推基线。

### 2.2 第四轮证据和独立复现

- 第四轮 Sol 根 `C:\Users\huzhe\AppData\Local\Temp\tl4-be5e276e`。只认 `release-delivery/`、`payload-delivery/`，交叉核对 `report.csv`、`artifacts.csv`、`evidence.csv`、`round4-changes.csv`、`round4-new-files.csv`、`transaction-design.md`、`exits.tsv`。第四轮报告 SHA-256 `91aacb247fe92462481c7f1d7857f551f0fde544f102b0600f2b05e8c17b58d1`。原来的 273 项核对脚本会因本任务书、交接更新而变化，须单列差异，不改历史索引。
- 第四轮独立复审根 `P = C:\Users\huzhe\AppData\Local\Temp\tlr4.OUlWVb`。先读 `README.md`、`extra.log`、`extra-summary.log`、`archive.log`、`review-only.diff`、`results/00–18`。`SHA256-reviewed.txt` 自身 SHA-256 `8948933e580e00bacecca81e332e9de131a30cd94e57b41c98526704916bc24a`，应核实 201 项。`baseline-SHA256.txt` 自身 `9b174358bb6b6c3ad67895257de67d5754c183b41468ef5608d6a70902897355`，在未注入副本核对 11 项。`results/` 是加了 `.txt` 的读证副本，绝对路径、目录 ID、文件 ID 不能复用作恢复现场。
- `review-only.diff` SHA-256 `80404d6461f7616aa39c31adb7a8b3678a9dcd49e7c33415cde3ba16fc0178fa`，只向 `I/flow/tests/round4.rs` 加测试。原文件 `d9c3524e000d484871e19759cb5789fcbcd2d6af5a77c6722dd9302e943fb681`，重放后 `41f265a8e64b70a7b85a2c0a68451982177502ac90f4943895824511acd8f67e`。**补丁不自带旧模块**：另需 `P/fixtures/r2_source.rs`，即 `tl3-3fc66670/before/drcom4scut-rs/src/install/transaction.rs` 的原始第二轮末实现，摘要 `5a6d7ad96594dd4f6d02ad38e55160da4cf8cff04237ba8258ec408b78c8fd4a`。它只在一次性测试副本内生成格式 2，不得把它放进正式测试树、产品或发布包。

以下为 Git Bash **命令模板，未代为执行**。先人工核实副本无 `.git`、无重解析点、全路径在新的可丢弃 `W/` 内、`G/` 和 `C/` 及报告都已复制；设 `TL5_ROOT` 为该证据根的 Git Bash 绝对路径。可在独立子 shell 执行，仅允许在 `probe/` 使用。应将检查输出及命令码也记录到 W。不要在当前仓库照搬 `apply`。

```bash
set -euo pipefail
P=/c/Users/huzhe/AppData/Local/Temp/tlr4.OUlWVb
W=${TL5_ROOT:?set a new reviewed evidence root}
[ -d "$W/probe" ] && [ ! -e "$W/probe/.git" ] || exit 2
[ "$(cd "$W/probe" && pwd -P)" = "$W/probe" ] || exit 2
cd "$W/probe"
if git rev-parse --show-toplevel >/dev/null 2>&1; then exit 2; fi
( cd "$P"; printf '%s  %s\n' 8948933e580e00bacecca81e332e9de131a30cd94e57b41c98526704916bc24a SHA256-reviewed.txt | sha256sum -c -; sha256sum -c SHA256-reviewed.txt )
sha256sum -c "$P/baseline-SHA256.txt"
sha256sum -c "$P/input-SHA256.txt"
f=drcom4scut-rs/src/install/flow/tests
[ ! -e "$f/r2_source.rs" ] || exit 2
git -c core.autocrlf=false apply --check --ignore-space-change "$P/review-only.diff"
git -c core.autocrlf=false apply --ignore-space-change "$P/review-only.diff"
printf '%s  %s\n' 41f265a8e64b70a7b85a2c0a68451982177502ac90f4943895824511acd8f67e "$f/round4.rs" | sha256sum -c -
cp "$P/fixtures/r2_source.rs" "$f/r2_source.rs"
sha256sum -c "$P/r2-input.txt"
mkdir "$W/probe-tmp" "$W/probe-local" "$W/probe-target"
export TEMP="$(cygpath -m "$W/probe-tmp")" LOCALAPPDATA="$(cygpath -m "$W/probe-local")"
export TMP="$TEMP" CARGO_TARGET_DIR="$(cygpath -m "$W/probe-target")" CARGO_NET_OFFLINE=true CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
cd drcom4scut-rs
rc=0
cargo +nightly-2026-09-06-x86_64-pc-windows-gnu test --locked --offline --target x86_64-pc-windows-gnu --lib --features offline-tests review_only_ -- --test-threads=1 --nocapture >"$W/probe.log" 2>&1 || rc=$?
printf 'probe\t%s\n' "$rc" >"$W/probe-exit.tsv"
[ "$rc" -eq 101 ] && grep -F '0 passed; 4 failed;' "$W/probe.log" || exit 3
```

只运行 `review_only_`，不运行历史模块自带的其他测试。期望 4 个父测试匹配、4 失败、退出 101；**101 本身不算复现**。还须核实 19 个现场的正反对照、阶段、注入结果、动作数、真实状态和下列失败断言。不得用编译失败、旧模块缺失、版本不符、子进程提前退出凑数。

| 对应 | 独立探针名 | `extra.log` / `results/` | 第四轮应观察到 |
|---|---|---|---|
| A | `review_only_commit_entry_window` | 44–56 / 00–06 | 7 组，2 个拒绝对照、1 个提交前偏离却已提交、3 次链接偏离仍成功、1 次登记错版仍成功；冲突计数 5 |
| B | `review_only_missing_undo` | 75–83 / 12–14 | 3 组，正常完整回滚；两次注入成功、两组均写入及补偿后半回滚、各两次重试失败；失败计数 2 |
| C | `review_only_unreachable_entry_state` | 89–102 / 15–18 | 4 组，3 次正式意图子进程退出 96；不变和未知值 2 对照、乱序值 1 和升级首次零写后重载均误撤销；失败计数 2 |
| D | `review_only_format2_late_unknown` | 64–68 / 07–11 | 5 组，正常及较早拒绝对照、后到的三件陌生材料被删；失败计数 3 |

证据若被 Temp 清理、哈希不符或接手树不再匹配，停止套补丁，明确区分“原件不可用”和“按语义重建”。用 §4–7 的输入、阶段和正常对照在隔离副本重建，历史源从核实过的旧快照取；真实旧格式无法取得则标注该项阻塞。不可把模拟 JSON 冒充实际旧程序生成的证据。

### 2.3 正式红测与执行记录

在**未注入**的第四轮正式源码上独立实现 `round5_` 测试。建议 `I/flow/tests/round5.rs`、`I/transaction/tests/round5.rs` 和对应模块内部细粒度测试；保留第四轮测试。先只改测试、可控故障点和必要的等价接口提取，保存 `red.diff`、源码摘要、`red-*.log` 和退出码。至少四项行为红测真实失败，正对照先绿，分开断言；若汇总在一个测试内，不能第一个失败后跳过其他组。不得复制历史探针到产品、取消断言、提前报无关错误或把所有恢复都改成拒绝。

- **共同夹具：** 新建唯一临时根，模拟旧 GUI、卸载器、许可和不同版身份，升级前后保留相同安装 ID/SID。复现样本可用 `old-gui`→`gui-bytes`，`old-uninstall`→`uninst-bytes`，`old-lucide`→`lucide`；状态 0.4.1→0.4.2。小样本估算大小为 1。另做同版同字节、原为空根与本次建根。入口替身分别保存登记键是否存在、13 项字段的类型/原始字节和两个链接的存在性/内容，动作日志独立追加；另设个人数据、非受管字段、非目标文件哨兵。保留真实 `install_files_frozen`、读盘、移动、句柄保护、决策及补偿顺序，只替换系统 I/O。
- **每个用例：** 记录 `case_id`、配置/旧格式来源、阶段命中次数、进程和退出码、实际注入系统结果、事务/对象 ID、六项目标/备份存在性和哈希、入口原值/计划/观察、正向与逆向动作序列、提交凭据、剩余可用材料、错误类别、pending、两次新加载的结果。通过替身独立读回，不能只断言错误字符串或内存标志。若改后系统拒绝注入，证明命中窗口、错误码、未改字节和原 ID，且正常流程仍能成功；若注入成功，必须走该组规定的拒绝或保全路径。
- 子进程按 [第四轮子进程约束](../drcom4scut-rs/src/install/transaction/tests/round4.rs) 做 `--exact`、一次性邀请、随机 ID、隔离临时根直属子目录、规范父链和重解析检查，验证唯一阶段命中、指定退出码及父进程重新读盘；不能只复用旧测试名拼接逻辑而误跑别的测试。新环境变量仅 `cfg(test)` 可见。普通返回、进程退出、旧记录回放、共享冲突和硬断电分开报告。

## 3. 统一设计：先读清楚现场，再决定可以做什么

**写生产逻辑前，先在 W 保存 `transaction-design.md`，不做 Git 提交。** 给出现有磁盘状态、增量设计、授权者、证据有效期、崩溃方向、兼容和替代方案。不要仅列新增函数。优先沿用现有格式 4、不可变 `plan.json`、双进度、同一独立阶段对象 `ready.seal → intent.seal → committed.seal` 或 `rolled.seal`、六项实际换出和无覆盖移动。**唯一提交点仍是提交凭据成功发布**，不是 `commit()` 完成文件应用、入口完成标志、双进度写完或目录改名。

### 3.1 只允许一套决策规则

1. 列出并共用这几种操作的前置条件：首次写入口、发布提交决定、首次入口补偿、首次逆向移动、继续部分回滚、消费备份、消费最后记录、空残留处理。建议用明确的阶段枚举、只读核验结果和短生命周期保护对象表达，不以更多分散布尔值拼接。把 `load_pending()` 的“可以读取”与“已授权写入/删除”分开；`skip_acl` 只能代替测试中的系统权限，不是放宽阶段/身份/内容/入口检查的开关。
2. 建议由 `flow` 提供只读的实际入口观察器及受限操作接口，事务层在需要发布、补偿或消费的**内部**调用。可以用泛型闭包、窄 trait 或阶段 guard，避免把 HKLM/COM 硬编码进磁盘层；不可把调用前已算好的 `bool` 或一个过期快照当作动态核验。生产入口无合法快照/来源时不允许无条件 `Ok(())`；纯文件单测的显式空后端不能成为生产绕行路径。
3. 列出真实路径：`install_package → install_files_frozen → start_entries → apply_links / write_planned → complete_entries → finish → cleanup`；即时错误分支和 `verify_disk_entries → recover_uncommitted → mark_entries_restored → rollback`；`cleanup_committed`、已回滚直接清理、准备区、仅 checkpoint、严格空残留、v1 旧核心清理。扫描所有直接调用 `finish/cleanup/rollback/rollback_files` 的位置，包括 `pub` 可见入口；收窄或封装危险调用，避免把安全检查只放在其中一个调用者。确保驱动重试和卸载不会绕过 pending。
4. 固定六项顺序：`drcom4scutGUI.exe`、`uninstall.exe`、`licenses/NOTICE.txt`、`licenses/GPL-3.0.txt`、`licenses/lucide-LICENSE`、`install-state.json`。正向身份最后；逆向若身份最先变动，必须先对整套逆向步骤确认能力。`new/` 是暂存，`old/` 是独立备份，`swap/` 是实际换出的旧对象，`undo/` 是逆向换出的新对象。保持目录、文件 ID、类型、内容、权限、重解析链和目标关系核验。路径白名单只限制范围，不能代替删除授权。

### 3.2 最低决策表

| 可证实的磁盘与入口事实 | 允许 | 禁止 |
|---|---|---|
| 从未授权写入口，或已证实回调未发生；入口仍原态 | 必要材料齐全时按实际文件进度恢复，入口 0 写 | 将意图标志当作已产生副作用 |
| 已证实未写但入口偏离、快照不可读或用户不符 | 保留原始冲突及未写事实，明确受阻 | 下次重启重新解释为自己的部分写入 |
| 未过提交点，动作确实可达且可归属，恢复条件齐全 | 只补偿已改变且属于本次的动作，验证原态后才逆向移动文件 | 补偿未发生的动作、跳过预检、覆盖陌生值 |
| 入口完整新态，六项和材料齐全，凭据一致 | 在发布点再次核验后提交，随后只向前 | 由“新旧恰好相等”推定已经提交 |
| 提交已决定或结果不确定 | 前者只向前核验/清理；后者先从盘判定，矛盾则受阻 | 按旧日志降级、逆向补偿、继续安装 |
| 已回滚、清理中或只余末份凭据 | 重获保护，按对应终态只清理自己仍能证明的对象 | 重写已恢复入口、未知终态下消费最后证据 |
| 缺必要对象、遇第三方、互斥凭据、多 pending、未知版本 | 在当前能安全停止的位置保留现场和可定位原因 | 以笼统成功掩盖、递归删除、自动重装修复 |

### 3.3 格式、可恢复性与承诺的边界

- **不要求升级为格式 5。** 但若引入新的持久化语义，必须先验证第四轮旧读者如何处理。有 `serde(default)`、可忽略字段或目录清理白名单时，不能假定旧读者会停下。新增的“未写/冲突/动作证据”不能被旧进度回放或忽略字段抹去。若旧版不能安全拒绝新的未决事务，采用一次明确的恢复格式分派或等价强制拒绝机制，并用真实第四轮读者验证。旧格式 0/2/3/4 有专门证据规则；新旧都绝不能改变产品 `stateVersion=2`。任何新磁盘名均纳入 ACL、归属、最长路径、消费次序、空残留和中断矩阵。
- 若需额外记录，描述独占创建、同句柄取 ID、完成写入、同步、无覆盖发布、读回、双进度/阶段的先后、临时残留、失败及回放的判决。**不另造第二提交点**。旧记录中缺的事实是未知，不得补成“已写”“未写”或“已清理”。关键状态写入失败不能反而增加删除或补偿权限。
- Windows 注册表、Shell 和文件系统不具备本项目可依赖的全局原子性。明确哪些变化由句柄直接阻止、哪些靠新鲜观察拒绝、最后一次可观测的成功边界在哪里、发生在该界限之后的外部变化如何处理。不要承诺抵御任意管理员伪造整套记录、所有独立证据和入口一致回退、掉电持久性或任意时刻的外部写入。**这不是忽略已能在既有注入点观察到的冲突的理由。** 不允许靠移动测试点、缩窄定义或提早声明“已完成”越过原窗口。

## 4. S5-01 · R4-A：守住提交与最后一次清理授权

**定位：** `I/flow.rs:353–423, 801–884, 903–942` 的 `install_files_frozen/verify_disk_entries/cleanup_committed/install_package`；`I/transaction.rs:1395–1417, 2047–2199` 的 `finish/cleanup`；`I/transaction/lifecycle.rs:122–183, 185–230` 的 `verify_phase/consume_seal/retain_entries/protect_targets/verify_absence`。第四轮 `entries.observe()` 在 `finish()`、`cleanup()` 外部；正式文件持续受保护，实际登记和链接并不在其中。

**原反例：** 先成功应用两个链接和登记。把 `new.lnk` 从 `new` 改成 `external`。`entries-applied` 时能正确拒绝；`before-final-mark` 时仍是 intent，之后却已 committed 才报错；`final-mark` 会保留。若改在 `cleanup-renamed`、`cleanup-after-old`、`cleanup-before-last`，三组均 `Ok(()) / pending=false`。另在同目录升级、旧登记具有效路径的场景，`cleanup-renamed` 时只写回 `values[1]` 的旧 `REG_SZ`（UTF-16LE、末尾 NUL），`DisplayVersion=0.4.1`、身份 0.4.2、观察 `(false,false)`，仍成功且无 pending。是外部注入，不是安装器主动写旧值。

**实施要求：**

1. `finish` 内部在获取完整保护、生成终态入口见证后、发布提交凭据前，对照冻结计划再读实际入口，不能复用 `complete_entries()` 之前的判断。验证最近一次检查至 `move_seal` 间的调用，包括耗时的目录/摘要读取。保留 `before-final-mark` 在有意义的位置。核验失败时不要先发布 committed；是否可回滚还要看 C 和 B。改名可能已发生、进度回写失败或读回不确定时，`commit_uncertain` 必须阻止逆向动作。
2. **开始清理、改名后、分批消费恢复材料前后、最后仍有充分凭据时**，按已提交要求完整新态、已回滚要求完整原态；新装回滚要求原本不存在的对象仍不存在，原值与新值相同认可对应终态但不用于推断阶段。保护覆盖正式六项、目标目录关系和能够可靠保护的链接；对注册表用真实的字段类型、原始值和键存在性复读。明确何时重新采样以及最后凭据保全策略，别用一次 `registry::verify_registration` 的几个展示字段替代完整快照。若用变化通知，处理观察启动、遗漏、读失败，不能把无通知等同于一致。
3. 任何已观测的终态不一致均停止消费剩余材料。旧备份已部分清理不等于可以丢掉最后的判决证据。`entries.json` 被消费后，必须能从已验证的终态见证重建预期入口，校验摘要、计划、路径和用户；仅余 checkpoint 也必须重读真实入口。若最后日志已安全消费、只剩严格空目录，不能虚构入口证据或误作一次新安装成功。设计最后消费与中断时的操作边界，区分“已核实的清理结束”和“没有足够证据确认”。
4. 即时成功、即时补偿、重启清理、v1 旧核心删除、重复维护和界面结果走相同判定。清理冲突不能转成“安装成功/可以启动/仅剩驱动重试”；已提交但清理待处理必须明确为已提交受阻，不要提示回滚或覆装。保留未知链接、非受管字段、原始证据。核对链接原始字节及目标，不仅是同一 EXE；避免写入者在最后检查后用同目标不同内容替换链接。不要在需要后续合法改写时持有阻止自己的句柄。

| 编号 | 输入与命中窗口 | 必须满足 |
|---|---|---|
| A5-01 | 复现六个链接时机及一组 `DisplayVersion`，逐一独立升级，保留时间点前后的 seal、双进度和入口读证 | 先红，改后 7 组逐项说明；提交前的已观察冲突不得发布；提交后只向前，入口不一致不得成功清空 pending |
| A5-02 | 两个方向的正常终态、无链接、同版同字节、只有登记、登记原新相同；对照在 `entries-applied`、`final-mark` 改写 | 正常真实完成；两种已知拒绝不退化；不能用原新相等替代阶段凭据 |
| A5-03 | `before-final-mark`、`decision-renamed`、双进度发布之间、发布后确认前分别改链接、改登记或读失败，进程中止后重载两次 | 可证明未提交才走未提交判定；已发布或不确定不得补偿，不能把提交失败当作没提交 |
| A5-04 | 已提交和已回滚分别在清理改名后、删除 old 与 swap/undo 之间、消费 entries 后、最后日志前改入口；含即时路径和重启路径 | 发现冲突不继续消费；末份可验证记录或等价见证还在，正式目标及第三方内容不受损；原始外物移除或复原后可按证据继续 |
| A5-05 | 逐项改变 13 个登记字段，含类型、缺值、键消失、Publisher、大小、日期、与计划相同的旧值，另加非受管值和子键 | 按完整原/新态核对，不能只验五个展示字段；未知受管变化受阻，非受管内容不写不删，不错误删除整键 |
| A5-06 | 链接缺失、新增、同目标不同字节、替换身份、目录/重解析替身、跨 SID、无法读取；终态核验后再尝试修改 | 记录拒绝码或变更实效；不可覆盖外物，解释实际可保护窗口。至少一组注入可成功并触发真正的复读拒绝 |
| A5-07 | `entries.json` 刚消费、只剩 checkpoint、末份记录消费前后、空清理目录；重复进程中断，尝试恢复和驱动重试 | 凭据充足才可继续；入口冲突不消耗最后证据，不重复写。已安全消费后严格空残留不得伪装成仍有完整入口快照 |
| A5-08 | 从安装成功/故障补偿/上次提交清理/已回滚清理四个入口执行同一冲突；含 v1 旧核心和后续启动/驱动回调计数 | 错误类别与实际提交方向相符，尚不安全时后续动作 0；保留可验证旧核心及数据，重试无二次提交 |

## 5. S5-02 · R4-B：回滚路径是首次写入的前置条件

**定位：** `I/transaction.rs:1108–1138, 1283–1285, 1422–1466, 1574–1640, 1882–2004` 的 `ensure_private_parent/commit/rollback/rollback_files/rollback_frozen_files/verify_owned/verify_staging_tree`；`I/transaction/lifecycle.rs:231–286` 的 `protect_entry_material`；`I/flow.rs:366–396, 787–797` 的两条补偿入口。`verify_owned` 对缺失会返回 `Ok`；创建过 `undo/licenses` 不代表它此时仍在。`old/` 和 `swap/` 的保护不能代替逆向目的地。

**原反例：** 在 `after-replace-install-state.json` 或 `entry-before-write` 时实际移除仍为空的 `undo/licenses`。让登记写入完成后立即报错。两组均有 14 次正向、14 次撤销；接着身份已变 0.4.1、GUI 仍 `gui-bytes`，保全 `licenses/lucide-LICENSE` 时 `0x80070003`，pending 为真，旧卸载器仍在 swap。各重载两次仍失败。正常登记失败对照应恢复 0.4.1、`old-gui`、无 pending。不要把这项误报成“备份已丢”或“安装返回成功”。

**实施要求：**

1. 建立只读的整套逆向步骤清单，逐项识别：未应用、已换出旧件但尚未移入新版、已安装新版、已换出新版待还原、已还原、新装原本不存在、身份/内容冲突。根据阶段把父目录和每个槽位分成**必须存在、必须为空缺、已确认消费、不适用**。`undo` 和 `undo/licenses` 在需要保全新版时必须为本事务创建且已确认；若目标槽位已存在，必须解释为已完成的合法步骤，不能覆盖或盲删。新装不强求旧副本，部分应用不强求未发生的动作。
2. 在首次授权入口前、即时故障开始补偿前、跨进程补偿前、首个逆向文件移动前分别确认当前能力。先全量检查再动任何一项，不能调用注册表还原后才发现磁盘不可恢复；恢复入口后还须再核实原态。核验父链、卷、目录/文件 ID、类型、ACL、存在性、源目标关系、路径长度、目录占用、共享冲突及可知的权限错误。不能用一次 `exists()`、空测试文件、探测性覆盖、盲目 `create_dir_all` 或借用第三方目录作为授权。
3. 复用已有目录保护方式或等效机制，固定根、暂存及需要的 `undo` 层级，持有到对应动作完成；目录不共享删除但应允许本事务合法子项操作。Windows 目录句柄不自动阻止新子项出现；每个实际移动仍需无覆盖、临近核验、核对实际换出对象。注意第四轮纯共享读目录会阻止自身操作的 Windows 32 失败；避免把入口前的正式文件只读保护直接带入本次必须改名的逆向操作。给出释放/重新获取次序和句柄泄漏测试。
4. 若缺陷在开始前已可见，入口写入或新补偿应为零，不得形成新的部分回滚。若执行中又发生共享冲突、外来文件、新的 I/O 错误或进程退出，不能承诺跨文件绝对原子；须保留真实已完成步骤、实际换出对象和可判定的重启方向。恢复原目录对象后可重试；同名新建对象不是原物。无法自动挽回的历史混合态应保留并给出区分阶段与相对路径的提示，不给用户删事务的建议。

| 编号 | 输入与命中窗口 | 必须满足 |
|---|---|---|
| B5-01 | 两个原移除窗口及无干预登记失败对照，逐项检查 ID、真实动作和版本 | 移除成功则不授权写入，不因预先已缺父目录先恢复身份；若被系统阻止则证明原目录仍在且可完整回滚；正常对照执行完整正反动作 |
| B5-02 | `undo` 整体、`undo/licenses` 分别缺失、同名异 ID、普通文件、重解析替身、不可访问或被占用；含保护建立前后 | 预先冲突不操作入口和正式目标；遇可解除锁，在释放后重试；陌生对象和外部哨兵不动 |
| B5-03 | 六个逆向槽位逐一放入异物、同字节不同对象、目录或已确认换出对象；再在检查与移动间抢占 | 未授权占用不覆盖，合法重启步骤不重复换出；验证无覆盖调用实际结果、源仍在何处及二次重试 |
| B5-04 | 入口写了一部分或全部后，分别在即时补偿、重启补偿、补偿后逆向首步前令后续槽位失效 | 首次发现时即停；预先失败不先补偿入口或翻转身份。若已合法补偿，再中断不重复写，不隐瞒已完成部分 |
| B5-05 | 按六项逆序，在移至 undo 之前/之后、swap 还原之前/之后以及恢复身份后退出；含新装无 swap 分支 | 重读能区分各中间态，证据完整可幂等完成；缺件或不明归属无新破坏，锁释放后可继续 |
| B5-06 | 重建原 0.4.1 身份、新 GUI、有 pending、缺 undo 子目录的历史半回滚；分别保持缺失、同名建新、移回原目录对象 | 旧现场不会被误判完成或重新允许安装；只有归属和完整条件重新可证才继续，保留个人数据，不要求用户手工建目录 |
| B5-07 | 新根、原空根、v1、v2、同版、部分应用、无入口副作用、正常升级后失败及第二次修复 | 每个实际需要的目录保护到位，合法不需要者不被强求；完成后句柄释放、无遗留占位文件、重复修复可用 |

## 6. S5-03 · R4-C：用实际执行顺序证明补偿权限

**定位：** `I/registry.rs:20–34, 67–157, 244–323, 359–409` 的 `FIELDS/planned/check_transition/restore_at/write_planned`；`I/flow.rs:326–396, 533–613, 787–840, 950–975` 的入口观察、写入、还原、重载判定；[第四轮有状态测试](../drcom4scut-rs/src/install/flow/tests/round4.rs) 的 `simulate/compensate`。`check_transition` 仅检查每个值是否分别属于旧值或新值；`verify_disk_entries` 对现代活动意图接受此类组合。**组合可能不是安装器能产生的状态，也可能没有证据表明它是安装器写的。**

**原反例：** 正式子进程 `intent`，写副作用前退出 96。键存在、旧链接还在、新链接未建；登记字段按索引 `0..12`，旧 `NoRepair` 缺失，前序有待改字段。保持不变时零补偿；只把 `values[12]` 改为 `[4,[2,0,0,0]]` 会受阻；仅改为计划中的 DWORD 1 即 `[4,[1,0,0,0]]` 时，错误执行 `undo-field-12` 并清空 pending。升级变体应构造完整旧登记及原目录，`values[1]=0.4.1`、`values[12]=null`，`entry-before-write` 只改最后一项为 1。首次检测变化且回调为 0；重载后错误删值。两种都要覆盖，不能只验证“未知值 2”。

### 6.1 统一动作模型

1. 从冻结数据生成确定的**实际变更序列**，用于正向执行、故障注入、恢复判定和动作核对。现行顺序：先按 `apply_links()` 的创建/更新组、再按移除组，只执行字节发生变化的项；再由 `write_planned()` 建立必要的键并按 `FIELDS` 顺序写不同的值。字段为 `DisplayName, DisplayVersion, Publisher, InstallLocation, InstallDate, DisplayIcon, UninstallString, QuietUninstallString, EstimatedSize, VersionMajor, VersionMinor, NoModify, NoRepair`。Publisher 保持原值，不能算作写入；按实际顺序跳过相等项，日期和大小使用冻结值，区分不存在、空值、类型、字节及键本身的创建。不得将 13 当作固定写次数。
2. 第四轮登记恢复按字段反序，链接恢复遍历原 `links.rev()`，**不必然等于创建优先的执行序列之逆**；现有测试替身的字段撤销还可能是正序。优先把生产和替身共用同一动作调度器，仅把查询、写入、删除、通知抽象为后端。新动作若采用严格逆序，说明旧版部分恢复的真实顺序如何识别；若仍用不同次序，按实际状态图判断。不能用测例自己复制的一套理想顺序证明生产正确。
3. 在统一动作计划下，明确“未准写、只持久化意图、已武装某一步但结果不确定、已核实完成到某步、补偿进行中、确认已恢复、确认未写但冲突”能观察到的状态。可采用最小持久化进度加动作前后核验，或等价可审计设计。每个权限来自**可达状态 + 独立可信证据 + 当前对象和值仍匹配**，而非任选一个。单纯的字段前缀检查只排除明显不可能的组合，不能证明零写后恰好出现的第一个新值属于本事务。不要用可回放的计数或时间戳单独授权。
4. 将首次实际写入与 `intent` 分开；在真正操作前完成最后原态核对。已确认未调用过的变化，在首次报错后和重启后都不得被反向删除；若还没来得及记录冲突就退出，缺少写入证据不能默认有权补偿。实际系统调用成功、落盘记录前中断与反向同类窗口要有清楚策略。对难以区分的外部同值写入，不凭相等断定作者；证据不充分保全，不以“所有部分登记都拒绝”替代恢复。保留可信部分写入和已还原后的幂等正对照。
5. 恢复前先全局观察所有登记、链接与文件；未知/不可读立即受阻。每步补偿前再检查目标、原始类型和当前内容；观察过期不得按旧快照覆盖新变化。检查 `restore_at` 批量读取后逐项写入、`replace_link/remove_if_target/restore_bytes` 仅凭同目标再次替换或删除的间隙。保留不受管值、子键和第三方链接，只有可证自己新建且仍为空才允许删除键；不要把失败后的回调次数等同于真实写入次数。记录 API 调用是否发生、是否产生副作用、验证及补偿各自结果。

| 编号 | 输入与命中窗口 | 必须满足 |
|---|---|---|
| C5-01 | 原 intent 子进程 96 三组：未变、NoRepair=2、仅 NoRepair=1，外加完整旧登记升级零写后重启 | 未变无需补偿；两种外来值都原样保留，动作 0；首次拒绝在两次重启后不变，不再出现 `undo-field-12` |
| C5-02 | 明确未写时，外部只改第一个有效字段、第一条链接、正确前缀或完整新值；在意图后、调用前、记录拒绝前后分别中断 | 仅靠值看似合法也不授权，未写事实可跨重启保持；已观察冲突不会被旧进度洗掉 |
| C5-03 | 每个实际正向动作前后中断，包括链接两组、键从无到有、每个会变化的字段及 API 成功但记账前退出 | 明确可信的前缀能补偿，临界不确定按设计保留或用证据解决；不得补偿未发生的动作，入口原态时不重复写 |
| C5-04 | 每一步逆向动作前后第二次中断，含只还原部分字段、链接部分恢复、全部已还原但未记标志 | 真实可达的补偿中间态可继续，不重复写已还原项；每个动作计数与终态都可重算 |
| C5-05 | 穷举小计划可观察组合；构造前序未动、末项已新、前后有洞、正反交错、缺键、类型/字节变动、不同 SID、读取失败 | 与独立参考枚举的可达集合比对，所有不可达或无权状态 0 新写；展示可达、不可达和歧义各自数量 |
| C5-06 | 原新相同、多个 no-op、Publisher 非空、跨日重启、无链接、先移除名排在创建名之前、多链接及同目标不同内容 | 不误算动作或重复写，实际生产调度与替身一致；同版和空动作可成功，跨日不重算冻结日期 |
| C5-07 | 授权后、某一条写入或补偿之前，外部更换后续字段、链接、键、非受管值或子键；模拟单步写返回失败/读回失败 | 重新检查当前操作；外物保留，不因前面已改就强行写完；不误删整键，错误明确且仍有恢复证据 |
| C5-08 | 对未写冲突和补偿进度分别回放单份/双份旧记录、早期原对象、截断/缺失辅助记录、旧读者打开新现场 | 低可信度不能换来更多写权限。最新正常现场可完成，矛盾现场两次重读不破坏；不产生第二个提交点 |

## 7. S5-04 · R4-D：旧格式清理同样必须证明归属

**定位：** `I/transaction.rs:609–922, 1657–1684, 1882–1907, 2004–2044, 2047–2199, 2233–2291` 的 `load_pending/cleanup_member/verify_staging_tree/cleanup/remove_file/delete_verified`。当前 `<3` 分支既有 `cleanup_member` 按路径删除，也有尾部固定名 `remove_file()`；只修某一个名字不够。检查其他旧格式 `persist`、`restore.tmp`、空残留、准备区和目录删除，分清旧代码和本轮引入的路径。

**原反例：** 用核实过的第二轮原 `Transaction::begin`，新装已有空根、`previous=None`、合成 next、`root_existed=true`，只生成首份活动记录，不创建 entries、不应用文件。确认 `format=2`、没有 `owned`、`filesStarted=false`，关闭原对象。第四轮重载并通过 `verify_disk_entries`，走 `recover_uncommitted`，补偿回调不应调用。分别在表中时刻独立注入 15 字节 `FOREIGN-CONTENT`；在事务外另存**独立副本**作对照，同时确认原注入位置、ID 和内容。正常及改名后较早的 `journal.next` 拒绝正确，后面三组却被删且 `Ok/pending=false`。

**实施要求：**

1. 按格式和实际阶段建立可消费对象清单。初检不存在的槽位不产生删除授权；后到的任何对象即使同名、同字节或内容可反序列化也不是本次已验证对象。`journal.next`、`checkpoint.next`、`restore.tmp`、`entries.json`、`plan.json`、主记录、备份/暂存树及目录均须分类，不能用“最后目录只剩白名单”证明归属。没有历史 ID 时，先依据旧格式能证明的阶段、摘要、结构和外部事实确定是否有资格，再绑定当次观察的对象身份。**刚发现一个文件后立即取它的 ID，不能追认此前没有的所有权。**
2. 将旧路径改为“已授权对象 → 当前路径关系和类型核验 → 同一已核实句柄消费”或等效设计。清理改名后必须仍绑定原目录，消费前识别调换、迟到、锁冲突、重解析和更改内容；父目录只删有归属的空目录。若证据缺失或存在未知项，保留它和剩余判定材料。注意原子删除原语把 `NotFound` 当成功只适用于可证明已消费或本就不需要的项目，不能通用为缺失即正常。
3. 在消费最终日志前再次检查未授权残留，防止先删最后凭据、再因目录非空才失败。明确最后检查后新对象出现时的保全和空残留策略，不能为消掉 pending 递归删目录。若兼容恢复自身需新建恢复临时对象，应用独占创建、实际成功确认、身份和内容双核验，不覆盖其他进程或以前未知的同名临时物。
4. **真实夹具与正式测试分开。** 在隔离 `legacy-gen/` 用历史实现产生磁盘样本，记录生成源 SHA-256、格式、产品版本、命令及原始 JSON。正式回归可使用审阅过的最小历史结构或脱敏、可重建的夹具，另与真实生成物交叉验证；不要导入整份旧生产模块作为常驻依赖，不要新结构改一个版本号。格式 0 或 2 若历史版本号不被当前维护工具接受，应分别展示版本守卫和能够实际进入分支的等价测试；不得篡改真实样本冒充成功。格式 3/4 涉及真实 NTFS 对象身份时原地生成、同根切换读者，不靠普通复制保留 ID。

| 编号 | 输入与命中窗口 | 必须满足 |
|---|---|---|
| D5-01 | 格式 2 原始 5 组：无干预；改名后 `journal.next`；`cleanup-after-old` 各注入 `journal.next`、`restore.tmp`；改名后 `entries.json` | 正常清理；其余 4 组未获授权对象仍在原处、字节及 ID 不变、pending 可定位。较早拒绝不可退化 |
| D5-02 | 同类格式 0 真实旧记录和格式 2 完整、部分、准备、已回滚、已提交清理；区分实际可达分支与先被版本守卫拒绝 | 每种可证明的正常对照可处理或按旧版契约处理；冲突不得删除。不能用提前版本报错代替目标分支测试 |
| D5-03 | 枚举旧清理固定名及 `new/old` 成员，在核验后、改名后、删除之间、最终日志前加入或替换 | 对未授权对象不调用按名删除；保留真实位置/ID、其他未知内容及剩余判决证据 |
| D5-04 | 对原已授权成员原位改内容、同字节换对象、硬链接别名、同名目录、重解析替身、只读和共享锁 | 证明消费的是正确对象且不伤外部哨兵；对象调换受阻，锁解除后仅处理仍可信的对象 |
| D5-05 | 初次受阻后两次重载，外来同名项仍在、被再次替换、仅移走测试注入，另在清理半途再次退出 | 不把迟到对象在下次初检时认成原始所有；证据充分可继续，无证据维持可诊断受阻，不重复补偿 |
| D5-06 | 真实格式 3 双早期原对象配新入口、可信提交/活动/回滚；第四轮真实格式 4 进度和阶段冲突、正常清理及仅 checkpoint | 保留旧版可证的恢复能力，拒绝降级或冒领，不能让旧分支按名字消费新证据 |
| D5-07 | 旧兼容临时对象创建失败、发布前被占、最后记录前出现未知项、新装空根与原有空根、多个 pending | 失败创建不授予删除权；不递归删除、不扫工作区外路径；未知材料不消失，多 pending 不开始写入 |

## 8. S5-05 · 四项修复的交叉验收与防回归

单个函数返回错误不等于整体安全。按下表使用**同一个正式事务执行链**，合成系统 I/O，真实临时磁盘。至少一个即时路径、一个跨进程恢复和一个清理重启完整走过新增的每种授权。对结果另写只读核验器或人工独立脚本，按历史快照/预期动作比较，而非调用待测的 `observe/verify_recovery` 作为唯一裁判。

| 编号 | 场景 | 判据 |
|---|---|---|
| X5-01 | A×C：入口零写冲突后重启，合法部分登记后再变更，提交决定前后真实入口偏离；再回放旧进度 | 先区分提交方向，再判断可归属；不能因为内容是计划值而自动补偿，不能已提交又反转 |
| X5-02 | B×C：部分登记后 undo 缺失，先恢复必要目录再加入外来字段，反过来再做；正反序中断 | 任何一个必要条件不满足均无新增破坏；全部恢复可信后只做必要剩余动作，动作与文件读盘相符 |
| X5-03 | A×D：终态清理中入口和暂存树同时变化；先解除一种，再解除另一种；含新格式和可达旧格式 | 不被第一个错误掩盖第二个；证据未确认前不释放最后凭据、不重复补偿、不认领陌生文件 |
| X5-04 | 格式兼容、凭据切换、日志两次发布、未知格式、多个 pending；进程首次及再次中断；清理后再同版修复两次 | 正常可恢复，矛盾受阻，IDs/SID/数据/哨兵不变。发布前后方向正确，无保护句柄泄漏；旧维护工具不能误消费新现场 |
| X5-05 | 200 UTF-16 单元含中文、空格和代理对；提交和回滚在清理改名后退出 90，父进程恢复；含 undo、最长新证据名、旧格式路径和既有 15 组边界 | 重测原 295/297 单元内部路径及本轮新增最长组合，六项及身份正确；201 在请求退出前拒绝，不缩短 200 支持，不依赖开启系统长路径 |
| X5-06 | GUI/CLI 共用逻辑、`reserve_for_install`、`src/bin/setup.rs::worker_main` 的 driver_only、`delete_owned`、`run_uninstall_with`；模拟坏盘、入口冲突、用户取消、锁冲突 | 无新安装、启动、迁移、驱动或卸载副作用；可读失败尽量在请求退出前返回。正常安装后驱动缓存失败仍可单独重试。只用替身，不触发真实维护事件 |

- 用例间清空故障钩子、校验子进程退出及等待边界，至少另跑一次完整第五轮串行筛选；并行全库失败时不得靠串行重跑抹掉原日志。保存独立读证的 `cases.csv` 或 JSONL，**36 个组号**每组列具体测试全名、子场景、状态、断言、证据路径和实际匹配数。一个函数覆盖多个组可以交叉引用，不重复累计通过数。验证器用显式失败，Python `-O` 下仍要拒绝零匹配、缺行、重复、错序、未命中窗口、无效注入和错误成功。
- 重点保留第四轮 `round4_stateful_entries`、`round4_consumed_entry_restart`、`round4_entry_guards_span_first_write`、`round4_invalid_entries_before_write`、`round4_committed_replay`、`round4_decision_identity_and_replay`、`round4_publication_interruptions`、`round4_terminal_handles_and_retry`、`round4_long_cleanup_restart`、`round4_preparation_collision`、`round4_prepare_ownership`、`round4_entry_evidence_matrix` 等 17 个应用测试；子进程历史参考 49 次，不硬编码为新增总数，逐个说明原语义及调整。旧测试 `intent` 只说明没有入口副作用，不是所有意图都可安全补偿；原测试的对照不得删除。
- 保留第四轮 W01–W05、J01–J06、K01–K05、P01–P04、E01–E05、M01–M04，原 R1–R7、第二轮 T01–T07/N01–N05 和第三轮 A01–A04/B01–B07/C01–C04/D01–D06。重点复查旧日志不降级、准备区冲突、旧备份与同名目录、缺载荷零入口、真实换出对象、用户数据和旧核心、无 Success 不误报、DHCP 切代、手选 GUID/接口、等待网络不重复建线程、停止回收和批准图标。若某历史矩阵不在当前全库内，明确补跑或列缺口，不靠“全库绿”替代。

## 9. S5-06 · 最终离线门禁和本地生产候选

下列均为**执行模板，不是已运行成绩**。使用本机已缓存的固定 nightly GNU、GNU Binutils、Python 3 和 Pillow。每条命令独立记录完整参数、cwd、profile、源码/target、开始结束时间、stdout/stderr、退出码、实际测试二进制、匹配与结果，保留失败轮次。模板只做退出码和最基本前置检查，不能代替捕获日志、人工确认或测试名核对。可用单独的离线包装器保存进程原始字节。Windows PowerShell 5.1 重定向可能为 UTF-16LE，保存原文件，解析时处理 BOM。

### 9.1 原样与最终测试

从相应源码根开启新的 PowerShell，`TL5_WORK` 指向预先核实的短 ASCII 新证据根 W；`TL5_BATCH` 可用 `plain` 或 `final`，每次重跑用不同目录，严禁指向 probe。基线只跑核心离线及应用离线等适用命令，**不是**在第四轮找 `round5_`。下面是最终轮用法。`Check5` 只接在成功启动的外部命令之后，不把 `LASTEXITCODE` 用于普通 PowerShell cmdlet。

```powershell
$ErrorActionPreference = 'Stop'
$repo = (Get-Location).Path
$gui = Join-Path $repo 'drcom4scut-rs'
$core = Join-Path $repo 'drcom4scut_0.3.1\vendor\drcom4scut-0.3.2\Cargo.toml'
$tc = '+nightly-2026-09-06-x86_64-pc-windows-gnu'
$t = 'x86_64-pc-windows-gnu'
if (!$env:TL5_WORK -or $env:TL5_BATCH -notmatch '^(plain|final)(-[0-9]+)?$') { throw 'Review W and choose a new batch' }
$work = (Resolve-Path -LiteralPath $env:TL5_WORK).Path
if ($work -match '[^\x00-\x7F]' -or !(Test-Path -LiteralPath $core) -or !(Test-Path -LiteralPath "$gui\publish-setup.ps1")) { throw 'Check paths' }
$batch = Join-Path $work ('run-' + $env:TL5_BATCH)
if (Test-Path -LiteralPath $batch) { throw 'Use a fresh batch' }
New-Item -ItemType Directory -Path $batch | Out-Null
$env:TEMP = Join-Path $batch 'tmp'
$env:TMP = $env:TEMP
$env:LOCALAPPDATA = Join-Path $batch 'appdata'
$env:CARGO_TARGET_DIR = Join-Path $batch 'test-target'
$env:CARGO_NET_OFFLINE = 'true'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:PYTHONDONTWRITEBYTECODE = '1'
$scratch = Join-Path $batch 'scratch'
New-Item -ItemType Directory -Path $env:TEMP,$env:LOCALAPPDATA,$scratch | Out-Null
function Check5([string]$step) {
    $code = $LASTEXITCODE
    "$step`t$code" | Add-Content -LiteralPath "$batch\exits.tsv" -Encoding UTF8
    if ($code -ne 0) { throw "$step failed ($code)" }
}
Get-Command cargo,rustc,windres,ar,objdump,python,powershell.exe
& rustc $tc --version --verbose; Check5 'toolchain'
& python -c 'import PIL; print(PIL.__version__)'; Check5 'Pillow'
Set-Location -LiteralPath $gui
& cargo $tc test --locked --offline --target $t --manifest-path $core --features offline-tests --lib; Check5 'core offline'
& cargo $tc test --locked --offline --target $t --features offline-tests --lib --bin drcom4scut-Setup --bin uninstall; Check5 'app offline'
if ($env:TL5_BATCH -like 'final*') {
    & cargo $tc test --locked --offline --target $t --features offline-tests --lib round5_ -- --test-threads=1 --nocapture; Check5 'round5 app'
    foreach ($filter in 'round4_','round3_') {
        & cargo $tc test --locked --offline --target $t --manifest-path $core --features offline-tests --lib $filter -- --test-threads=1 --nocapture; Check5 "core $filter"
        & cargo $tc test --locked --offline --target $t --features offline-tests --lib $filter -- --test-threads=1 --nocapture; Check5 "app $filter"
    }
    & cargo $tc test --locked --offline --target $t --manifest-path $core; Check5 'core default'
    & cargo $tc test --locked --offline --target $t --manifest-path $core --no-default-features --lib; Check5 'core library'
    & cargo $tc test --locked --offline --target $t --lib --bin drcom4scut-Setup --bin uninstall; Check5 'app default'
    & cargo $tc test --locked --offline --release --target $t --lib; Check5 'app release'
}
```

逐名比较 295 个既有通过和 6 个忽略，不能只比较总数。新增专项测试如位于独立 bin、集成测试或脚本则显式补跑；核查 [Windows CI 定义](../.github/workflows/tidelink-windows.yml) 是否实际涵盖，不触发远端。核心本轮没有新功能，不要求虚构 `round5_` 核心命中。专测、不同 profile、故障点、子进程和早期失败后的重跑不得叠加为唯一通过数。

### 9.2 长测、资源与结果复算

仅在最终测试环境、`G/` 下接续。两个输出目录必须未存在；不要并发链接仍运行的宿主。正式验收用 Release 离线宿主，不运行正式 GUI 或交互预览。

```powershell
if ($env:TL5_BATCH -notlike 'final*') { throw 'Final batch only' }
& cargo $tc build --locked --offline --release --target $t --features offline-tests --example session_smoke --example icon_asset; Check5 'hosts'
& cargo $tc build --locked --offline --release --target $t --example ui_preview; Check5 'preview build only'
$examples = Join-Path $env:CARGO_TARGET_DIR "$t\release\examples"
& "$examples\session_smoke.exe" --cycles 100 --rounds 1 --out "$batch\session" 1> "$batch\session-100.log" 2> "$batch\session-100.err"; Check5 '100 sessions'
& "$examples\session_smoke.exe" --cycles 1 --rounds 4 --out "$batch\faults" 1> "$batch\faults-4.log" 2> "$batch\faults-4.err"; Check5 'four rounds'
& python -O .\scripts\verify-session.py "$batch\session-100.log" --cycles 100 --rounds 1; Check5 'verify 100'
& python -O .\scripts\verify-session.py "$batch\faults-4.log" --cycles 1 --rounds 4; Check5 'verify 4'
& python -O .\scripts\test-verify-session.py -v; Check5 'parser tests'
& "$examples\icon_asset.exe" "$batch\generated.ico"; Check5 'icon generation'
& "$examples\icon_asset.exe" --probe-resource "$batch\icon-probe"; Check5 'icon resources'
& python .\scripts\check-icon.py "$batch\generated.ico"; Check5 'icon comparison'
& powershell.exe -NoProfile -File .\scripts\test-resolve-preview.ps1 -Scratch $scratch; Check5 'preview paths'
```

要求 113 条 `100+12+1` 和 56 条 `4×(1+12+1)`，逐轮逐行验证序号、角色、故障种类、资源样本、`endpoints=0`，各轮正常停止小于 3000 ms，`BlockedOpen` 故意等待至少 3000 ms 且释放后才回收。按同一 `stop_ms` 取排序下标 `n/2` 和 `((n-1)*95)/100` 的整数部分及最大值，正常与故障/恢复分开；独立复算并保存负例。第四轮 Sol Release 正常为 62/93/206 ms、独立调试宿主 61/62/71 ms，仅为对照，不设成逐毫秒阈值。分开记录线程、句柄、私有提交、工作集、唤醒及负载，不以一次 +1 判泄漏或证明无泄漏。批准的 `resources/app.ico` 不得被 SVG 生成对照覆盖，逐帧差异须读结果，不只看退出码。

### 9.3 通过后才构建新的本地候选

**人工停止点：** 先核实四组原故障、正常对照、36 组验收、自测反例、全量测试、两组长测及资源结果，确认没有未解释的失败和注入物。以下步骤只在确认后执行。最终候选须从经核实的第五轮未注入源码、独立全新默认特性 `prod-target/` 产生；清空测试/嵌入覆盖变量，产品脚本自己按规则设置嵌入载荷。若需先诊断，使用不同名字和目录，不移作最终交付。

```powershell
if ($env:TL5_BATCH -notlike 'final*') { throw 'Final batch only' }
$prod = Join-Path $work 'prod-target'
$payload = Join-Path $work 'payload-delivery'
$release = Join-Path $work 'release-delivery'
foreach ($dir in $prod,$payload,$release) { if (Test-Path -LiteralPath $dir) { throw "Not fresh: $dir" } }
$env:CARGO_TARGET_DIR = $prod
& powershell.exe -NoProfile -File .\publish-setup.ps1 -BuildDirectory $prod -PayloadDirectory $payload -ReleaseDirectory $release; Check5 'setup package'
& powershell.exe -NoProfile -File .\publish-portable.ps1 -ReleaseDirectory $release; Check5 'portable package'
& python .\scripts\verify-native-release.py $release $payload; Check5 'native verification'
& python .\scripts\test-verify-native-release.py $release $payload $scratch; Check5 'negative cases'
& python -O .\scripts\test-verify-native-release.py $release $payload $scratch; Check5 'optimized negatives'
& python .\scripts\test-verify-source.py 63b76f06e7c3a947d0b97e4e324148cca57883d9 $scratch; Check5 'historical source verifier'
Get-ChildItem -LiteralPath $release,$payload -File -Recurse | ForEach-Object {
    [pscustomobject]@{Path=$_.FullName; Bytes=$_.Length; SHA256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash}
} | Export-Csv -LiteralPath "$work\artifacts.csv" -NoTypeInformation -Encoding UTF8
Set-Location -LiteralPath $repo
& git -c core.whitespace=cr-at-eol diff --check; Check5 'whitespace'
& git status -sb; Check5 'status'
& git diff --cached --stat; Check5 'index'
& git check-ignore -v handoff.md; Check5 'local handoff'
```

- 历史源码验证和末尾 Git 检查在实际仓库运行；若用无 `.git` 副本打包，应显式切回经过核实的实际 `G/` 和仓库根再跑相应命令。历史校验只证明 0.4.1 的 225 个 Git blob 和 5 组反例，不能当作 0.4.2 源码包验证。禁用 `-UpdateUnversioned`，不生成冒充正式版的源码 ZIP 或发布总清单。
- 六项交付：`release-delivery/TideLink-0.4.2.exe`、`release-delivery/setup/TideLink-Setup-0.4.2.exe`、`release-delivery/TideLink-Portable-0.4.2-win-x64.zip`、`release-delivery/SHA256SUMS-native-0.4.2.txt`、`payload-delivery/drcom4scutGUI.exe`、`payload-delivery/uninstall.exe`。逐项重读路径、字节、SHA-256，核实与本轮构建原件相同，GUI 外发/载荷/ZIP 唯一入口字节一致，Setup 中 GUI 与卸载器各一次。确认旧发布目录与前四轮交付未覆盖。
- 三个 PE 的 AMD64、TideLink、0.4.2.0、PerMonitorV2、GUI `requireAdministrator`、Setup/卸载 `asInvoker`、十档图标、导入、系统字体、许可、无独立认证核心。普通和 `-O` 各至少 12 个发行反例。查 ASCII/UTF-16LE 测试哨兵、`review_only_`、历史夹具、子进程入口、故障开关和模拟凭据；不能只靠字符串缺失证明特性正确，另核对构建命令及输入。最终验证后若再动代码、资源或脚本，重跑受影响的测试和产物验证，旧轮次不得混作最终结果。

## 10. S5-07 · 仅在另行授权后进行的实机验收

这不是默认实施步骤。当前报告必须标“未授权/未执行”，不调用真实安装入口验证。收到相应授权后先用可回滚的 Windows x64 VM、专用账号、隔离桌面和合成凭据，分别记录 OS、磁盘、策略、权限、系统日志与脱敏证据。

1. 新根/原空根、0.3.x v1、0.4.0/0.4.1 v2、同版修复，GUI 和 CLI，原安装位置、200/201 路径边界、SID、偏好、合成 DPAPI、自启、旧核心和卸载。核实管理员/标准用户、跨账号、真实注册表 64 位视图、所有者和 ACL、公共与用户桌面/开始菜单链接。
2. 在快照 VM 对 A/B/C/D 的重点窗口用真实锁、真实登记和链接验证；核对最后凭据、取消、共享冲突、进程中止、二次中止与恢复。只对授权测试目录和测试入口注入。普通进程退出不等于断电，恢复 VM 快照不算产品自行恢复；真实硬断电需专门授权与数据保护方案。
3. 驱动缓存失败、只重试驱动、UAC、重启；交互桌面的托盘、首次便携、100 次窗口收放、DPI、Explorer 重建。物理双网卡默认 A 手选 B、同异 MAC/IP、VPN、DHCP、休眠和重开，分别验证 EAP、DNS、UDP、Logoff 的实际出口；获准校园网的心跳、夜间等待、长时间稳定性及历史 10022 定位。模拟报文、回环、`local_addr()` 不能代替这些证据。
4. 真实 CI、最终提交、源码包、签名、标签、推送与正式发布各自另行确认。通过本地验收不自动取得任何一项授权。

## 11. 最终交付、退回和回退要求

在 `G/TIDELINK_0.4.2_ROUND5_REPORT.md` 新建第五轮报告，不改前四轮报告。必要时更新 [Windows 说明](../drcom4scut-rs/README.md) 中用户可见的恢复提示；`handoff.md` 只补本轮当前任务区并保持排除。不得把计划或历史输出写成第五轮实测。

1. **逐项结果。** S5-01～07、R4-A～D、36 组编号逐一对应入口、红测、修复文件/函数、绿测、命中次数、退出码、证据路径、未测范围。列出原 19 组现场前后对照，至少保留一份可独立读回的错版、缺 undo、零写冲突和旧格式外物记录及其修后结果。给出可观察边界、阶段/动作决策表、兼容清单、保持不变的产品契约、生产与测试替身的差别及残余风险。
2. **可追溯。** `W/` 至少保存 `before/`、`before.csv`、`initial/`、`transaction-design.md`、原样/探针/红测/最终全量及失败重试原始日志、`red.diff`、`cases.csv` 或等价 JSONL、`exits.tsv`、独立复算、`round5-changes.csv`、`round5-new-files.csv`、`round5.diff`、`artifacts.csv`、`evidence.csv`、`report.csv`。记录本轮新增、修改、缺失、每项前后字节及 SHA-256、六项候选绝对路径和摘要；报告本身另列避免自引用。未交付候选时写原因，不拿第四轮旧包填表。证据不要含真实账户、令牌、凭据或用户配置。
3. **复核与回退。** 从第五轮 `before/` 另建无 Git、无外链副本，`git -c core.autocrlf=false apply --check` 后实际重放第五轮差异并逐字节复核，含未跟踪新增文件。不要改变全局行尾设置；既有 CRLF 与本轮新增空白问题分别说明。每批保存独立差异，列 A/B/C 和 D 的共用依赖。开发回退仅经确认后按本轮独有变化操作；现场先盘点所有未决格式和新凭据，禁止用不认识它们的旧安装器覆盖、删 pending 或清用户数据。无法安全自动处理时给保全和匹配维护工具指引。
4. **任一即退回：** 入口不一致却成功或清掉最后可用证据；提交后降级；未写过的动作被补偿；预先可知无回滚能力仍写入口或先翻转身份；陌生对象被删；正常恢复被一律禁止；重启比首次失败获得更多无依据权限；关键故障未命中、既有用例被移除或只报总数；候选无法对应最终源码。证据缺失、真实兼容分支未覆盖或权限相关未测须明示，不得用假阳性换通过。
5. **最终状态：** 本地关键项未完成写“第五轮未通过，保留现场，禁止发布”；全部本地门禁通过也只能写“第五轮本地候选，待独立复审及授权实机验收，禁止正式发布”。交还时先给结论、四个原失败是否闭环、仍阻塞的事项和证据根，再附详细报告路径。
