# Sol 第二轮修复任务书 · TideLink 0.4.2

**交付目标：** 在第一轮候选版上修复 3 个已复现问题，补齐事务清理、驱动结果和网卡身份的验证，重新构建本地候选包。保留版本 **0.4.2**，用独立目录和报告区分轮次。**本任务不授权发布。**

## 1. 从当前工作区接手，不从标签重新开始

请直接实施、补测试、构建并交付证据，不要只给方案。先读本文件、[第一轮验收报告](../drcom4scut-rs/TIDELINK_0.4.2_REPORT.md)、[第一轮任务书](SOL_TIDELINK_0.4.2.md) 的兼容约束和本机 `handoff.md`。本轮范围和验收以本文件为准。第一轮的 R1–R7 是保留项，不要用本轮编号替换它们。

- 编写计划时，`main` 的 `HEAD` 仍是 0.4.1 的 `63b76f06e7c3a947d0b97e4e324148cca57883d9`。**第一轮 0.4.2 实现位于未提交的工作区**，有 67 个已跟踪文件改动及多项新文件。`git archive HEAD`、只复制 `git diff` 或新检出标签都会漏掉实现。若 HEAD 已变化，先核对实际差异和当前版本，不做强制同步或回退。
- 从仓库根记录 `git status -sb`、`git rev-parse HEAD`、`git diff --stat`、`git diff --cached --stat` 和 `git ls-files --others --exclude-standard`。在本轮独立临时目录保存拟修改文件的原始字节、相对路径及 SHA-256，包含相关未跟踪文件。标明本轮新增文件。用这份工作区快照计算第二轮差异，不要把整个 0.4.1→0.4.2 差异称为本轮改动。
- 确认 `G/Cargo.toml` 为 0.4.2，`G/resources/product-name.txt`、`G/examples/icon_asset.rs`、`G/scripts/{check-icon.py,resolve-preview.ps1,test-resolve-preview.ps1,test-verify-source.py}` 和 `.github/workflows/tidelink-windows.yml` 都在。若缺少第一轮关键实现，报告缺项，不从旧版臆造基线。上一轮额外审查探针是在临时副本中执行的，**已清理，不在仓库里**。下文给出重建方法。
- 路径缩写：`G/` = `drcom4scut-rs/`，`I/` = `G/src/install/`，`U/` = `G/src/ui/compact/`，`C/` = `drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/`。行号是第一轮结束时的参考位置，优先按函数名查找。根目录 CLI 不是 GUI 使用的核心。

### 操作边界

1. 现用工作站可能依靠本程序联网。默认只做离线、无管理员副作用的验证。不得运行正式 GUI、Setup、卸载器，不能唤醒或退出真实实例、动真实网卡、认证校园网、改真实安装目录、启动项、快捷方式、驱动、产品注册表或读取用户凭据。重定向环境变量不等于隔离系统操作。只用假设备、受控时钟、临时路径、合成身份和可注入的系统操作。不得无筛选运行 `--ignored`。
2. 保持 TideLink 名称和「潮生」图标；保留 `drcom4scutGUI.exe`、`uninstall.exe`、旧 `PRODUCT_ID`、安装身份 v1 读取/v2 写入、原安装 ID 与 SID、数据目录、DPAPI 熵、单实例/退出事件、任务名称和 `--autostart`。不改线上报文、心跳周期、认证算法、驱动分发规则、独立 CLI 行为或安装器命令行兼容契约。保留进程内认证，不增加常驻进程。
3. 本轮不重做 UI、不整库格式化、不升级无关依赖、不做历史资源瘦身。禁止清空 `target/`、`release/`、现有临时构建、原报告证据或未跟踪资料。检查剩余空间；不足时换用另一个可写的纯 ASCII 临时根，不删用户文件腾空间。
4. 只交付本地修改。不要 `git reset/clean/restore`、暂存、提交、推送、创建标签、触发远端 CI、签名、上传或发布。不要覆盖第一轮 `release-handover`、`payload-handover`。没有授权的 VM 或测试网络时，继续其它工作，明确哪些结论仍不能下。

## 2. 顺序与验收门槛

