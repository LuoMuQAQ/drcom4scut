# Sol 第三轮修复任务书 · TideLink 0.4.2（Windows x64）

**请直接实施、补回归、构建本地候选并交付证据。** 本轮只收敛第二轮独立复审发现的 5 个问题。版本仍为 **0.4.2**，不重做界面或认证协议。最重要的验收条件：**恢复返回成功时，旧版或新版必须完整；不能判断时，保护现场，不得删掉唯一恢复副本。** 本任务不授权发布。

## 1. 接手基线与安全边界

先读本文件、[第二轮报告](../drcom4scut-rs/TIDELINK_0.4.2_ROUND2_REPORT.md) 第 3–9 节、[第二轮任务书](SOL_TIDELINK_0.4.2_ROUND2.md) 的 T01–T07 / N01–N05、[第一轮任务书](SOL_TIDELINK_0.4.2.md) 的 A2/B1/C1 和本机 `handoff.md`。本文件规定本轮增量；前两轮已通过的功能仍是约束，不能靠删除测试或放宽判断使新测试通过。

- **起点是当前工作区而非 Git 标签。** 编写时 `main` 的 `HEAD` 为 `63b76f06e7c3a947d0b97e4e324148cca57883d9`（0.4.1）。0.4.2 两轮实现尚未提交，有 68 个受跟踪文件改动和多项新文件。不要用 `git archive HEAD`、只复制 `git diff` 或另检出旧标签代替。若接手时状态变化，先比对；保留用户后续修改，不强制同步。
- 记录 `git status -sb`、`git rev-parse HEAD`、`git diff --stat`、`git diff --cached --stat` 和未跟踪清单。建立第三轮独立证据根，保存拟修改文件的原始字节、相对路径和 SHA-256，涵盖未跟踪源码、脚本、工作流和文档。结束时只比较接手快照与交付工作区，另列新增文件。前两轮报告、候选和审查证据只读保留。`handoff.md` 已更新为第三轮入口，与第二轮快照不同是预期变化，仍由 `.git/info/exclude` 排除。
- 路径缩写：`G/` = `drcom4scut-rs/`；`I/` = `G/src/install/`；`U/` = `G/src/ui/compact/`；`C/` = `drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/`。GUI 使用 `C/` 的 `drcom_core`，不是仓库根 `src/`。行号基于第二轮末，优先找函数名。
- 现用工作站可能依赖客户端联网。**仅允许无真实产品副作用的离线测试。** 不运行正式 GUI、Setup、卸载器，不唤醒、停止现用实例或尝试切换其网卡，不操作真实网卡、路由、驱动、凭据、安装树、产品登记、任务、Run 值与系统快捷方式。禁止下载驱动、真实认证、对外 DNS/UDP、提升权限和无筛选运行 `--ignored`。重定向 `LOCALAPPDATA` 不会隔离 HKLM、计划任务或全局事件。测试只用本轮临时目录、合成身份/配置、独立实例名、可注入系统操作、模拟设备和限定回环的临时端口。不得打印真实账号、密码、SID、MAC、令牌或认证报文。
- 保持 TideLink 大小写、「潮生」图标、352 × 392 DIP 原生紧凑界面、托盘常驻、静默自启、按需创建窗口和单进程认证。保留 `drcom4scutGUI.exe`、`uninstall.exe`、`PRODUCT_ID=drcom4scutGUI`、安装身份 v1 读取/v2 写入、原 `installId`/`originSid`、`data/users/<SID>`、旧便携数据路径、`settings.v1.dat`、DPAPI 熵、启动项、单实例/退出事件、卸载子键和 CLI 参数。**恢复日志的格式不是安装身份的版本。** 不改线上报文、认证算法、服务器地址/端口规则、心跳周期、夜间等待、用户配置格式或独立 CLI 的既有选卡语义。
- 不做历史资源清理、全库格式化、无关依赖升级、界面改版或新常驻服务。不要 `git clean/reset/restore`，不要暂存、提交、推送、打标签、签名、上传、发布或触发远端 CI。保留 `docs/logo-*/`、所有旧任务书、历史发行目录及其他未跟踪资料。先检查空间，使用全新短 ASCII 临时根及不同的测试/生产 target；空间不足时换授权路径，不清别人的缓存。

## 2. 范围、执行顺序与复审证据

| 编号 | 批次 | 优先级与证据 | 交付判断 |
| --- | --- | --- | --- |
| S3-01 | A | P0，子进程中断 + 同事务有效旧日志注入 | 不能把部分恢复当成成功，不能丢唯一备份 |
| S3-02 | B1 | P1，私有目录内注入同名陌生对象 | 清理须证明对象归属，独占创建失败不能获得删除权 |
| S3-03 | B2 | P1，升级期间注入缺失或并发改写 | 冻结旧状态，替换及补偿时不覆盖后来写入的对象 |
| S3-04 | C | P1，无并发注入，实际文件流程长路径失败 | 可接受的目录必须全程可用；不支持的目录在请求退出前拒绝 |
| S3-05 | D | P1，源码确认绑定缺口 + 回环观察，未证明物理串卡 | 手选设备的源地址、接口、UDP 传输与设备代次一致，核实 DNS 路径 |
| S3-06 | E | 必做，本地回归与构建 | 新旧回归、离线长测、发行验证、差异、哈希和报告齐全 |
| S3-07 | F | 发布前必须，另需授权 | 实际 Windows、UAC、驱动、桌面及网络证据；无授权明确未实测 |

**顺序：** 快照 → 原样基线 → 故障复现 → 正式失败测试 → A/B1/B2 → C → D → E。A 先定义完整旧状态、阶段和恢复判定，B1 实现归属与清理，B2 贯穿安装调用链及替换窗口。三项共用日志设计，不要连续引入三种过渡格式；条件具备后一起验收。C 依据最终命名及最大路径开销验收。D 独立修复。F 不得在现用机器上自行执行。每一批先跑局部测试，再跑跨批次回归；失败不能阻止其它独立问题的只读分析，但阻止宣称整体通过。

### 2.1 证据位置和可信范围

- Sol 第二轮证据：`C:\Users\huzhe\AppData\Local\Temp\opencode\tidelink042-round2-32c3a9b9131e493eb33c76f3d1f34398`。只认 `release-verified/` 和 `payload-verified/` 为第二轮最终产物，`before/` 为第一轮末快照，**不是第三轮起点**。
- 独立复审证据：`C:\Users\huzhe\AppData\Local\Temp\tidelink-r2.Dnis7J5R`。读 `README.md`、`extra.log`、`loop.log`、`checkpoints/*/{earlier,latest}.json`、`review-only.diff`。在证据目录用 Git Bash 的 `sha256sum -c SHA256-reviewed.txt` 验证；探针差异的 SHA-256 为 `fa64db74c00a47e1ddf6f4b020038f7cbbfa922b8569e99f8645fe9b2f80491e`。若已清理，按本文件各节重建；不得假称复跑了已丢失的原探针。
- **该 diff 仅作复现实验，不能应用到真实工作区、作为产品修复或用于打包。** 它把真实枚举换为空列表、改了 UDP 绑定端口和测试名。先在未改副本跑原测试；需要原样重现时，另建无 `.git` 的一次性副本，包含当前 `G/`、`C/`、`LICENSE` 和所需同级文件。可从仓库根用 `git ls-files -co --exclude-standard -z -- drcom4scut-rs drcom4scut_0.3.1/vendor LICENSE` 生成复制清单，按工作区实际字节复制。检查副本不在仓库内部、不含真实设置或指向外部的链接，独立设置环境和 target。仅在副本根检查 `git apply --check --ignore-space-change <探针绝对路径>` 后再于该副本应用并执行审查 README 的两条筛选命令。不要把旧日志里保存的绝对路径拿来实际恢复；在新临时树生成自己的记录。
- 第二轮独立原样基线：核心 41/1、GUI 201/3、Setup 6/1、卸载 4/1，共 **252 通过、6 忽略、0 失败**。另有 100 正常 + 13 故障/恢复，端点归零。额外探针不计入 252：GUI 库 8 项中 5 个安全断言失败，2 个路径观察项没有断言成功，1 个实际控制器节流探针通过；核心另有 1 个回环观察项。`--nocapture` 的输出是观察证据，不等于所有观察结果正确。

### 2.2 把观察改成能阻止回归的测试

| 原探针 | 第三轮正式验证 |
| --- | --- |
| `review_only_prior_checkpoint` | A01–A04：保留完整日志对照，旧记录与磁盘不一致时检查最终安装树及备份，不只看 `Err` |
| `review_only_foreign_backup` | B01–B03：断言占位对象的字节、路径或受保护保全位置、恢复材料、后续重试 |
| `review_only_upgrade_destination_lost` | B04：旧目录目标缺失时，首次替换及入口计数必须为 0 |
| `review_only_upgraded_target_edited` | B05：不得把预检后变化的旧文件重新采为基线 |
| `review_only_after_backup_before_replace` | B06–B07：同一变更放到最后核验与实际替换交界，保留外部改写 |
| `review_only_path_len`、`review_only_paths_via_flow` | C01–C04：底层与完整流程均要断言，完整流程为准，禁止只打印结果 |
| `review_only_actual_timer_wait` | E 的保留项：真实控制器定时与会话通知共同唤醒，空列表仍限频 |
| `review_only_guid_and_source_ip` | D01–D06：验证生产共用的真实套接字创建逻辑，不是旁路的第二个 socket |

新测试使用 `round3_` 前缀，故障点只在 `#[cfg(test)]` 或隔离离线特性中。用同步屏障、可注入文件操作和阶段信号代替碰运气的延时。每项记录旧实现为何失败、修复后命中的分支、完整断言和退出码。除已通过的对照及保留项外，先让可靠的新断言在旧实现上失败。若改变 API，保留可对照的等价场景，不能以编译错误、测试过滤为 0 或提前遇到无关错误代替红测。

## 3. A · S3-01：日志必须能解释整棵受管安装树

**位置：** [transaction.rs](../drcom4scut-rs/src/install/transaction.rs) `Journal/Change`、`begin:151`、`persist:236`、`load_pending:288–537`、`commit:709`、`finish:802`、`rollback:831`、`rollback_files:857`、`cleanup:946`；[flow.rs](../drcom4scut-rs/src/install/flow.rs) `validate_options`、`preflight_install_dir`、`install_files_with`、`recover_uncommitted:587`、`cleanup_committed:597`、`install_package:646`。

**原始反例：** 在合成 0.4.1 升级中，第一项替换前保存此事务已同步的原始 `journal.json`，第二项 `uninstall.exe` 替换后让测试子进程退出 86。父进程分别测试两次独立安装：一次原样重读，另一次仅将该次事务的日志换回第一项记录，不编辑 JSON、不跨事务交换。前者完整恢复；后者返回 `Ok(())`、`pending=false`，身份 0.4.1、GUI 旧、卸载器新，旧卸载器唯一副本消失，`prepare_install_dir` 仍通过。这是**有效旧日志故障注入**，不是普通中断必然失败，更不是断电实测。

### 3.1 先定义不可变前态，再记录进度