| 编号 | 优先级与来源 | 第二轮必须回答的问题 | 通过依据 |
| --- | --- | --- | --- |
| S2-01 | P0，已复现 | 6 个文件少一个或内容不对，安装还能宣称成功吗？ | 新装、升级故障矩阵，真实文件和登记替身断言 |
| S2-02 | P0，已复现 | 第一次日志落盘前后中断，同版 Setup 能否安全重试？ | 子进程中断、父进程重新读取磁盘、连续两次重试 |
| S2-03 | P1，已复现 | 无网络时能否稳定等待，不再每 50 ms 建检查线程？ | 生产控制器路径、虚拟时间计数、真实线程短测 |
| S2-04 | P0 关联，静态风险 | 提交或回滚后清理被打断，会不会锁死维护或重复回滚？ | 分阶段重启、清理失败与再次清理 |
| S2-05 | P1，静态风险 | 应用已提交但驱动缓存失败，是否还能只重试驱动？ | 故障替身、结果对象、页面选择与调用计数 |
| S2-06 | P1，静态风险 | 手选的网卡是否就是最终打开和重开的设备？ | 同 MAC 不同 GUID、重排、拔插、地址变化的端到端离线测试 |
| S2-07 | 交付 | 第一轮回归是否保留，候选包和报告能否复核？ | 全套离线结果、校验、差异、证据目录、未实测清单 |

**执行顺序：** 先补 S2-01/02/03 的失败测试，记录原结果。按 S2-01 → S2-02 + S2-04 → S2-03 → S2-05 → S2-06 → S2-07 实施。初始化与清理共享恢复模型，但分别验收。每批先跑局部测试，结束后跑全量。S2-04/05/06 先确认真实调用链；如判断已有保护，用可运行反例证明，并记录为何无需改。不要为了让表格全绿而扩大删除范围或降低断言。

**上一轮独立复审参照：** 开 `offline-tests` 的核心 39 通过/1 忽略，GUI 182/3，Setup 5/1，卸载器 4/1，共 230/6；两种 Python 模式各 12 项发行反例通过。报告所列 6 个文件哈希、三份 PE 各 10 档图标均相符。这是历史参照，不是本轮成绩。不要把不同 profile 的重复执行或参数化子场景累加成独立用例数。

## 3. S2-01：缺失载荷不得提交或混装

**入口：** [transaction.rs](../drcom4scut-rs/src/install/transaction.rs) 的 `MANAGED_FILES`、`stage_file`、`commit:354–400`、`finish:402–409`、`load_pending:189–298`；[flow.rs](../drcom4scut-rs/src/install/flow.rs) 的 `install_files_with:222–311`、`install_package` 和 `EntrySnapshot`。目前 `commit()` 遇到 `hash_file(&from)? == None` 会 `continue`，`finish()` 直接写 `committed=true`，清单不足直到重载已提交日志才会被发现。正常清理则会把这份日志删掉。

### 先复现再改

1. 在 `flow.rs` 临时夹具中使用合成 0.4.1 身份和旧载荷，为新版 GUI、卸载器、许可分别准备不同字节。替换真实登记和快捷方式为有计数的回调；走 `install_files_with` 的真实事务。**在所有文件成功暂存之后、第一次正式替换之前**，仅从本轮测试事务的 `new/` 中移除 `uninstall.exe`。测试钩子按对象或阶段注入，不按文件内容、环境变量或隐藏命令行开关控制正式版本。
2. 旧现象：`Ok`，身份变为 `0.4.2`，GUI 是新版，卸载器仍是旧版，入口回调已运行，`has_pending=false`。同样输入在空目录会出现有身份却没有卸载器。新测试必须断言**失败**、未运行登记、旧版可用或新装无残缺身份。不要把探针观测到错误本身写成产品回归测试的成功条件。
3. 对以下每个相对路径重复新装及升级两种场景，共至少 12 个缺失子场景：`drcom4scutGUI.exe`、`uninstall.exe`、`licenses/NOTICE.txt`、`licenses/GPL-3.0.txt`、`licenses/lucide-LICENSE`、`install-state.json`。包括缺最后一项，证明不是边替换边发现。

### 实施约束