1. 受管顺序固定为 `drcom4scutGUI.exe`、`uninstall.exe`、`licenses/NOTICE.txt`、`licenses/GPL-3.0.txt`、`licenses/lucide-LICENSE`、`install-state.json`。只有身份最后应用。新装显式记录六项原本不存在，正常升级六项必须齐全。旧 v1 独立核心按原已核验声明单独处理，不充当第七个新版载荷。
2. 在只读预检建立完整旧状态，串联到实际事务（见 B2）。至少包含固定相对路径、存在性、类型、长度、摘要、可用的稳定文件标识、原身份/原始身份字节的校验、规范化根、事务 ID、原安装 ID/SID、根和目录状态、需要的权限及入口恢复信息。预期新版依据已验证载荷和本次序列化身份建立。不要把用户数据、凭据、任意可执行命令或任意删除路径写进清单。
3. **首次可能改变原目标前**，可信的完整前态与预期载荷必须已经落盘并可重新读取。推荐把不可变清单与可变进度分离，绑定同一事务 ID、根与格式，并验证引用关系。保留准备区 → 活动区、写入临时记录 → 同步 → 同卷原子发布、完整首份身份、固定白名单、受保护所有者和 ACL。可使用新的恢复格式如 `format=3`；不改 `install-state.json` 的 `stateVersion=2`。
4. 按步骤区分计划、备份创建、核验、替换意图、实际替换、入口开始/完成、最终提交、回滚完成和清理。明确每次写前/写后中断的磁盘可观察状态。**序号或摘要本身不能证明一份合法旧记录是最新记录。** 如果采用独立操作凭据或终态凭据，要定义它们和主日志发生冲突时的处理；不能只增加计数器、时间戳或简单地选最近修改的文件。
5. `format=0`、`format=2` 必须有独立兼容测试。正常旧事务在证据足够时能恢复或只清理；记录不足、矛盾、未知版本、多个活动事务或无法证明归属，保留现场并提示同版维护/人工复核。不能按新版默认值把老日志缺失字段解释为“不存在、可删”，也不能用拒绝全部旧事务绕开兼容。旧的严格空准备残留及已消费日志的可信空终态目录仍按已验证条件处理。

### 3.2 恢复先只读判定，最后才允许清理

恢复时，先检查目录、版本、权限、身份、快照和**全部六项**，对比目标、暂存、备份、实际换出对象及进度。校验完成之前不回写入口、不先恢复几项再发现后面矛盾，更不能先删除材料。对于尚未进入文件应用的合法阶段按阶段要求判断，不能强求所有中断日志都有六条已应用记录。

| 可观察状态 | 允许的处理 |
| --- | --- |
| 没有正式变更的准备区，证据与现场一致 | 仅撤销本次准备；不请求现用客户端下线 |
| 目标仍为旧值或新装时仍不存在，记录与暂存可解释 | 视为未替换或已恢复，逐项核验，不重复删除或覆盖 |
| 目标为预期新版，且有可信的应用记录及所需旧副本 | 未提交时按逆序恢复；旧目标原不存在时还要证明当前对象属于本次新建 |
| 日志没记某项，但目标已变、暂存已被消费或出现未解释的备份 | 有独立完整证据才可恢复；否则隔离为冲突，保留全部材料，禁止静默成功 |
| 新旧内容相同的同版修复 | 内容相等不证明文件归属或提交阶段；同时核验身份、进度、入口和对象证据 |
| 已提交 / 已回滚 | 先核实对应完整终态，再仅继续本次清理；已提交不得被旧日志降回旧版 |
| 终态冲突、未知字节、备份缺失且仍必需、无法读取或权限异常 | 返回具体阻塞原因与受影响相对路径，保留可用副本，不猜测或盲重放 |

- 入口的 `entries.json`、注册字段类型/值、快捷方式目标和原始内容也要纳入阶段判定。覆盖文件全新但入口只完成一半、入口已补偿但终态未写、清理已消费入口快照等情况。活动阶段缺少必需快照不能当作“没有入口操作”。提交判定不明时不得执行旧核心清理或驱动后续步骤。
- 正常失败、重启恢复和清理重试使用同一套校验，不能只强化 `load_pending()` 而遗漏 `install_files_with()` 内存中的直接补偿分支。只有六项旧状态及相关入口、目录和权限均恢复或按兼容策略核实时才能标记回滚完成；提交前必须核验六项新状态和系统入口。写完终态后再次中断不得使已完成的补偿被重复执行。每次消费最后一份证据前必须还有足够信息重启判定。
- 不能用版本号或合法 PE 头代替内容和归属校验。遇到冲突时让 Setup、CLI、卸载器、仅驱动重试给出一致的受阻状态，允许再次检查，但不允许绕开未决事务。输出区分「已恢复，请重新确认」「已提交，清理待重试」「状态不一致，已保留材料」及「缺少恢复副本」，不得虚报不存在的备份。

### 3.3 必测矩阵

| 编号 | 注入或对照 | 最低通过条件 |
| --- | --- | --- |
| A01 | 复审原例，独立两次子进程在第二项换完后退出 86，最新日志 vs 同事务第一项有效日志 | 对照完全恢复；旧日志完整恢复或明确受阻且唯一旧卸载器副本仍在。绝不允许混装、`Ok`、无 pending 三者并存 |
| A02 | 新装、0.4.1 升级、同版修复：第 1–6 项替换前后中断，把进度退至上一有效点或应用开始点；保留正常记录对照 | 每项比对实际字节/不存在、版本、ID、SID、入口计数、备份和用户哨兵。没有任何日志记录但目标已改变时也须发现 |
| A03 | 入口已开始、部分登记、入口已完成、最终提交前后、回滚完成、清理中断时出现较早记录；加入 `journal.next` 半写、终态冲突 | 不重复改入口，不降级已提交版本，不丢恢复依据。不可确定则原样保留；日志相互冲突不能靠文件时间决定 |
| A04 | 格式 0/2 和本轮格式，各测可信正常、未知对象、记录损坏、冲突、合法部分应用、二次恢复中断 | 兼容旧的正常恢复路径；不可信现场无破坏性操作。恢复成功后再开两次并同版修复；受阻时反复打开仍保留证据 |

子进程使用当前测试二进制、完整测试名、临时路径和专属退出码，父进程重新读盘；检查命中阶段而非将退出 101 当作中断。参数化场景分别记录，报告不要将其累加为独立 Rust 测试数。至少保留一组使用真实安装流程分支和跨进程入口替身的验证，不能全靠裸 `tx.rollback()`。

## 4. B1 · S3-02：不能删除独占创建失败的对象