- 在首次正式替换前制定本次**完整、精确、不可变**的安装清单。预期长度和摘要来自已验证的 `Payload` 及本次序列化的身份字节，不是从可能已经变化的暂存文件重新计算后直接当作期望值。`MANAGED_FILES`、v2 `owned_files` 和实际打包来源要有一致性测试。身份须能解析并与本次预期版本、安装 ID、目录、SID、偏好一致。旧 v1 的独立核心不属于新版六文件清单。
- 拒绝缺失、重复、非普通文件、内容不符、异常路径、重解析点、未知项等情况。未知对象不得被自动认领或递归删除。正常首次预检失败时，不触碰任何旧版受管文件、系统登记和快捷方式；已创建的测试目录、空目录、ACL 变化按事务恢复。对受管路径在实际替换前再次核验，保留备份校验、写前日志和身份最后替换。
- 将“文件已应用”和“整次安装已提交”明确分开。文件应用完成后，在运行系统登记前核对实际目标；`finish()` 在落最终提交标志前再次确认 6 个实际目标、记录顺序、摘要、身份、必要入口步骤及登记结果。不能只比较 `changes.len()` 或只检查文件存在。`finish()` 不接受空事务、部分应用、重复提交或未完成的必需步骤。**只有最终提交成功后**才能删备份、清旧核心。写提交标志失败按未提交处理；无法确定磁盘状态时重读并保留恢复材料，不猜测成功。
- 中途失败按已应用项逆序恢复。若对象已被第三方改变或无法安全回滚，保留证据，明确「恢复未完成」，禁止宣称成功或覆盖未知内容。`load_pending` 仍需支持**未提交且只完成部分替换**的合法中断；不能把“最终必须六项”误用为“所有恢复日志必须已有六项”。
- 修改现有只暂存 1–2 个文件就 `commit/finish` 的单元夹具。特别是 `fresh_install_interruption_is_recoverable_in_another_process` 当前只暂存 GUI：改成六项齐全、真实中断在身份替换前，保留父进程读盘恢复的原用意。`failed_first_install_leaves_an_empty_retryable_directory` 应证明命中了指定故障，不是因缺少其余载荷提前返回。不要新增生产 `allow_partial` 或把 `skip_acl` 变成跳过完整性检查的选项。

### 必测故障点

| 测试条件 | 必须观察到 |
| --- | --- |
| 缺任一项、同长度错字节、错误身份、目录代替文件、额外项 | 明确报出失败阶段与相对路径；首次替换数和登记调用数均为 0；第三方哨兵不变 |
| 预检后第 2 或第 6 项消失、替换失败、最后身份被锁 | 已变更项被恢复；不能只比较主 EXE，须逐项检查旧字节及身份、用户数据、原链接与登记 |
| 入口回调成功后、`finish` 前目标消失或改变 | 不得提交；能确认归属则补偿恢复，否则保留事务、拒绝自动覆盖；不得运行提交后清理 |
| 直接对空事务、部分应用事务调用 `finish` | 返回错误，磁盘未标记提交；部分应用仍可正常回滚 |
| 全新安装、0.4.1 升级、同版修复、v1→v2 | 完整成功，原 ID/SID、DPAPI 哨兵和偏好保留，系统入口一致；再次执行仍成功 |

## 4. S2-02 与 S2-04：从首次写盘到最后清理均可恢复

**入口：** `I/transaction.rs` 的 `pending_path`、`reject_pending`、`begin:106–138`、`persist`、`set_identity`、`load_pending`、`rollback`、`cleanup:473–507`；`I/flow.rs` 的 `validate_options`、`preflight_install_dir`、`reserve_for_install`、`install_files_with:249–255`、`install_package:570–616`、`run_uninstall_with`。同时核对 `I/{acl,validate,registry,shortcuts,cli,setup_window}.rs` 与 `G/src/bin/setup.rs` 的早期返回，别只修底层 API。

### S2-02：已复现的初始化死锁式阻塞

原 `begin()` 创建 `.tidelink-transaction-<id>`，首次写入 `next=None, data_sid=None`；调用者稍后才 `set_identity()`。用空临时目录 `begin` 后立即丢弃事务对象，模拟进程在第二次持久化前终止。`load_pending` 报「事务缺少预期安装身份」，再次 `begin` 报「有未处理的安装事务」。正式验收还要让测试子进程在同一位置退出，父进程不能复用内存对象。

1. **首选：首份可被识别为活动事务的记录就完整。** 创建前构造事务 ID、规范化安装根、原身份/预期身份、数据 SID、版本、根目录原状与恢复所需信息；将完整记录写入受保护的准备区，持久化成功后再发布活动状态。不能只把 `set_identity` 搬进 `begin` 却继续先写一份不可恢复的空日志。
2. 处理首次创建目录到写完日志之间的窗口、`journal.next` 仅写一半、写完未改名、ACL 设置/校验失败、已有空安装根和本次新建安装根。为本进程遇到的普通错误设置受限清理；为进程中断设计可识别的准备状态。记录进入活动状态前不得改原有载荷、ACL 或入口。若存在暂存目录但没有可信记录，不能仅凭名称删除。建议用独立命名的准备区和可验证的阶段切换；设计要能解释为什么**自己留下的**空准备目录不会触发 `reject_foreign_occupied` 或阻断以后维护。
3. 兼容第一轮留下的同版本日志：带完整身份的合法记录可恢复。旧 `next=None` 只有在能验证事务归属、目录、权限、原阶段、无变更/无入口操作且内容严格符合空准备状态时，才允许按无副作用准备残留收尾。无法确认的现场保持原样，提供定位、备份和人工复核指引。不能一律忽略缺身份的日志。若日志格式变化，明确区分新旧格式与未知版本，不改变安装身份 `stateVersion=2`。
4. 只读预检先于退出请求。不要让普通用户界面直接写受保护日志；最终恢复由持有维护锁的提权工作进程核验。必要时占用原单实例保护，重核目标后才恢复。只需清理无副作用残留时避免无理由中断现有连接。图形和终端要能到达同一恢复逻辑，旧安装身份尚不存在时也可处理可信的新装中断。保留一般非空陌生目录拒绝规则。