**位置：** `I/transaction.rs` 的 `durable_write:106`、`ensure_private_parent`、`commit:762–781`、`rollback_files`、`verify_staging_tree:923–944`、`cleanup:946–1022` 和 `check_tree`；[acl.rs](../drcom4scut-rs/src/install/acl.rs) 的 `create_new_secure_dir`、`create_new_recovery_file`、`verify_recovery_acl`。

**复现：** 第一项 GUI 即将替换时，在测试事务的 `old/uninstall.exe` 放入非本事务内容。第二项独占创建报 Windows 错误 80，但随后 `rollback=Ok(())`、`pending=false`，那个从未成功创建的对象消失。该注入在私有事务树内且跳过管理员 ACL，仅证明清理决策错误，不代表普通用户能写入生产私有目录。

1. 将“允许出现的路径集合”与“已经证明本次拥有、允许消费的对象集合”分开。`files_started=true` 不能授予删除整个 `old/*` 的权限。备份、暂存、实际换出文件、`restore.tmp`、日志临时文件、入口快照和新建目录都要有相应的创建及清理规则。
2. 区分准备创建、独占创建成功、写入完成并核验、可用于恢复、允许清理。先有创建意图不代表创建成功；`AlreadyExists` 或身份异常不能登记成自己拥有。对进程中断在创建成功与持久记录之间的空隙，设计可核验的临时名/文件标识/阶段证据。无法判断则保留，不能以删除所有重名文件来消除重试阻塞。
3. 删除前先核验整个清理计划，再逐项重核同一对象、相对位置、类型、重解析链、所有者/权限和适用摘要。文件名正确、内容与旧版相同也可能不是自己创建的对象。对 `new/old`、`journal.next`、`restore.tmp` 等不要无条件预删。未知对象不得被跟随、递归清理或随一次失败丢失。若为保全需要改名，仍要有可定位的可信记录。
4. 保留“已创建目录只删自己的空目录”策略，特别检查 `record_created_dir()` 到实际 `create_dir` 之间被他方抢先创建的情形。不要扩大 `data`、`licenses`、旧 `.bak-upgrade`、驱动缓存和第三方同名目录的删除范围。

| 编号 | 必测故障 | 必须观察到 |
| --- | --- | --- |
| B01 | 原 `old/uninstall.exe` 冲突；再测第 1/6 项和嵌套许可，分别注入不同字节与恰好相同的字节 | 冲突对象完整保留，可定位；没有成功创建便没有删除权；不报告完整升级成功 |
| B02 | 创建前、创建后未写完、写完未确认、已确认后换对象、文件锁、目录替身、重解析点 | 可信正常残留仍可恢复；未知对象、外部目标及唯一恢复副本保留；未决清理不重复回滚 |
| B03 | `new/old`、恢复临时文件及新建目录发生归属冲突；立即失败补偿与从盘恢复两条路径 | 结果一致；同名第三方空目录也不能凭意图删除。解除人工注入的占用后，只有可核验现场才可继续 |

## 5. B2 · S3-03：从预检到实际替换保护旧目标

**位置：** `I/flow.rs` 的 `preflight_install_dir:118`、`verify_upgrade_payload:177`、`install_files_with:235–307`、`reserve_for_install:559`、`install_package:646`；`I/transaction.rs` 的 `commit:709–799`、`rollback_files`、`replace_payload:1089`。现在 `old_hashes` 在暂存后才生成，且最后一次检查目标后还会核验暂存再替换。

1. 建立一次受管原状快照，贯穿只读预检、维护锁、旧实例退出与持有防重启保护、事务初始化、文件应用及恢复。初检发现缺项/非法类型/非本安装/不支持路径应在退出请求前拒绝；取得独占维护条件后与初检复核，变化时停止并让用户重新确认。安装器自己计划中的写入按阶段单独比对，不把新值悄悄当旧值。避免仅修 `install_package` 而让 `install_files_with` 的实际事务分支重新采样。
2. 旧 v1/v2 完整升级、同版修复、新装和可信中断恢复分别判定。升级时旧 `uninstall.exe` 等受管项后来消失，不可当作新装的 `old_hash=None`。第一项替换前再次整体核对；若前态变了，不能跑系统入口或触碰仍完好的其他目标。外部已经移除的内容若本程序并无副本，不得承诺恢复，准确说明缺项。
3. **最后再算一遍哈希不能消除检查与替换间隙。** 具体方案由实现选择并注明 Windows 语义：可基于可验证的句柄与共享限制，或同卷替换时将实际被换出的对象保留到本次唯一受保护位置，再验证其是否等于冻结前态。必须处理权限合并、替换部分成功、对象原本不存在、实际换出内容与预备副本不同、换出路径已存在以及再次进程中断。不要用已存在的唯一旧备份作可覆盖的换出目标。新装保持无覆盖语义。若不能保证不覆盖后来写入的对象，转为受阻并保全其内容；不可简单取消文件占用保护或删目标后普通复制。
4. 逆向恢复也要执行等价检查。若第三方在失败后写入新内容，不能通过自动回滚再次覆盖或删除它。`rollback_files`、`cleanup` 和从盘重试必须识别同一个冲突状态。分别报告安装原错误、补偿结果、是否有可用副本、保全位置和下一步；禁止“文件缺失且其实无副本，却说已保留恢复材料”。

| 编号 | 投入的变化 | 合格结果 |
| --- | --- | --- |
| B04 | 旧版预检已通过、完整暂存后，在 `BEFORE_COMMIT` 移除**安装根**的 `uninstall.exe`，入口设置为若调用则报错；再遍历六项 | 入口调用 0、首次正式替换 0、其他五项不变；缺失和真实可恢复性说明正确。不要与第二轮删除 `new/` 的测试混为一谈 |
| B05 | 同一阶段将旧卸载器改为等长内容、其他内容、同路径不同对象，另测身份偏好变化 | 不把后来的变化认作旧基线，不静默覆盖、登记或提交；合法用户数据更新不应触发误删 |
| B06 | 在备份完成后、最后一次核验后、真正调用系统替换时注入并发写/换名；测试第 1/2/6 项 | 明确记录拦截结果；外部写入若成功，必须保留原处或可核实的保全副本。若系统拒绝并发写，证明拒绝原因及原目标不变，不能因钩子没执行而判通过 |
| B07 | 在发生替换冲突后触发登记失败、回滚再遇变化、恢复中断、目标锁定、重新打开 | 无二次覆盖；可恢复时逐项恢复；不可恢复时保留必要材料。对照无并发的成功升级和旧版连续同版修复 |

## 6. C · S3-04：路径检查必须覆盖所有内部路径

**位置：** [validate.rs](../drcom4scut-rs/src/install/validate.rs) `MAX_INSTALL_PATH=200`、`logical_normalize:49–95`、`reject_reparse_in_chain`、`validate_install_dir:200`；`I/transaction.rs` 的 `begin`、`persist`、`replace_file`、`replace_payload` 与各阶段命名；`I/acl.rs`、`I/{flow,cli,setup_window,shortcuts}.rs`、`G/src/bin/{setup,uninstall}.rs`、[build.rs](../drcom4scut-rs/build.rs) 的 Manifest。

**真实文件流程观察：** 在短 ASCII 临时根下，以完整绝对安装根字符数构造样本，`install_files(..., true)` 走文件流程和自动补偿。165/170 成功；174 在 `licenses/lucide-LICENSE`、176 在 `licenses/GPL-3.0.txt`、178 在 `licenses/NOTICE.txt`、180/185 在 GUI 处失败；190/200 在初始化失败并留下可清理准备区。全部先通过路径预检，典型错误 `0x80070003`。没有执行提权安装器，ACL API 可能更早遇到限制。这些数字是测得的样本，不是通用 Windows 阈值。

1. 列出新装、升级、恢复、回滚、清理、驱动缓存、用户 SID 目录、快捷方式、卸载及自删除辅助路径涉及的最长组合和实际 API。包括新增恢复凭据、`.tidelink-preparing-*`、活动目录、两种 `cleaning-*`、`new/old` 下最长相对文件、临时名、实际换出副本、`journal.next`。分别检查文件、目录、重命名源和目标、ACL、重解析检查的限制，不能假设 Rust 标准库和显式 Win32 调用行为相同。
2. **优先让原先可用的安装根继续可用。** 将内部受控文件路径的 Win32 处理统一，按规范化后的绝对路径和 UTF-16 代码单元计算（注意终止 NUL、分隔符和个别 API 对目录的额外要求）。如使用内部扩展路径，只在验证后、适用的系统调用边界转换，不写入身份、卸载登记、显示文本、启动命令或快捷方式；不开放用户输入设备路径、UNC、相对目录、`..`、保留名或重解析点。不要依赖修改机器长路径策略或只加 Manifest 即宣称全部支持。
3. 若不能保证整条链路，采用可解释的保守预算，依据本轮真实命名和 API 限制计算，**不得硬编码 170**。新目录不支持时，在 GUI、CLI、提权 worker 和 `reserve_for_install` 前置校验保持一致，不建根、不退出客户端、不写登记，明确提示缩短目录。已安装的长路径不能因新限制被锁死：分开新装限制和已安装身份解析，保证现有受支持目录仍可安全维护、恢复、卸载，无法安全操作时先报告具体限制与兼容方案，列为阻塞，不指导用户手删或随意移动安装树。
4. 当前 `logical_normalize` 还被 `identity::validate_state` 调用，避免把新安装的临时路径预算套到旧身份读取上。重解析检查 API 无法读取属性时，不得把所有错误都当作安全的“不存在”。长路径测试要覆盖不支持长路径的默认系统；不要只在启用了系统长路径的测试机上通过。

| 编号 | 样本与执行入口 | 断言 |
| --- | --- | --- |
| C01 | 完整根长 165、170、174、175、176、178、179、180、185、186、190、195、198、199、200，加最终预算上下各 1 和明显超长 | 每项标注实际 UTF-16 长度、最长内部路径、首个失败阶段。可接受者完整安装和清理；其余前置拒绝、无退出请求和事务残留 |
| C02 | 中英文、空格、含代理对字符、等 UTF-16 不同 UTF-8 长度、多个短路径分量 | 不按 UTF-8 字节误拒绝；单个分量超限、非法路径、重解析点仍拒绝。临时父路径过长时更换合适夹具，不得让测试空跑 |
| C03 | 最长支持目录：新装、v1/v2 原地升级、同版、最后一项锁定、日志落盘、两种清理目录、中断重试、卸载文件替身 | 实际文件流程和直接事务都验证；无混装、误删、永久 pending。对照曾被接受的长目录，特别验证身份仍能读取 |
| C04 | 非法目录/过长目录走 GUI/CLI 共用预检和独立实例退出计数替身，另列 VM 的真实 ACL/快捷方式/驱动阶段 | 退出 0 次、入口 0 次、目录无副作用；合法状态才允许进入维护；跳过 ACL 不算真实完整 Windows 验收 |

## 7. D · S3-05：手选网卡必须约束真实 UDP 出口

**位置：** [device.rs](../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/src/device.rs) 的 `AdapterChoice`、`NetworkInterface`、`Device`、`matches_interface`；`C/src/npcap.rs` 的 IP Helper / Packet 匹配及 `IfIndex`；[session.rs](../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/src/session.rs) 的 `Backend:576`、`RealBackend:597`、`run_with_backend`、`run_generation:706`；[socket.rs](../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/src/socket.rs) 的 `resolve_dns:13`、`socket_bind:69`；[offline.rs](../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/src/offline.rs) 的 `Peer::socket`、`selected_guid_survives_duplicate_mac_and_device_reopen`；`G/src/adapters.rs` 与 `U/controller.rs` 的 `session_config`。

**复审事实：** 已明确选择 B 时，Packet 设备和模拟 UDP Info 字段能够跟随 B。真实 `Backend::socket` 只收到远端 IP，`socket_bind` 绑定 `0.0.0.0`，DNS 的 `NameServerConfig.bind_addr=None`。独立观察中，B 换为 `127.0.0.2`，模拟 Info 也为 `.2`；调用生产绑定辅助函数的回环观察套接字连接 `.1` 时 `local_addr()` 仍是 `.1`。观察套接字使用临时端口，不发送认证数据，原模拟报文在内存中传递。**这是未保证源地址一致的证据，不是双物理网卡串卡或 Windows 10022 的实机复现。**