### S2-04：清理中断风险须与初始化一起验收

当前 `cleanup()` 依次删 `entries.json`、`journal.next`、`journal.json`，最后删事务目录。若在最后两步之间中断，可只剩一个匹配前缀的空目录。未提交事务已完成入口恢复、但清理先移走 `entries.json` 时，下次也可能误判要再次恢复缺失的入口备份。以下是**待验证风险**，不是已经完成的实机复现。

- 建议持久记录以下语义，具体枚举名可调整：

| 持久阶段 | 下次启动允许做什么 | 禁止事项 |
| --- | --- | --- |
| 准备中，未触及正式目标 | 核实来源与无副作用后撤销本次准备 | 认领陌生目录或用空日志覆盖旧状态 |
| 文件应用中 / 系统入口应用中 | 依据可信写前记录恢复已变更项；保留未完成的恢复材料 | 把旧/新混合状态当完整安装；回滚时误删用户数据 |
| 回滚已完成，待清理 | 复核旧状态后仅清理本事务残余 | 再次反写注册表或要求已经消费的快照 |
| 已提交，待清理 | 复核完整新版，只补清理，按旧身份与内容核验遗留核心 | 退回旧版、重建旧入口、重复安装驱动 |
| 完成 | 无活动事务，后续升级/修复可执行 | 留下只能靠用户删目录解锁的正常流程残留 |

- 在删除最后一份恢复证据之前，先持久确认不再需要它。可使用同卷原子改名将已完成事务转为只待清理状态，再按白名单逐项移除。覆盖改名前后、最后记录移除后目录仍存在、目录删除失败等时点。不得在任一步丢失唯一可用的恢复副本。清理前先检查未知项，失败时区分「已提交，清理待重试」「回滚未完成」「已恢复，请重新确认」；GUI/CLI 都不能误导用户重装或直接清空目录。
- 无论何种实现，继续执行安装目录、重解析点、ACL/所有者、事务 ID、安装身份、条目集合、内容摘要及入口归属检查。保留用户数据、第三方同名文件和无日志的旧 `.bak-upgrade`。不要放宽为任意前缀自动清理，不递归删除未知目录，不让恢复逻辑执行日志指定的任意路径。多个相互冲突的活动事务、权限或版本不符时停止并保留现场。

### 两个阶段共用的重启矩阵

采用测试专用故障点，至少对关键边界用**同一测试二进制的子进程退出**模拟，父进程重新读取磁盘。用专属退出码或阶段哨兵证明真的走到故障点，不能把子进程自身测试失败当作预期中断。不要终止任何非本轮创建的进程。

| 编号 | 中断位置 | 验收 |
| --- | --- | --- |
| T01 | 创建准备目录后，首份日志写前、写中、落盘未发布、刚发布 | 无不可恢复空日志；合法残留能安全处理，原安装与无关内容不变 |
| T02 | 创建用户目录、记录新建目录、备份完成、替换第 1/5/6 项前后 | 新装与升级都测；从磁盘恢复到无残缺的旧状态；已有目录和用户数据不被回滚删除 |
| T03 | `entries_started` 后、已建新快捷方式、移除旧链接、写部分登记字段 | 模拟系统入口使用跨进程可读替身；原目标、链接字节、字段类型与值恢复，无重复入口 |
| T04 | 最终标记写入前后、提交后清理旧核心之前 | 提交前按旧状态恢复，提交后只认完整新版；清理重试不再回滚 |
| T05 | 回滚完成后、清理 `entries.json` 前后、删除最后日志后、删除目录失败 | 重新启动仍能确定正确阶段；重复执行不会重复改入口，不产生永久阻塞 |
| T06 | 备份/目标被占用、回滚与清理失败、恢复期间再次中断 | 留下可用恢复信息和具体错误；解除占用后可完成；不要把错误吞成成功 |
| T07 | 损坏日志、错误身份、同名前缀第三方目录、未知内容、重解析点、多个冲突记录 | 拒绝不可信恢复，不写入或删除陌生内容；普通预检拒绝不发送退出请求 |

每次对比 `前态 → 故障现场 → 首次恢复 → 第二次打开 → 再次修复`。允许首次恢复成功后要求用户重新确认一次；不允许每次都报同一错误。用临时夹具走实际 `validate_options` / 安装入口的等价生产分支，不只直接调用 `tx.rollback()`。`skip_acl=true` 的结果仅是文件恢复证据，不能证明管理员 ACL 正确。子进程中断也不等于真实断电测试。

## 5. S2-03：无网络时按间隔探测，不频繁创建线程

**入口：** [controller.rs](../drcom4scut-rs/src/ui/compact/controller.rs) 中 `TIMER_MS=2000`、`STOP_POLL_MS=50`、`attempt_start:1401`、`finish_start_probe:1459`、`on_timer:1615`、`cancel_intent`、`begin_exit`、`WM_APP_SESSION`，以及 `G/src/controller.rs` 的 `ReconnectBackoff`。

**归因：** `finish_start_probe()` 收到「等待网络」后只返回自身。外层 `on_timer()` 在同一轮继续执行，`start_gate(true)` 仍通过，`backoff.can_attempt()` 也允许，于是立刻 `attempt_start()` 并把轮询调回 50 ms。上次将枚举结果替换为空列表、禁用真实托盘并按 50 ms 驱动生产控制器，约 303 ms 启动 6 次检查，六次采样都是「正在连接」。这是**启动预检问题**，不要修改核心 10 ms 等待策略来修它。

### 推荐实现与约束

1. 用类型化结果区分仍在检查、等待网络、过期、取消、启动成功、不可重试错误。让外层知道本轮是否已经消费了检查结果。等待网络分支在同一轮不得再次启动。保留退出、停止回收、托盘维护和已排队设置保存的处理，不能简单提前返回而让退出一直无进展。
2. 给当前连接意图增加基于 `Instant` 的下次网络检查时间。无网时从本次检查完成起至少等待 `TIMER_MS`。统一在所有自动启动入口判断，不能仅重设 `SetTimer`：已排队的 `WM_TIMER`、`WM_APP_SESSION` 或其它唤醒也不能绕开截止时间。每次最多一个在途检查，不补跑睡眠期间错过的次数。等待期稳定显示「等待网络」，不在两次检查间闪回「正在连接」。
3. 无网探测不计为启动失败，不消耗认证重试次数，不重置已经生效的认证退避或冷却。若两种门槛并存，两者均满足才可启动。保留 2/5/15/30/60 秒退避、5 分钟冷却、夜间等待、有效心跳稳定重置。手动断开、退出、明确新连接意图和网卡身份改变应清理相应的旧探测计划，旧任务迟到不能恢复原连接或覆盖新账号。
4. 不要阻塞 UI 线程等待 `join` 或用 `sleep` 限流。确保 50 ms 仅在确有短期任务或停止回收时使用。特别检查 `finish_start_probe` 在取消、过期、线程失败时的返回路径：空闲或已断开后不能永久保留快速定时器。无网时不循环注册托盘或重复投递相同文案。

### 必测序列

| 编号 | 输入 | 预期 |
| --- | --- | --- |
| N01 | 真实控制器启动，枚举替身始终返回空，首轮完成后每 50 ms 唤醒 6 次 | 本轮累计只启动 1 次检查，管理器启动 0 次，采样保持「等待网络」 |
| N02 | 可控单调时间 `t0` 为首轮无网结果，分别在 `+1999 ms`、`+2000 ms`、同一时刻重复消息唤醒 | 截止前不再检查；到期仅 1 次；新结果重新计算截止时间，不按消息数叠加 |
| N03 | 模拟连续 60 秒无网，夹杂会话通知、重复定时消息，再跨过长休眠 | 首次计入、含结束边界最多 31 次，任意时刻至多 1 个任务；无失败计数、无冷却、无补跑风暴 |
| N04 | 无网→恢复，等待中手动断开、换卡、改账号、退出和上一任务迟到 | 恢复时仅启动一次正确会话；取消后 0 次，停止后可重新手动连接，旧结果不生效 |
| N05 | 枚举阻塞后解除、线程创建失败、真实认证处于退避、维护退出 | UI 可重绘和取消，任务可回收，不绕过退避，不在退出后启动；空闲回到低频定时器 |

测试必须经过 `finish_start_probe → on_timer → attempt_start` 的实际调度逻辑，或从中提取并由生产调用的统一决策函数，再加至少一个真实控制器集成用例。记录检查启动、完成、并发峰值、会话启动数和状态序列。真实线程用同步信号确认已完成，精准 1999/2000 ms 边界用假时钟测，避免依赖调度器刚好按时唤醒。