### 7.1 建立设备代次的传输契约

1. 由实际打开的 `Device` 派生不可变的本代传输信息，明确区分远端服务器地址、选中接口的本地 IPv4、规范化稳定 ID、Windows IPv4 接口索引和选择策略。保留第二轮 GUID 完整匹配，禁止按列表序号、友好名称或相同 MAC 偷换。`IfIndex` 是本代系统索引，不是永久用户身份；换址、重插、重排或索引被复用时重新取值与核验，不写进用户配置。
2. 让 `run_generation` → `Backend::resolve/socket` → `RealBackend` → DNS/UDP 创建函数使用同一代信息；更新离线后端及所有构造点。手选模式和已唯一解析到具体设备的遗留手选配置不能退回任意网卡。明确自动、显式 IP/MAC 配置、无可用地址和独立 CLI 策略，并保留原选择优先级。避免让 `cfg(windows)` 细节破坏库其他构建入口。
3. 手选时绑定实际本地 IPv4，并按 Windows 能力约束出站接口，例如用已依赖的 `windows-sys` WinSock `IP_UNICAST_IF` 或经实测等价方案。确认接口索引的网络字节序、API 调用顺序、失败处理和套接字生命周期。**同 IP 双接口仅比较源地址不够。** 在连接前后检查绑定结果、本代接口与地址仍有效，核对 `local_addr`，必要时读回接口选项或用受控路由证据确认。绑定/选接口失败、地址已移除或接口不匹配，必须关闭这次传输并进入可取消恢复，禁止偷偷改绑 `0.0.0.0`、默默走默认口或报告健康。不写系统路由、不更改全局 DNS、不要求常驻辅助程序。
4. DNS 与 UDP 分开验收。检查现有 `trust-dns-resolver` 版本实际是否使用所提供本地绑定、重试与备用 DNS 是否一致；手选时传递本代本地地址，并处理重试、解析器重建、缓存、地址族、可能使用的其他传输及同 IP 设备歧义。若现有接口不能约束同 IP 时的 DNS 出口，说明采用的可核实方案或未解决限制，无法保证时不得假称成功。不要改服务器等待规则、加入外部公共 DNS 或把 HTTP 探活当作心跳。禁止把旧代解析结果交给下一代。
5. 保持原登录报文、Info 地址字段、心跳、远端端口和正常本地端口选择契约。区分本地端口占用、接口失效、地址不可用、远端不可达和用户取消。不能把接口绑定失败当端口碰撞持续扫描；保留合理退避和可中断等待，避免 UI 阻塞或新线程风暴。错误日志只记录阶段、脱敏代次和系统错误码。Windows 10022 仍为待定位问题。
6. `device_current` 和重新打开路径应识别同 GUID 但索引变化、同 IP 不同 GUID、DHCP 换址。先撤销旧健康状态、取消解析和传输、回收旧 EAP/UDP 资源，按原规则在正确设备执行下线，再启动新代。用户断开优先，迟到的解析、UDP 回包和旧检查不能重启认证。保留 EAP Success 与完整 UDP 心跳分开判定、第二轮无网检查 2 秒下限、2/5/15/30/60 秒重试和 5 分钟冷却。

### 7.2 必测矩阵

| 编号 | 条件 | 真实断言 |
| --- | --- | --- |
| D01 | 本机受限回环：生产共用 socket 创建函数，源 `.2`、目标 `.1`、测试临时端口；仅在回环夹具内运行 | 读取**实际将供传输使用**的 socket 的源地址；不得用模拟 Info、预期参数或另造成功 socket 代替。系统不提供所需回环别名/接口能力时，记录具体错误，改用已分配回环地址和绑定失败对照，原场景留给 VM，不伪造绿测 |
| D02 | A/B 同 MAC 不同 GUID，不同 IP，先 A 后 B，再换序，明确选 B | 记录模拟 Packet 名、DNS 绑定、UDP bind 参数、实际选项调用与 Info、本代下线；只允许 B。纯模拟不得填作物理出口实测 |
| D03 | A/B 同 MAC 同 IP，GUID 与索引不同；索引复用、选接口调用失败、读回不符、默认路由指向 A | 验证使用 B 的本代索引及正确字节序，失败时绝不回退；用注入 WinSock 操作与真实 VM 双层证据，不能仅检查 `local_addr` |
| D04 | B 消失只剩 A，B 返回同时更换 IP 或索引；旧 DNS/UDP 迟到；睡眠后重开 | 旧代端点先归零，旧事件不恢复健康；重建只选 B，新 DNS/UDP 与 Info 同代，断开后无自动复活 |
| D05 | 端口占用、地址不可用、路由不可达、DNS 等待、绑定失败、切代中手动取消 | 端口和设备故障分流；记录重试次数、等待、停止时间及端点峰值，无忙循环，不产生重复认证或错误成功 |
| D06 | 自动模式、多网卡、旧无 ID 唯一/歧义 MAC、指定 IP 不属于接口、独立 CLI、离线宿主 | 旧兼容路径和显式约束均有测试。界面选项、实际设备和传输策略的差异写清楚，不改变旧配置格式 |

**本机测试限制：** 不枚举/切换真实网卡，不依赖真实 Packet 驱动或可用的外网路由。真实 socket 测试只允许显式回环地址及临时端口，不向校园网服务器、外网或真实 DNS 发包，不在测试中更改机器地址或路由；生产端口逻辑用注入替身测。模拟接口索引不能直接当作本机系统索引写入真实 socket。物理出口仍由 F 验证。

## 8. E · S3-06：复验与第三轮交付

### 8.1 命令及隔离