## 6. S2-05：分开报告应用安装和驱动准备结果

**入口：** [setup.rs](../drcom4scut-rs/src/bin/setup.rs) 的 `worker_main:145–205`，`I/driver_flow.rs:235–286`、`I/setup_window.rs:325–346` 和 `I/flow.rs` 的 `InstallResult`。目前 `install_package()` 成功返回后，工作进程先 `create_new_secure_dir(...)?`，再调用会先检测驱动是否已就绪的 `ensure_driver()`。创建缓存失败会落到 `ok=false` 且安装路径为空的通用错误分支，甚至可能发生在不需要下载驱动时。

- 首先用可失败的缓存工厂和假 `DriverHost` 复现，避免真实下载。已存在兼容驱动时无需创建缓存；真正需要下载时才安全创建唯一受保护目录。保留 SHA-256、签名、官方向导、用户确认与共享驱动规则，不能改用普通可写目录兜底。只清本次已确认创建的已知对象，未知内容保留并提示。
- 文件、身份与登记已完整提交时，缓存失败应保留 `install_dir`、版本及原迁移提示，明确「TideLink 已安装，驱动准备失败」；沿用现有 `ok`、`driver`、`need_reboot`、`launch` 与页面契约，进入 `Page::RetryDriver` 而不是 `Page::Failed`，未就绪时不可启动客户端。真正应用安装失败仍必须报失败。提交后尚有事务待恢复时先按 S2-04 处理，不能通过驱动重试跳过恢复。
- 测驱动已就绪且缓存工厂必失败（工厂调用 0 次）、缺驱动+缓存创建失败、下载/校验失败、用户取消、需重启、清理失败、仅重试驱动后成功。断言页面与结果 JSON，第二次仅驱动重试不改文件、身份、登记和快捷方式，不请求客户端退出，不启动第二次完整安装。终端模式仍在缺驱动时、停止客户端之前拒绝安装。

## 7. S2-06：手选网卡身份贯穿实际打开与重连

**入口：** `G/src/adapters.rs` 的 `match_identity`、`connection_available`；`U/controller.rs:1422–1436、1496–1522`；`C/src/session.rs` 的 `SessionConfig`、`Backend::device`、`RealBackend::device_current` 和代次重开；`C/src/device.rs` 的 `filter_interface`、`from_mac`；`C/src/npcap.rs` 的设备枚举、`open_channel`；`C/src/offline.rs` 的模拟后端。

现状：GUI 按 ID 找到手选网卡后只返回 MAC。核心 `from_mac` 从第一张匹配 MAC 的接口取设备，`device_current` 只核对 Up、MAC 和 IP。两张同 MAC 的设备可能因顺序改变而打开另一张。要测试的是实际打开目标，不是下拉框文字。

1. 用两个合成接口 A、B（相同 MAC、不同 GUID、不同 Packet 设备名）让用户明确选择 B，枚举顺序先 A 后 B。记录从控制器到模拟 `open_channel` 的身份，交换顺序再次测试。故障点应可由真实选择逻辑触发，不能在模拟后端硬编码选 B。
2. 对手选模式保留稳定标识至会话、驱动枚举和设备重开，例如明确区分 `Auto`、`Selected { id, mac }` 与无 ID 的遗留配置。把 IP Helper 的 AdapterName/GUID 与对应 Packet 名称统一规范化，大小写无关、完整匹配；不要使用友好名、列表索引或模糊子串作为身份。必要时同步修改离线夹具和所有 `SessionConfig` 构造点，但不改用户数据格式和认证报文。
3. 有明确 ID 时优先保证同一设备，尤其是已手选 ID 暂时消失而另一同 MAC 设备仍在线时，不得悄悄换卡。无可靠 ID 的旧设置仅允许唯一且可核实的 MAC 回退；歧义时等待或提示重新选择。保留自动选卡、明确配置的 IP/MAC、独立 CLI 既有语义，记录冲突时策略。若收紧旧回退行为，说明用户影响并加迁移测试。
4. `device_current`、初次打开、休眠恢复、DHCP 换址和重建 EAP/UDP 一律核对同一身份，旧代释放后才允许新代。测试同 MAC 同 IP 不同 GUID、手选 B 拔掉只剩 A、B 返回且换 IP、无 ID 唯一/多 MAC 匹配、VPN 顺序变化、自动模式、显式 IP 不可用及等待时断开。记录实际模拟设备名、UDP 使用地址和结束下线所属代次；报告仅写合成标识。不能由此宣称 Windows 10022 已定位或修复。

## 8. S2-07：构建、回归与候选包

### 8.1 本机离线执行

在仓库根新开独立 Windows PowerShell；逐条检查退出码。以下命令为**第二轮实现后的复验入口**。先在未改动的当前候选上跑基础套件和新增红测，再跑修复后的对应测试；复验输出目录须新建，不复用首轮目录。若临时根空间不足，先将 `$base` 指向其它已授权的纯 ASCII 本地目录。工具链和依赖从缓存使用，缺失时报告阻塞，不修改全局工具链或用户配置。

```powershell
$ErrorActionPreference = 'Stop'
$repo = (Get-Location).Path
$gui = Join-Path $repo 'drcom4scut-rs'
$core = Join-Path $repo 'drcom4scut_0.3.1\vendor\drcom4scut-0.3.2\Cargo.toml'
$tc = '+nightly-2026-09-06-x86_64-pc-windows-gnu'
$t = 'x86_64-pc-windows-gnu'
$base = [IO.Path]::GetTempPath()
$work = Join-Path $base ('tidelink042-round2-' + [guid]::NewGuid().ToString('N'))
if ($work -match '[^\x00-\x7F]') { throw 'Choose an ASCII-only build root' }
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
& cargo $tc test --offline --locked --target $t --manifest-path $core; Check 'core default'
& cargo $tc test --offline --locked --target $t --manifest-path $core --no-default-features --lib; Check 'core library'
& cargo $tc test --offline --locked --target $t --manifest-path $core --features offline-tests --lib; Check 'core offline'
& cargo $tc test --offline --locked --target $t --lib --bin drcom4scut-Setup --bin uninstall; Check 'GUI and maintenance'
& cargo $tc test --offline --locked --target $t --features offline-tests --lib --bin drcom4scut-Setup --bin uninstall; Check 'offline GUI and maintenance'
& cargo $tc test --offline --locked --release --target $t --lib; Check 'release library'
```

逐项列出新测试的实际命令和非零匹配数。若新增 `tests/*.rs`，显式运行对应 `--test <目标>`；`--lib` 不会执行它们。至少检查第一轮的 `repeated_identity_without_success_is_not_authenticated`、`failure_invalidates_old_udp_even_after_next_success`、`changed_device_address_retires_both_protocols_before_reopening`、`legacy_backups_do_not_block_repeated_upgrade`、`backup_named_directories_are_never_deleted`、`registration_failure_rolls_back_identity_and_all_payloads`、`fresh_install_interruption_is_recoverable_in_another_process`、`controller_owns_real_offline_session_through_disconnect_and_reconnect`。如改名，列出对应关系。特别修正只断言哨兵仍在、却忽略被测操作返回值的用例，证明命中目标路径。

### 8.2 长测、默认特性打包和反例

```powershell
& cargo $tc build --offline --locked --release --target $t --features offline-tests --example session_smoke --example icon_asset; Check 'offline hosts'
& cargo $tc build --offline --locked --release --target $t --example ui_preview; Check 'preview build'
$examples = Join-Path $env:CARGO_TARGET_DIR "$t\release\examples"
& "$examples\session_smoke.exe" --cycles 100 --out "$work\session"; Check '100 offline sessions'
& "$examples\session_smoke.exe" --cycles 1 --rounds 4 --out "$work\faults"; Check 'repeated faults'
& "$examples\icon_asset.exe" --probe-resource "$work\icon-probe"; Check 'icon resources'
& powershell.exe -NoProfile -File .\scripts\test-resolve-preview.ps1 -Scratch $work; Check 'preview path'
& powershell.exe -NoProfile -File .\publish-setup.ps1 -BuildDirectory $prod -PayloadDirectory $payload -ReleaseDirectory $release; Check 'setup package'
& powershell.exe -NoProfile -File .\publish-portable.ps1 -ReleaseDirectory $release; Check 'portable package'
& python .\scripts\verify-native-release.py $release $payload; Check 'release verification'
& python .\scripts\test-verify-native-release.py $release $payload $work; Check 'negative cases'
& python -O .\scripts\test-verify-native-release.py $release $payload $work; Check 'optimized negative cases'
& python .\scripts\test-verify-source.py 63b76f06e7c3a947d0b97e4e324148cca57883d9 $work; Check 'historical archive verifier only'
Get-ChildItem -LiteralPath $release,$payload -Recurse -File | ForEach-Object {
    [pscustomobject]@{ Path=$_.FullName; Bytes=$_.Length; SHA256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }
} | Export-Csv -LiteralPath "$work\artifacts.csv" -NoTypeInformation -Encoding UTF8
Set-Location -LiteralPath $repo
git -c core.whitespace=cr-at-eol diff --check; Check 'whitespace'
git status -sb; Check 'status'
Write-Output $work
```