接手基线、本轮局部红绿测试和最终复验分别留日志。最终复验针对**不含原审查注入的第三轮源码**，新开 PowerShell，从仓库根执行。使用独立目录，不能复用旧证据。以下为命令入口，不是已执行结果。检查临时父目录、可用空间与工具链缓存，路径过长可换已授权的短本地根。每条原生命令检查退出码，另记录实际匹配数。不要以脚本最后一条成功掩盖先前失败。

```powershell
$ErrorActionPreference = 'Stop'
$repo = (Get-Location).Path
$gui = Join-Path $repo 'drcom4scut-rs'
$core = Join-Path $repo 'drcom4scut_0.3.1\vendor\drcom4scut-0.3.2\Cargo.toml'
$tc = '+nightly-2026-09-06-x86_64-pc-windows-gnu'
$t = 'x86_64-pc-windows-gnu'
$base = [IO.Path]::GetTempPath()
$work = Join-Path $base ('tl3-' + [guid]::NewGuid().ToString('N').Substring(0,12))
if (($work -match '[^\x00-\x7F]') -or (Test-Path -LiteralPath $work)) { throw 'Choose a new short ASCII build root' }
$env:TEMP = Join-Path $work 'tmp'
$env:TMP = $env:TEMP
$env:LOCALAPPDATA = Join-Path $work 'appdata'
$env:CARGO_TARGET_DIR = Join-Path $work 'test-target'
$env:CARGO_NET_OFFLINE = 'true'
$env:PYTHONDONTWRITEBYTECODE = '1'
$prod = Join-Path $work 'prod-target'
$payload = Join-Path $work 'payload'
$release = Join-Path $work 'release'
New-Item -ItemType Directory -Path $env:TEMP,$env:LOCALAPPDATA -Force | Out-Null
function Check([string]$step) { if ($LASTEXITCODE -ne 0) { throw "$step failed ($LASTEXITCODE)" } }
Get-Command cargo,rustc,windres,ar,objdump,python
& rustc $tc --version --verbose; Check 'toolchain'
& python -c 'import PIL; print(PIL.__version__)'; Check 'Pillow'
Write-Output $work
Set-Location -LiteralPath $gui
& cargo $tc test --offline --locked --target $t --lib --features offline-tests round3_ -- --test-threads=1; Check 'round3 app regressions'
& cargo $tc test --offline --locked --target $t --manifest-path $core --features offline-tests --lib round3_ -- --test-threads=1; Check 'round3 network regressions'
& cargo $tc test --offline --locked --target $t --manifest-path $core; Check 'core default'
& cargo $tc test --offline --locked --target $t --manifest-path $core --no-default-features --lib; Check 'core library'
& cargo $tc test --offline --locked --target $t --manifest-path $core --features offline-tests --lib; Check 'core offline'
& cargo $tc test --offline --locked --target $t --lib --bin drcom4scut-Setup --bin uninstall; Check 'GUI and maintenance'
& cargo $tc test --offline --locked --target $t --features offline-tests --lib --bin drcom4scut-Setup --bin uninstall; Check 'offline GUI and maintenance'
& cargo $tc test --offline --locked --release --target $t --lib; Check 'release library'
```

- 筛选 `round3_` 必须分别有实际匹配；若增加独立 `--test`、bin 或其他测试目标，明确补跑并确认 [.github/workflows/tidelink-windows.yml](../.github/workflows/tidelink-windows.yml) 实际会覆盖它们。只做本地检查，不把工作流存在等同于远端通过。依赖未缓存时记录限制，不擅自联网或升级工具链。
- 原始 R1–R7、T01–T07、N01–N05、驱动失败与单独重试、同 MAC 指定 B 和控制器离线连接/断开/重连全部保留。尤其复核 `round2_missing_staged_file_never_applies_entries`、`round2_restart_matrix_preparation_and_cleanup`、`round2_entry_interruption_restores_across_processes`、`round2_rollback_keeps_material_when_new_root_has_unexpected_data`、`round2_controller_probe_threads_wait_and_cancel`、`selected_guid_survives_duplicate_mac_and_device_reopen`、`failure_invalidates_old_udp_even_after_next_success`。改名需给出对应表。
- 控制器补一个不依赖真实托盘/枚举的集成测试，经过 `on_timer` 和 `WM_APP_SESSION`。原实测约 302 ms 内 1 次检查、6 次「等待网络」且无在途任务；边界用可控时钟断言，60 秒含首尾至多 31 次，取消后无重启。不要把空枚举替换直接留在生产代码。

### 8.2 长测、发行校验和产物

以下接续上一段的同一 PowerShell 环境。构建的是候选版，不运行正式程序。

```powershell
& cargo $tc build --offline --locked --release --target $t --features offline-tests --example session_smoke --example icon_asset; Check 'offline hosts'
& cargo $tc build --offline --locked --release --target $t --example ui_preview; Check 'preview build'
$examples = Join-Path $env:CARGO_TARGET_DIR "$t\release\examples"
& "$examples\session_smoke.exe" --cycles 100 --out "$work\session"; Check '100 offline sessions'
& "$examples\session_smoke.exe" --cycles 1 --rounds 4 --out "$work\faults"; Check 'four fault rounds'
& "$examples\icon_asset.exe" --probe-resource "$work\icon-probe"; Check 'icon resources'
& powershell.exe -NoProfile -File .\scripts\test-resolve-preview.ps1 -Scratch $work; Check 'preview path'
& powershell.exe -NoProfile -File .\publish-setup.ps1 -BuildDirectory $prod -PayloadDirectory $payload -ReleaseDirectory $release; Check 'setup package'
& powershell.exe -NoProfile -File .\publish-portable.ps1 -ReleaseDirectory $release; Check 'portable package'
& python .\scripts\verify-native-release.py $release $payload; Check 'release verification'
& python .\scripts\test-verify-native-release.py $release $payload $work; Check 'negative cases'
& python -O .\scripts\test-verify-native-release.py $release $payload $work; Check 'optimized negative cases'
& python .\scripts\test-verify-source.py 63b76f06e7c3a947d0b97e4e324148cca57883d9 $work; Check 'historical verifier only'
Get-ChildItem -LiteralPath $release,$payload -Recurse -File | ForEach-Object {
    [pscustomobject]@{ Path=$_.FullName; Bytes=$_.Length; SHA256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }
} | Export-Csv -LiteralPath "$work\artifacts.csv" -NoTypeInformation -Encoding UTF8
Set-Location -LiteralPath $repo
git -c core.whitespace=cr-at-eol diff --check; Check 'whitespace'
git status -sb; Check 'status'
Write-Output $work
```