- 保留原 13 个故障/恢复情形，长测记录活动端点、线程、句柄、私有提交、停止 P50/P95/最大值和故障日志。另列 N01–N05 的频率与状态，长测不能替代断网回归。失联等待不能计作真实认证失败。正常受控停止仍以 3 秒内为目标，驱动永久阻塞不假报已回收。
- 正式程序仅用默认特性、新生产 target 构建。确认不含本轮注入功能或测试凭据。列出 `TideLink-0.4.2.exe`、`setup/TideLink-Setup-0.4.2.exe`、`TideLink-Portable-0.4.2-win-x64.zip`、`SHA256SUMS-native-0.4.2.txt`、`payload/drcom4scutGUI.exe`、`payload/uninstall.exe` 的绝对路径、大小和新哈希。GUI 载荷与分发 GUI、便携 ZIP 内入口逐字节相同。三份 PE 均校验版本 0.4.2.0、TideLink、UAC、DPI、导入、10 档图标、许可和无独立认证核心。禁止拿第一轮哈希代替本轮构建结果。
- 保留两种 Python 模式各至少 12 个定向反例、源码验证器 5 个反例。上面的 Git revision **只验证 0.4.1 归档工具**。仍未提交时没有可信的第二轮发行源码 ZIP，不能把历史 ZIP 算作本轮源码交付。新增回归用例要被已有 Windows 工作流实际覆盖；必要时调整精确测试目标或 feature，不触发远端运行，不将本地 YAML 检查描述为 CI 通过。

## 9. 单独授权的实机验证与最终报告

**以下只列步骤，当前工作站不执行。** 缺少授权时报告「未实测」，不要为消除阻塞操作现用客户端。隔离机器先建立可回退快照，使用专用测试账号。

| 环境 | 最短验收路径与证据 |
| --- | --- |
| 干净 Windows x64 | 不装驱动，首次便携运行，验证缺驱动提示、托盘、静默自启界面；安装器可进入引导。不得出现启动时缺 DLL。 |
| 快照 VM，具备管理员和合成普通用户 | 新装、0.3.x v1 及 0.4.1 v2 原目录升级、同版修复、GUI/CLI、失败后重新打开、卸载重试。优先复测 T01/T03/T04/T05，检查管理员 ACL、真实 HKLM、跨账号桌面/开始菜单、DPAPI 合成旧设置、单一卸载入口及第三方文件。确认驱动缓存失败仅重试驱动。 |
| 隔离交互桌面 | 100 次窗口收放，100/125/150/200% DPI，浅深主题、任务栏、Alt+Tab、仅托盘、Explorer 重建；断网时观察至少 60 秒等待文案与探测计数，恢复后只启动一次。 |
| 授权测试网络 | 真实 EAP 成功及完整 UDP 心跳分别取证；手动断开再连、指定网卡、DHCP 改址、睡眠唤醒、夜间等待。与模拟结果分开，不能用 HTTP 可达代替 UDP 健康。 |

**文档和回退：** 在 `G/TIDELINK_0.4.2_ROUND2_REPORT.md` 新建第二轮报告，保留第一轮的历史结果和哈希。第一轮报告第 24–25 行把原审查 #2/#3 对调：只校正对应行或加勘误，**#2 = 旧升级备份阻塞（R2），#3 = 同名目录误删（R3）**。原 #8 是完整 ICO 重复嵌入，系统图标回退另述。指明第二轮报告入口，勿把未发布候选写成正式版。`handoff.md` 仍保留本地排除。

报告逐项列 `编号 → 原现象/复现命令 → 修改文件与理由 → 测试名与结果 → 遗留风险`，附 T01–T07、N01–N05、驱动及设备矩阵，说明未通过项是否能复现。列出工作区起点、第二轮独有差异、实际执行命令、退出码、测试计数、候选包、哈希与证据路径。按 S2-01、02/04、03、05、06 写明依赖与回退方法：源码回退依据接手快照恢复本轮差异，不能把第一轮一起丢掉；安装恢复依据可信阶段和受管材料，不能建议用户清空数据、手删事务目录或用旧安装器覆盖 v2。

**最后用中文回答：** 三个实证问题是否已修、三个静态风险如何处置、离线测试和打包是否通过、隔离 Windows 与真实校园网是否实测、是否仍存在发布阻塞。测试筛选 0 匹配、只跑模拟器、没有检查回调及实际文件、同一日志重复计数，都不算通过。任一混装、误删、丢失唯一恢复副本、重复认证或手选串卡问题仍存在时，明确标为阻塞。即使全部通过，本轮也只交付本地候选，不发布。