- 长测须对应最终源码。记录 100 个正常会话和 13 个故障/恢复、4 轮重复故障、各轮结束端点、线程/句柄、私有提交、停止 P50/P95/最大、重试/回收证据。正常受控停止以 3 秒内为目标；人为阻塞未释放时不得假报结束。编译配置及不同轮次数据分开报告。后续改到相关源码必须重跑相应验证。
- 正式候选仅默认特性、独立生产 target；核实没有测试探针、注入开关、合成凭据或假后端。三份 PE 的 amd64、版本 0.4.2.0、TideLink、UAC、DPI、10 档图标、导入、许可、嵌入载荷及无独立核心均要验证。普通和 `-O` 各至少 12 个发行反例，源码工具 5 个反例。上述旧 Git revision 只用于历史验证器演练，不是第三轮源码归档。无获准最终提交时不生成冒充正式版的源码 ZIP 或正式总校验清单。
- 交付新目录中的 `TideLink-0.4.2.exe`、`setup/TideLink-Setup-0.4.2.exe`、`TideLink-Portable-0.4.2-win-x64.zip`、`SHA256SUMS-native-0.4.2.txt`、`payload/drcom4scutGUI.exe`、`payload/uninstall.exe` 的绝对路径、大小、SHA-256。独立确认分发 GUI、安装载荷及便携 ZIP 入口逐字节一致。若某项仍阻塞，明确产物仅供诊断；不复用第二轮成绩或覆盖旧包。

## 9. F · S3-07：另行授权的隔离验收

**本节是待办，不是授权。** 在报告中区分“本机离线通过”“回环观察”“隔离系统实测”“尚无证据”。不可为了消除阻塞操作现用环境。获得授权后先建 VM 快照和专用测试账号，网络故障实验只在受控网络进行。

| 环境 | 必须执行及留证 |
| --- | --- |
| 干净 Windows x64，默认长路径策略、管理员和普通用户 | 新装、已有空根、0.3.x v1 / 0.4.0 / 0.4.1 v2 原地升级、同版修复、GUI/CLI、卸载重试。验证路径边界、真实 ACL/所有者、HKLM、跨用户快捷方式、合成 DPAPI 旧凭据、单一卸载入口与自启保留 |
| 快照 VM 故障恢复 | A01–A04、B01–B07 关键边界：进程退出、最后记录落盘、真实文件锁、实际换出对象、入口部分写入、清理及恢复再次中断。普通进程中断、旧记录注入和硬断电分开记录；快照还原不能算产品自恢复 |
| 驱动和交互桌面 | 无驱动首次便携、安装后缓存准备失败、仅重试驱动、取消/重启。100 次窗口收放、100/125/150/200% DPI、主题、任务栏、Explorer 重建和持续 60 秒无网后恢复；验证不重复启动 |
| 授权双网卡测试环境 | A 默认路由、B 手选，覆盖相同/不同地址、VPN、断开 B、索引重用、B 换址返回、睡眠唤醒。以实际接口统计或获准的脱敏观测分别核对 EAP、DNS、UDP 源地址和出站接口、最终下线。保留阶段、时间、接口代号和错误码，不保存认证内容 |
| 授权校园网 | 真实 EAP Success、完整 UDP 心跳、手动断开重连、夜间等待、长期运行。10022 若出现，记录具体系统调用阶段、错误码和恢复结果；不能仅凭无复发或回环成功宣称根因已解决 |

## 10. 报告、验收决定与回退

在 `drcom4scut-rs/TIDELINK_0.4.2_ROUND3_REPORT.md` 新建独立中文报告，不改写前两轮数据。可仅在本地 `handoff.md` 当前任务区补充报告入口。涉及 vendored 核心行为时同步更新 `C/PATCHES.md` 的增量说明；用户可见路径限制、网络策略或错误提示发生变化时，更新对应说明，不将候选写成已发布版本。

1. 按 S3-01–S3-07 逐项列出「复审现象 → 红测命令和原结果 → 修改文件/函数与设计理由 → 绿测及原始日志 → 剩余风险」。给出 A01–A04、B01–B07、C01–C04、D01–D06 每行的实际测试名、匹配数和结果；若未覆盖，写明原因。对照组与故障组分开，不能把“探针成功观察到缺陷”算作产品通过。
2. 附工作区基线、仅本轮差异及 SHA-256、工具链与构建参数、测试命令/退出码、合计口径、实际候选和证据路径。不得累计重复 profile、子进程或参数化子场景。主要红绿测试和重启前后的合成日志留在独立证据目录，脱敏，不提交临时材料。
3. 记录各批回退依赖：A/B1/B2 的日志写入、读取、恢复和清理成组回退，先评估已存在的新格式未决事务；C 与最终内部命名、旧身份读取联动；D 的设备、会话、传输和测试后端成组回退。源码回退计划以第三轮接手快照为准，禁止直接回到 0.4.1 HEAD。用户的安装恢复只依据可验证前态、可信材料或获准的 VM 快照，不建议清空数据、手删事务目录或直接用旧安装器覆盖。
4. **最终明确回答：** 五项问题各自是否修复，是否仍有混装、误删、丢唯一副本、升级覆盖、路径或手选出口风险；离线套件、长测、打包和发行反例是否通过；哪些真实环境项目没有做；是否仍存在发布阻塞。任一破坏性反例、未能证明恢复一致性、明确手选却静默改走其他出口或必需实机验收缺失，都不得写“可正式发布”。即使全部通过，本轮也只交付本地候选。
