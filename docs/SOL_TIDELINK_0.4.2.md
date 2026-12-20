# Sol 实施任务书 · TideLink 0.4.2

**正式产品名：TideLink**（大写 T、L，无空格）。这是原 drcom4scut Windows GUI 的延续，不是新产品安装，也不是上游 CLI 更名。图标继续使用「潮生」。本次交付目标是 **Windows x64 的 0.4.2 候选版本**，不是发布授权。

## 1. 接手后直接执行

请在当前仓库完成修复、测试、兼容改名和隔离构建，用中文交付可复核的报告。不要停在设计或示例代码。优先保证不误报连接、不丢用户数据、升级失败可恢复。**先做 A、B 两批正确性修复，再做 C、D；性能实验和历史清理单列，不要捆入修复版本。** 批次是独立评审和回退边界，不要求创建 Git 提交。

1. 从仓库根运行 `git status -sb`、`git rev-parse HEAD`、`git log -4 --oneline`、`git diff --stat`。阅读本文件、可用的 `handoff.md`、`drcom4scut-rs/SINGLE_PROCESS_REPORT.md`、`drcom4scut-rs/BUILD.txt` 和下述核心的 `PATCHES.md`。不依赖上次聊天或已清理的临时探针。旧的 `docs/SOL_SINGLE_PROCESS_0.4.0.md` 仅作历史参考，本任务书优先。
2. 审查基线 `windows-v0.4.1` = `63b76f06e7c3a947d0b97e4e324148cca57883d9`。`0ac66a5` 是 0.4.0，`fc9e977` 引入进程内认证，`d3aa71c` 修复安装前退出。若 HEAD 前进，先核对差异和已修复项，不要回退用户工作。两份 README 与更新日志已经确定产品名；它们不是已改完程序的证明。
3. 下文 `G/` = `drcom4scut-rs/`，`C/` = `drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/`，`I/` = `G/src/install/`，`U/` = `G/src/ui/compact/`。行号仅指上述基线，按符号定位。根目录的 `Cargo.toml`、`src/` 服务于另一套上游 CLI，不是 Windows 客户端核心。
4. 先跑第 9 节基线，再把第 3 节的失败场景变成可重复回归测试。对每批留存修改前失败、修改后通过的用例、命令、结果及风险。若无法复现，记录输入与差异，不凭审查推测大改。某项因环境阻塞时继续独立项，不把阻塞写成通过。
5. 仅交付本地源码、测试、报告和新临时目录中的候选包。不提交、推送、打标签、上传、签名或发布。不要改远端名称、重写历史、执行 `git clean`、覆盖旧发行归档、替换正在运行的程序或删除忽略及未跟踪的用户资料。保留 `handoff.md` 的本地排除状态、两份 Sol 任务书及 `docs/logo-*/` 草稿。

### 运行红线

- 当前电脑可能正靠此客户端联网。默认仅做离线验证。不得对现用 GUI 发送退出/唤醒消息、终止进程、切换网卡、进行第二次真实认证、读取真实凭据、改真实设置/注册表/计划任务/快捷方式、安装卸载软件或驱动。**正式 GUI、Setup 和卸载器均不要直接在工作站执行，包括静默参数。** 仅重定向 `LOCALAPPDATA` 不能隔离系统状态。
- 使用模拟网卡、可控时钟和 I/O、独立目录、假 SID/测试账号、隔离的进程间对象名和系统操作替身。交互桌面、驱动、真实升级和联网只在另行授权的隔离环境验收。禁止无筛选跑 `--ignored`。日志、失败输出、截图和测试包不得含真实凭据、明文密码、敏感报文或个人目录内容。
- 继续保持单进程认证、静默自启、托盘存活、按需创建窗口、系统字体、352 × 392 DIP 紧凑界面。不重做 UI，不换图标，不引入常驻辅助进程或落盘核心。保持上游库 `0.3.2`、来源 `ef20ae5c71744eb9e096f5e586713490ba01f4ee`、许可及署名。不得借修复改变正常输入的线上协议、心跳周期、服务器等待规则或包格式。

## 2. 工作分解与顺序

`#` 对应 0.4.1 审查编号。勾选代表有相应证据，不代表整版已发布。

| 批次 | 覆盖项 | 交付与依赖 |
| --- | --- | --- |
| [ ] A1 认证与断开 | #1、#13、#14、#17、#18 | 建立真实状态机与 GUI 之间的回归测试，错误准确、停止可见、无误重试。 |
| [ ] A2 安装恢复 | #2、#3、#4、#22 | 先限制删除范围，再处理旧残留和跨步骤回滚；B1 的快捷方式迁移必须使用这一边界。 |
| [ ] B1 正式命名与升级 | 新需求、#23、#24 | 后台身份不变；迁移显示名、快捷方式、安装偏好。先测旧版升级，再改发布文件名。 |
| [ ] B2 图标 | #6、#7、#8、#9、#10、#11 | 取消磁盘缓存依赖，统一窗口与托盘图标来源，检查 DPI 与句柄所有权。 |
| [ ] C1 网络恢复 | #5、#15、#16 | 依赖 A1。区分自动与手选、配置覆盖和运行时地址；驱动检测与使用一致。 |
| [ ] C2 响应与维护退出 | #19、#25 | 依赖 A1、A2。串行后台保存、可取消启动和退出预算，防止迟到结果复活连接。 |
| [ ] D 构建、验证与文档 | #12、#26、#27、#28、#29 | 0.4.2 交付前完成。修正文档入口，补 Windows CI、图标及发布校验。 |
| [ ] E 测量和独立清理提案 | #20、#21、#30 | 本轮交付测量、引用证据和处置建议。未经单独批准不改轮询模型、不大批删除或归档。 |

**最先交付的四项：** A1 的 #1 → A2 的 #3 → #2 → #4。先让 R1、R2、R3 和跨步骤失败回滚测试通过，再补齐 A 批其余项。不要在失败的路径上叠加更名或优化。可先独立修复构建路径以取得证据。A–D 任一必须项失败，仍可交付草案和诊断，但不得标为可发布。E 的潜在优化不挡修复版；若证实存在持续资源增长或数据风险，单列为阻塞项。

## 3. 从已知失败场景开始

以下是旧版现象，表中最后一列才是新测试要断言的行为。基线的临时副本已删除，请把测试放进正式测试套件或可复用的隔离验证脚本。

| 用例 | 最小触发条件与原观察 | 修复后断言 |
| --- | --- | --- |
| R1 未成功却在线 | `C/src/offline.rs` 的模拟对端连续两次发合法 Request/Identity，让第一次应答进入缓存；不发 Success、不给 UDP 健康事件。原观察 `authenticated=true, status=Authenticating, title=已连接, UDP=None`。 | 第二次仍按协议应答，但从未出现已连接；快照、主窗口、托盘均一致。补发 Success 后才可显示已认证，完整心跳前不算健康。 |
| R2 旧备份卡死 | 在临时目录用 `install_files` 和模拟载荷建立 v2。分别复制身份及三个许可文件到第 4 节的旧备份路径，每种各连续升级两次。原来两次均报「升级备份已存在」。 | 已验证的完整安装遇到这些旧文件可安全重试且再次升级成功；不可确认的旧数据保留。覆盖锁定、回滚失败及重新启动安装器的情形。 |
| R3 同名目录丢失 | 在有效安装中建 `drcom4scutGUI.bak-upgrade/not-a-backup.txt` 后尝试覆盖。原来整个目录被删。 | 哨兵内容、目录和其它无关文件都在。再测 `uninstall.bak-upgrade`、嵌套许可文件同名目录、普通 `personal.bak-upgrade`、重解析点、卸载及重试。 |
| R4 首次便携启动 | 新的空 `LOCALAPPDATA`，在 `initialize_real` 创建目录前请求托盘图标。原 `ensure_icon_file()` 返回 `None`。 | 生产图标加载器首次即返回本程序资源，无须创建目录、读写 ICO 或第二次启动。测试要检查传给托盘的图标而不只是注册成功。 |
| R5 等长失效缓存 | 在测试数据根放一个与 `resources/app.ico` 等长的无效文件，再放一份不同内容的旧图标。旧实现按长度跳过，损坏图标不可加载。 | 两种文件都不影响显示，不覆盖或删除旧缓存。对只读/缺失数据根同样成立；数据目录本身的错误仍按原规则提示。 |
| R6 正常退出误报 | `session_smoke` 正常一轮完成 `Heartbeat done.` 后停止，旧日志出现 `[ERROR][EAP-Sender] Unexpected! Send channel is disconnected!`。 | 单独捕获正常轮次，无该错误；未取消时通道意外中断仍能发现并恢复。不要屏蔽故障注入场景的真实错误。 |
| R7 预览路径错位 | 将 `CARGO_TARGET_DIR` 指向隔离目录，构建预览，项目 `target` 中分别不存在或留有旧预览。`capture-states.ps1` 原先指向项目内固定路径。 | 全部 UI 脚本命中刚构建的文件；指定不存在的路径应明确失败，不能回退到另一份。 |

## 4. A 批：连接正确性与数据安全

### A1. 认证、错误和停止

**入口：** `C/src/eap.rs` 的 `on_request_identity`、`on_success`、`login_start`、`on_request_notification`、发送线程；`C/src/{session,eap_relay,udp,settings,offline}.rs`、`C/src/udp/packet.rs`；`G/src/{health,controller,model}.rs`、`U/{controller,window,paint}.rs`。

1. **#1 从事件源修。** `eap.rs:509–524` 缓存应答不是已认证证据。只允许本代真实 Success 首次确立认证。区分已认证后的 Identity 保活与此前的重发；后者不能发布成功。检查 `SessionSnapshot` 聚合、`HealthMonitor` 和 `status_view`，不要仅把「已连接」替换成另一句文案。现有 `status` 和 `authenticated` 是不同维度，不要求在 EAP 成功后强行把 UDP 状态设为 `Healthy`。
2. 开始新认证、EAP 失败、设备代次变更、等待和停止时使过期认证/成功重放失效。区分 UDP 单独恢复与 EAP 失效；旧代 UDP 迟到的 `Healthy` 不能重新点亮已失效会话。只在 `udp.rs` 完成整轮心跳处分发健康证据。保留夜间等待、90 秒 EAP 等待上限、30 秒休眠宽限、120 秒稳定判定、180/600 秒停滞门槛及现有外层退避。单次快照反复读取不算多次心跳。
3. **#13 正常停止不报错。** `eap.rs:267` 发送通道关闭时区分取消、协议有序结束与意外失去发送者。与 UDP 的退出语义核对。正常退出不报错、不触发恢复；未请求停止的异常仍报告一次并结束失效的一代。证明工作线程、收发端、设备、订阅已回收，结束用 Logoff 至多一次，登录前 Logoff 单独计数。
4. **#14 用类型化原因贯穿核心、会话结果、控制器和视图。** 按现有分支识别账号不存在、凭据错误、停用、时长用尽、IP/MAC 受限等。明确拒绝时停止本轮内外层自动重试，允许用户修改后手动再连；不删除保存的密码。`ErrCode=16` 保留等待开放，未知码、暂时网络错误、`AdminReset`、`In use` 等不要一概判永久失败。不得从日志反解析或直接展示服务器原文。静默启动不新增弹窗。覆盖通知后紧随 Failure、断开或旧任务回调的竞态，失败原因不被通用「正在恢复」覆盖。
5. **#17 建立共享输入契约。** 核对 `settings.rs:239–243` 和 `udp/packet.rs:103–119`。目前 UDP 用户名仅承载 25 字节；按实际送入该字段的编码长度校验，不按字符数或 UTF-16 单元数。默认拒绝会被截断的账号并给出上限，不改报文长度、不截断代替报错、不把同一上限套到密码。若协议有合法的更长账号映射，先以基线样本证明并单独记录。连接、自动登录和核心入口一致，校验先于持久化、重试和发包。测空值、24/25/26 字节、中文跨界及旧配置超长值，使用哨兵凭据检查脱敏。
6. **#18 明确停止中。** 请求断开后立即撤销连接意图、待启动任务和退避。主按钮显示「正在断开…」并禁用，托盘、键盘与重复点击都不能再启动；退出仍可用。停止超时继续持有会话并提示等待，回收完成才恢复「连接」。测试双击、断开中退出、旧成功迟到、再次连接、切换账号/网卡和托盘隐藏恢复。

**验收：** R1、R6 及上述边界经过生产会话与控制器，而非只测模拟器。验证 `Identity × 2 → Success → 心跳 → Failure → 迟到心跳 → 新认证` 每一步，独立验证用户断开优先于恢复及错误回调。保留正常报文样本、原 `EapRelay` 回放和多代隔离测试。

### A2. 安装恢复和删除边界

**入口：** `I/transaction.rs:53–100`、`I/flow.rs` 的 `preflight_install_dir`、`prepare_install_dir`、`install_files`、`install_package`、`preflight_owned`、`delete_owned`、`finalize_with`，及 `I/{identity,validate,acl,shortcuts,registry,process}.rs`。同时覆盖图形、终端、修复、卸载四个入口。

**#2、#3 先统一来源和类型。** `with_extension("bak-upgrade")` 实际可产生六个旧相对路径，不是只有两个 EXE 备份：

| 旧目标 | 旧备份 |
| --- | --- |
| `drcom4scutGUI.exe` | `drcom4scutGUI.bak-upgrade` |
| `uninstall.exe` | `uninstall.bak-upgrade` |
| `install-state.json` | `install-state.bak-upgrade` |
| `licenses/NOTICE.txt` | `licenses/NOTICE.bak-upgrade` |
| `licenses/GPL-3.0.txt` | `licenses/GPL-3.0.bak-upgrade` |
| `licenses/lucide-LICENSE` | `licenses/lucide-LICENSE.bak-upgrade` |

- 使用相对路径、预期类型和所有权共同判定，禁止按后缀或裸文件名递归删除。备份只可能是文件；缓存目录也要独立核实。检查 `licenses` 整树删除、`.install-staging` 和 `.npcap-setup-*` 的预清理路径，避免绕过同名保护。目录类型冲突、伪造身份、越界路径、重解析点等应在首次破坏性操作前拒绝并保留现场，不因报错提前退出正在用的客户端。
- **建议新事务改用每次唯一、同卷且受保护的私有暂存及备份目录**，不与旧固定名字争用。安装完整且当前身份可核实时，遇到无日志的旧备份不要凭名字删除或恢复；保留并提示，可在独立位置执行本次升级。能证明已提交且归属明确的过期备份才可清理。若主文件或身份不完整、无法区分新旧，拒绝自动覆盖并给出可操作的修复路径。不能把整个非空无标记目录视作本产品。
- **#4 把最终提交点移到系统登记之后。** 建议按下面五步实现。`Journal` 现为内存数据，若要处理进程中断必须有跨进程恢复证据；不要拿普通 `Result` 回滚代替中断恢复测试。

| 阶段 | 要求及失败处理 |
| --- | --- |
| ① 预检与占用 | 持有维护锁；验证目录、身份、快捷方式冲突、注册目标和本次载荷。通过既有事件正常退出旧客户端，持有防重启保护；退出后重新核验目录、身份和关键路径。不能按名称杀进程。 |
| ② 准备 | 原目录同卷暂存，记录事务 ID、安装 ID、预期版本、阶段、受管项相对路径、旧项存在性和恢复信息。记录快捷方式与注册表本产品字段的原值及类型，区分原本不存在和已存在。只允许固定目标集合，限制访问权，持久化顺序可应对进程中断。不要存凭据。 |
| ③ 可撤销应用 | 使用原子替换，身份文件最后替换；备份仍在，验证关键 ACL。执行快捷方式迁移与卸载项登记，核对实际目标和版本。部分写入失败也要逆序恢复，不能删除整棵共用注册表键。新装失败只清本轮已创建且仍归属本轮的内容。 |
| ④ 最终确认 | 文件、身份、快捷方式、注册表一致后才标记已提交。再清理可证明归属的备份与 v1 旧核心。旧核心必须再次核对 v1 声明、路径和内容，父目录只删空目录。清理失败保留并报告，后续可重试。Npcap 外部安装、驱动单独重试和安装后启动不纳入文件回滚，不自动卸载共享驱动。 |
| ⑤ 恢复 | 新进程先核验受保护的事务记录、安装目录与实际文件；未提交时安全回滚，已提交只补清理。恢复失败保留所有必要副本并报告具体步骤；日志损坏、对象被换或无法核验时停下，不跟随任意路径。覆盖新装尚未生成身份文件时的中断，不放宽一般非空目录拒绝规则。 |

- **#22 减少重复扫描。** 区分无副作用预检、退出后的必要复核、一次实际准备。避免 `install_package` 与 `install_files` 连续重复遍历和清理。对外独立调用仍须安全，不能删掉提交前的按路径复查。用计数替身测大树扫描次数，并测预检后目标被换时仍拒绝。
- **验收矩阵：** 新装、v1→v2、0.4.0/0.4.1 v2→v2、同版本修复、卸载重试。为每次文件替换、身份替换、快捷方式创建/移除、注册表部分写入、清理和回滚注入失败；在提交点前后模拟进程重启并从磁盘恢复。比较安装 ID、原 SID、版本、旧文件字节、权限、快捷方式目标、注册项、用户目录和第三方哨兵。失败后是可用的旧版、完整新版或明确保留恢复材料的受阻状态，绝不能静默混装。R2/R3 必须通过。

## 5. B 批：正式定名 TideLink 与图标

### B1. 一次改对所有对外名称

**命名决策已定，不需再征名。** 不使用 `Tidelink`、`Tide Link`、`TideLink GUI` 作为产品名。中文说明可用「TideLink 校园网认证客户端」。不要全仓替换 `drcom4scut`，也不要把「校园网」这一业务名词全部替换为品牌。

| 位置 | 目标与检查 |
| --- | --- |
| 客户端 | `U/paint.rs` 的标题测量与实际绘制同时改；`U/window.rs` 的 `WINDOW_TITLE`、系统窗口标题、主窗口和设置页、`G/src/main.rs` 与 `U/controller.rs` 弹窗标题统一为 `TideLink`。托盘悬停 `TideLink · {状态}`，不改业务状态本身。核对 `G/src/ui/tray.rs`、预览与自动化定位。 |
| 安装与卸载 | `I/mod.rs`、`I/{setup_window,ui,cli,flow}.rs`、`G/src/bin/{setup,uninstall}.rs`、`U/paint/setup.rs`。安装、卸载窗口和自绘初始标题为「安装 TideLink」「卸载 TideLink」，目录选择、确认页、结果页和 CLI 帮助能识别本产品。参数、退出码和 JSON 字段兼容。 |
| Windows 集成 | `I/registry.rs` 复用原卸载键更新 `DisplayName=TideLink`，版本、图标、卸载路径准确，不生成第二个产品。`I/shortcuts.rs` 使用 `TideLink.lnk`、`卸载 TideLink.lnk`。快捷方式描述和路径一致。不得虚构发布者、数字签名或商标声明。 |
| 二进制元数据 | 共享一个显示名来源，避免 Rust、宽字符串、资源和脚本各自漂移。`G/Cargo.toml` 描述、`G/build.rs` 三个 manifest 的 description，以及 Windows 文件属性中的 `ProductName`、`FileDescription` 和实际版本一致。现有 manifest 版本不代替 `VERSIONINFO`；缺少时补资源。保留 UAC 等级、PerMonitorV2、图标 ID 1 和内部依赖标识。 |
| 发布和说明 | 按第 7 节改对外包名。更新两份 README、`CHANGELOG_CN.md`、`G/BUILD.txt`、`G/resources/portable-README.txt`、`G/resources/licenses/NOTICE.txt` 中本产品称谓；保留作者、上游名称、许可、真实仓库 URL、历史哈希和旧版记录。尚未发布不替换可用的 0.4.1 链接为不存在的新链接。 |

**0.4.2 不变项（必须写兼容测试）：**

- 不改仓库路径、Cargo 包/库和内部 bin 名，不做安装身份迁库。保留 `PRODUCT_ID=drcom4scutGUI`、`stateVersion=2`、`installId`、`originSid`、`ownedFiles` 契约、原卸载子键 `Software\Microsoft\Windows\CurrentVersion\Uninstall\drcom4scutGUI`。默认目录仍是 `Program Files\drcom4scutGUI`，自定义目录原地升级；不另建第二个安装树。
- 已安装和便携 ZIP 内的实际入口仍是 `drcom4scutGUI.exe`，卸载器仍为 `uninstall.exe`，对外分发名见第 7 节。这样已有任务、路径校验和升级器不需要跳转程序。不要复制第二份 GUI、添加启动壳或同时运行两个 EXE。若将来需要改内部文件名，另做安装身份、冲突检测与启动项迁移设计。
- 保留 `G/src/platform.rs` 的单实例锁、唤醒与退出事件、安装/卸载维护锁、`TASK_NAME`、`RUN_VALUE_NAME`、`--autostart`。新旧进程仍互斥，新安装器仍可正常请求旧便携客户端退出。仍检测外部独立核心 `drcom4scut.exe`，不接管它。
- 保留 `%LOCALAPPDATA%\drcom4scutGUI`、`<InstallDir>\data\users\<SID>`、`config/config.yml`、日志和 `settings.v1.dat`。`G/src/settings.rs` 的 DPAPI 熵 `drcom4scutGUI/settings.v1` 和用户范围不能改。用隔离测试账号的合成旧设置验证同一用户可读回；升级前后保存选项、自动登录、网卡选择与用户配置不丢，未记住的密码不落盘。不要复制真实设置作样本。

**#23 快捷方式必须迁移，不能只改 `APP_DISPLAY_NAME`。**

1. 复用 `I/cli.rs:134–139` 的旧偏好读取规则，图形配置页初始化和实际执行阶段都要正确传递。新装保留默认选项，升级继承桌面和开始菜单偏好；用户明确修改优先。检查没有 UI 开关的开始菜单选项不会被默认值重置。
2. 查公共桌面、当前目标用户桌面、公共/用户 Programs 根和旧 `drcom4scutGUI` 子目录的 `校园网认证客户端.lnk`、`卸载 校园网认证客户端.lnk`，以及新名称。按既有 Known Folder 与原用户身份处理，不遍历所有用户配置文件。使用 `remove_if_target` 同等或更严的路径和目标核验，读取原始目标，不执行或搜索快捷方式。**创建前也要核验**，新名称被其它产品占用时不得覆盖，提示明确的冲突。
3. 先保留旧链接的可恢复副本，创建并核验新链接，再清理同一安装的过时入口。取消勾选时仅删除指向本安装的受管链接，旧子目录仅空时删除。明确哪些动作纳入 A2 回滚。卸载同时识别新旧名称，保留同名异目标及用户自建项目。
4. **#24** 核实 `install_npcap_if_missing`、`driver_status`、`Transaction.is_upgrade`、`Journal.committed` 的读写链。按 A2 为有效字段赋予实际语义；无消费者的内部字段可移除。旧 JSON 字段仍须可读，不将历史驱动状态当实时结果。不要因清理字段破坏旧身份。

**验收：** 旧桌面开/关 × 开始菜单开/关，分别图形升级、终端升级、再次修复和卸载。核对仅一个卸载记录、每个启用入口无新旧重复、第三方同名目标未动。测试链接迁移后登记失败恢复旧名称；新旧单实例、旧 DPAPI 哨兵、静默启动、中文与空格路径通过。报告列出仍然保留旧名称的位置及原因。

### B2. 图标统一走 EXE 资源

- **#6–8** `G/src/ui/winutil.rs:840–887`、`U/controller.rs:1066、1506–1549`、`G/build.rs`。从当前 EXE 模块的资源 ID 1 加载目标尺寸 `HICON`，不再使用 `ensure_icon_file()`、ICO 长度判断、额外 `include_bytes!` 或数据根的 `app.ico`。不需要调换数据初始化顺序来掩盖问题。不要删除旧缓存。资源确实不可用时才走系统回退，并在恢复时可替换图标。
- **#9–10** `U/window.rs` 注册/创建主窗口时显式设置大小图标，检查任务栏与 Alt+Tab。`WM_DPICHANGED`、适用的系统尺寸变更、`TaskbarCreated` 和仅托盘运行时按实际目标尺寸刷新。已有托盘项必须更新 `NIF_ICON` 或安全重建，不能只更新提示。新句柄成功接管后再释放旧句柄；区分共享资源和自有句柄，退出、销毁、失败、重复创建都不能双重销毁或悬空。保留托盘失效时能找回窗口的机制。
- **#11** `U/paint.rs:574–614` 将固定渐变 Logo 与主题相关缓存分开；仅主题切换时不必重栅格化 Logo，尺寸或 DPI 改变仍应失效。若测量显示拆分得不偿失，报告证据，不为节省一次绘制扩大资源生命周期或保留已销毁窗口。
- **验收：** R4、R5；确认真实 EXE 资源而不是测试宿主默认图标。自动检查三份 EXE 各 10 档，GUI 不再保留整份冗余 ICO。交互桌面验证 100%、125%、150%、200% 浅深色、跨屏、隐藏到托盘再恢复、Explorer 重建。测 100 次窗口收放及多轮主题/尺寸切换的 USER/GDI/句柄变化。无桌面时仅报告资源和离屏测试，不宣称已目视通过。

## 6. C 批：网络恢复与消息线程

### C1. 网络设备和驱动

- **#5** `C/src/session.rs:486–496、538、580` 首次取得的 `mac/ip` 被带入后续工作代次；`C/src/device.rs:95–111` 在地址不存在时可构造主机前缀。区分用户明确配置的 `ip` 与自动发现的旧地址，不把运行时观测当作固定配置。重开时按网卡身份重新发现地址，无可用地址则等待并可取消，不构造陈旧地址继续发包。显式地址不可用时给出可解释的等待/配置错误，不擅自改成另一个地址。
- EAP、UDP 和下线必须对应同一代真实设备。地址改变时优先安全结束并重建完整会话，或证明原子切代等价；旧 UDP 传输、订阅、路由/DNS 结果及延迟事件不能污染新代。旧资源回收后才启动新代，手动断开永远优先。测同一 MAC 从 A→无地址→B、设备换序、断网中取消、手动指定地址、休眠后重新获取。检查实际模拟发出的 UDP 字段和设备，而不只看 GUI 文案。**Windows 10022 仍属根因未知**，只记录脱敏阶段、系统错误码和恢复结果。
- **#16** `G/src/adapters.rs`、`U/controller.rs` 的初始化、`connection_available`、`attempt_start` 和 `C/src/device.rs`。先确认实际调用链，避免只改未调用的 `select()`。形成一个可测试的选择规则：手选按稳定 ID、可核实的 MAC 回退，不在网卡消失时偷换；自动优先可用、具匹配地址且有网关的接口，多候选按明确稳定规则选择。保留配置文件有效覆盖与独立 CLI 行为，GUI 显示、就绪检查和实际打开结果一致。测双网卡、VPN、虚拟网卡、无网关、重名及重排。
- **#15** `I/driver.rs`、`G/src/platform.rs`、`C/src/npcap.rs`。共用可信系统目录候选顺序、架构、必要导出与服务判定，检测和运行阶段独立重新核验同一选择规则。不能只加载第一份可打开的 DLL；首选无效、次选可用时有确定回退。区分未安装、禁用、可按需启动但当前停止、服务运行但设备无法打开，不能把所有停止状态都要求重装。保留可选优化导出缺失时的兼容路径、cBPF、事件等待及取消。不得引入静态 Packet/wpcap 导入、任意路径搜索或修改驱动服务配置。
- **验收：** 模拟两份 Packet.dll 组合、错误位数、缺必需/可选导出、仅 wpcap、权限不足、服务不可用及候选在检测后改变。安装器判定、核心实际选择和用户提示符合同一策略。缺驱动仍可打开 GUI，静默模式不弹窗，终端安装在退出客户端前拒绝缺驱动环境。

### C2. 保存、启动与维护退出

- **#19** `U/controller.rs:786–825、1224–1325`、`G/src/{settings,platform,adapters,legacy_core}.rs`。检查 `join`、DPAPI/磁盘写入和读回、网卡与旧进程枚举、`schtasks.exe` 等慢操作。将会阻塞的操作交给有明确所有者的后台任务；UI 保持消息循环，不持控制器借用等待。保留设置串行写入、只持久化允许保存的内容、保存失败提示和先验证再开始的语义。以意图编号和设置修订号丢弃迟到回调，防止旧密码、网卡或自动登录选项被写回。
- **#25** 现有安装器等待 8 秒，启动项命令单次可到 10 秒。建立一个总截止时间并给会话下线与保存留余量，不累加多次完整超时。优先保留 8 秒维护契约；若确需调整，统一常量、错误文案、图形与终端路径、测试和两份 README。旧客户端迟迟未退出时安全停止安装，保持原文件不变，提示等待或手动退出。不得以杀进程、放弃线程或假报已停止达标。
- **验收：** 用可控阻塞的保存/枚举/自启替身证明 UI 仍能处理重绘、断开与退出；测试连续切换设置、保存失败、慢保存中换账号、断开后旧预检返回、维护退出与手动退出竞争、超时前后边界。模拟卡住时先验证禁止替换和禁止重启，再解除阻塞验证最终回收。保留安装器只重试驱动不退出客户端的行为。

## 7. D 批：工程与发行验证

### 明确 0.4.2 候选包契约

`G/Cargo.toml` 和相关锁文件只更新 GUI 项目应变的版本；GUI、Setup、卸载器的 Windows 版本 `0.4.2.0`。保留 `windows-v<version>` 标签格式，本次不创建标签。`G/publish-setup.ps1`、`G/publish-portable.ps1`、校验器和帮助示例必须同时更新，版本取自清单而不是散落硬编码。

| 位置 | 本地候选输出 |
| --- | --- |
| `$release` | `TideLink-0.4.2.exe`、`setup/TideLink-Setup-0.4.2.exe`、`TideLink-Portable-0.4.2-win-x64.zip`、`SHA256SUMS-native-0.4.2.txt` |
| `$payload` | `drcom4scutGUI.exe`、`uninstall.exe`，仅供打包和核验，前者与版本化 GUI 字节相同 |
| 便携 ZIP | 唯一顶层 `TideLink-Portable-0.4.2/`，含 `drcom4scutGUI.exe`、`README.txt`、`SHA256SUMS.txt` 及既有许可清单。README 解释运行文件名和数据路径沿用。 |
| 待正式发布时 | 对外附件 `TideLink-Setup-0.4.2.exe`、便携 ZIP、`TideLink-Source-0.4.2.zip`、`SHA256SUMS-0.4.2.txt`。外部清单按三个实际附件名；本地原生清单含 `setup/` 路径和 GUI。没有获准的最终提交时只做临时归档演练，不把旧 HEAD 冒充候选源码。 |

### 必做工程项

1. **#12 图标可复现。** 增加 `app.svg` → `app.ico` 的离线生成和检查入口，锁定渲染器、参数、尺寸、编码方式和依赖版本。核对 16、20、24、32、40、48、64、96、128、256 px，透明边缘、浅深色固定渐变。先在临时文件生成；若与现有 ICO 的像素或编码有差异，记录差异，不直接覆盖已批准图稿。验证 SVG 可渲染、尺寸无重复、图像有效，再按各 PE 自己的 `RT_GROUP_ICON`/`RT_ICON` 解析对应帧并与已批准 ICO 比对，不能对含嵌套 EXE 的整文件做一次字节搜索代替。
2. **#26 构建与预览路径。** `G/scripts/{capture-preview,capture-states,ui-smoke,ui-dpi,stress-cycle,measure-footprint}.ps1` 共用解析逻辑：显式 `-Exe` ＞ `CARGO_TARGET_DIR` ＞ 项目默认 `target`，按目标三元组和 profile 拼路径。设定的路径缺失必须打印实际查找路径并失败；测试相对/绝对路径、空格、显式优先、旧副本共存。日志输出最终 EXE 路径，必要时记录哈希。对齐 README、`BUILD.txt`、`build-gui.ps1` 的固定工具链及 `--locked`。R7 要同时覆盖有无旧 EXE。
3. **#27 独立 Windows CI。** 保持现有 `.github/workflows/rust.yml` 的上游 CLI 检查。补单独的 Windows x64 GNU 流程，PR、push 至少覆盖 `drcom4scut-rs/**`、`drcom4scut_0.3.1/vendor/**`、相关构建脚本及工作流自身，允许手动触发。固定 nightly、GNU `windres/ar/objdump`、Python 与实际校验依赖。最小只读权限，不需要凭据、Npcap、真实网络、管理员操作、交互桌面或上传发布。运行核心、GUI、维护二进制、离线集成、短 smoke、默认特性打包与正反验证；100 轮长测可手动执行。离线与正式产物隔离。检查 YAML 和路径过滤，未在远端执行就写未实跑。
4. **#28 扩展 `verify-native-release.py` 和 `test-verify-native-release.py`。** 由同一版本推导准确路径，不能用 `next(glob(...))`；拒绝错误或含糊输入。负例必须显式检查非零退出和预期原因，普通 Python 与 `python -O` 都有效。保留原有 5 项反例和 PE 架构、UAC、DPI、导入、独立核心缺失、嵌套载荷、字体、许可、ZIP、SHA-256 校验。加品牌/文件属性、三份图标、便携 README 模板展开、旧版本混放、重复/多余/缺失条目和过期内容。篡改测试尽量重算外层校验，证明指定内层检查真的失败；只改临时副本。
5. 新增源码 ZIP 验证模式，显式指定 Git revision、归档文件及顶层前缀。以 `git -c core.autocrlf=false -c core.eol=lf archive` 导出，逐项对照目标提交路径和 Git blob 字节；拒绝路径越界、重复、漏项、未跟踪文件与内容错位。用基线或临时测试仓库验证成功和失败分支，区分「校验工具已测试」与「0.4.2 最终源码包已核验」。
6. **#29 修正文档。** 在 `QUICK_REFERENCE.md`、`FINAL_SUMMARY.txt`、`OPTIMIZATION_SUMMARY.md`、`STABILITY_ANALYSIS.md`、`docs/ui-preview/PRODUCT.md`、`G/NATIVE_UI_REPORT.md` 和 `G/resources/fonts/README.md` 明示适用年代及现行入口，阻止将旧核心复制回 `G/resources` 或继续修改已删除的 `coreproc.rs`。保留原历史数据，不批量移动文件。同步更新 `C/PATCHES.md`、安装说明、构建路径和候选版本未发布状态。检查 Markdown 相对链接，区分历史下载示例和当前源码构建示例。

## 8. E 批：测出问题再优化，清理另交付

- **#20** `C/src/util.rs` 的 10 ms 兜底是理论唤醒上限，不等于高 CPU。分别测空闲、心跳、丢包、工作线程异常时的唤醒次数、CPU 时间、停止延迟与故障检测延迟。只有在故障通知可靠且收益可测时另提事件唤醒改造，保留丢通知保护。不以增加忙轮询换取退出速度。
- **#21** 旧审查发现日志目录首次不可写后句柄 +1，未证实泄漏。用同一进程先预热，再反复运行正常→不可写→恢复，至少四轮，记录每轮前后句柄、线程、私有提交、活动端点/订阅和日志资源。若持续增加，定位持有者和释放点并单独报告；区分一次初始化、预留地址空间、实际提交与泄漏。
- **#30** 输出候选表：路径、生产/测试/feature/脚本引用、用途、删除风险、替代、可省体积以及回退方法。复核 `G/src/ui/{hero,anim,textfield,winutil}.rs`、旧绘制与字体助手、`terminate_if_image`、`looks_like_our_residue`、`remove_empty_owned_dirs`、`user_data_ready` 与 `.ready`、`health.rs` 重复输入、`build-gui.ps1`、IDE 文件及历史截图。区分仅测试、公开接口、可选功能和真正不可达；同名函数或编译警告不是删除依据。
- 本轮不删 `G/resources/fonts/*.ttf.zlib`、历史 .NET 资源、独立 CLI、上游源码、协议库、旧报告、许可证、截图、历史 `release/`、`target/` 或本地图稿。两份字体和历史核心约占 **0.4.1 源码 ZIP 压缩数据** 的 83%，不是正式安装包节省量。若建议外置，另列 `embedded-fonts`、校验、可复现构建及合规影响。此次只删除被新实现直接替代的局部代码，并保留对应行为测试。

## 9. 可复核的构建和验证

在 Windows x64 仓库根目录新开 PowerShell，检查工具版本和依赖。以下命令基于当前入口；若新增集成测试、脚本或参数，请补充实际可复制的命令。所有输出必须进入本次唯一目录。禁止在正式发行目录上跑篡改测试。网络不可用时使用已缓存依赖，不能把解析失败记成测试通过。

### 9.1 隔离与单元测试

```powershell
$ErrorActionPreference = 'Stop'
$repo = (Get-Location).Path
$gui = Join-Path $repo 'drcom4scut-rs'
$core = Join-Path $repo 'drcom4scut_0.3.1\vendor\drcom4scut-0.3.2\Cargo.toml'
$tc = '+nightly-2026-09-06-x86_64-pc-windows-gnu'
$target = 'x86_64-pc-windows-gnu'
$work = Join-Path $env:TEMP ('tidelink042-' + [guid]::NewGuid().ToString('N'))
if ($work -match '[^\x00-\x7F]') { throw 'Choose a writable ASCII-only test root' }
$env:LOCALAPPDATA = Join-Path $work 'appdata'
$env:CARGO_TARGET_DIR = Join-Path $work 'test-target'
$prod = Join-Path $work 'prod-target'
$payload = Join-Path $work 'payload'
$release = Join-Path $work 'release'
New-Item -ItemType Directory -Path $env:LOCALAPPDATA -Force | Out-Null
function Check([string]$step) {
    if ($LASTEXITCODE -ne 0) { throw "$step failed ($LASTEXITCODE)" }
}
Get-Command cargo, rustc, windres, ar, objdump, python
& rustc $tc --version --verbose; Check 'toolchain'
Set-Location -LiteralPath $gui
& cargo $tc test --locked --target $target --manifest-path $core; Check 'core'
& cargo $tc test --locked --target $target --manifest-path $core --no-default-features --lib; Check 'core lib'
& cargo $tc test --locked --target $target --lib --bin drcom4scut-Setup --bin uninstall; Check 'GUI and maintenance'
& cargo $tc test --locked --target $target --lib --features offline-tests; Check 'offline controller'
& cargo $tc test --locked --release --target $target --lib; Check 'release GUI'
Write-Output $work
```

基线默认核心 35 通过/1 忽略，GUI 176/3，Setup 5/1，卸载器 4/1，共 220/6；这是审查记录，须重新实际执行。不要把不同 feature 或 profile 的同一套测试重复计为覆盖。确认 `controller_owns_real_offline_session_through_disconnect_and_reconnect` 真执行，不能以 0 匹配通过。`--lib` 不会运行新建的 `tests/`；按实际 `--test <name>` 和需要的 feature 补跑。按变更范围执行格式及静态检查，区分历史警告与新增问题，不做全仓格式化。

### 9.2 真实线程、隔离打包与反例

```powershell
& cargo $tc build --locked --release --target $target --features offline-tests --example session_smoke; Check 'session example'
& cargo $tc build --locked --release --target $target --example ui_preview; Check 'UI example'
$examples = Join-Path $env:CARGO_TARGET_DIR "$target\release\examples"
$smoke = Join-Path $examples 'session_smoke.exe'
$preview = Join-Path $examples 'ui_preview.exe'
& $smoke --cycles 100 --out (Join-Path $work 'session'); Check '100 sessions'
& $smoke --cycles 1 --rounds 4 --out (Join-Path $work 'faults'); Check 'repeated faults'
& powershell.exe -NoProfile -File .\publish-setup.ps1 -BuildDirectory $prod -PayloadDirectory $payload -ReleaseDirectory $release; Check 'setup'
& powershell.exe -NoProfile -File .\publish-portable.ps1 -ReleaseDirectory $release; Check 'portable'
& python .\scripts\verify-native-release.py $release $payload; Check 'release checks'
& python .\scripts\test-verify-native-release.py $release $payload $work; Check 'negative cases'
& python -O .\scripts\test-verify-native-release.py $release $payload $work; Check 'optimized negative cases'
Get-ChildItem -LiteralPath $release,$payload -Recurse -File | ForEach-Object {
    [pscustomobject]@{ Path=$_.FullName; Bytes=$_.Length; SHA256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }
}
```

正式包必须从默认特性干净构建，不能包含模拟成功、测试凭据或故障注入路径。记录正常轮次与 12 个原有故障/恢复场景及新增场景，确认结束时活动端点归零。给出停止延迟 P50、P95、最大值、预热前后资源；正常可控环境停止目标 3 秒内，遇到模拟卡死应报告等待，解除后完成回收，不承诺第三方驱动永久卡死也能按时返回。核对三份 EXE 的实际导入和资源，特别是 Setup 自身图标不能误读成其内嵌 GUI 的图标。

### 9.3 仅交互测试桌面和离屏渲染

```powershell
foreach ($name in 'capture-states','ui-smoke','ui-dpi','measure-footprint') {
    & powershell.exe -NoProfile -File ".\scripts\$name.ps1" -Exe $preview -OutDir (Join-Path $work $name)
    Check $name
}
& powershell.exe -NoProfile -File .\scripts\stress-cycle.ps1 -Exe $preview -Cycles 100 -OutDir (Join-Path $work 'windows'); Check '100 windows'
$env:DRCOM_UI_ARTIFACT_DIR = Join-Path $work 'installer-snapshots'
& cargo $tc test --locked --target $target --bin drcom4scut-Setup --bin uninstall render_compact_ -- --ignored --test-threads=1; Check 'only the two reviewed render tests'
Set-Location -LiteralPath $repo
git diff --check; Check 'whitespace'
git status -sb; Check 'status'
```

运行前重新确认 `render_compact_` 只匹配两个无系统副作用的离屏用例。另做一次不传 `-Exe` 的 R7 测试，不能只证明显式路径可用。100 次窗口开合和 100 次会话不是同一项证据。检查客户端、设置、安装和卸载的浅深色与多 DPI 截图，特别留意 TideLink 标题宽度、停止中按钮、错误提示与长路径裁切。预览不会验证真实托盘、管理员维护或真实网络。

## 10. 授权隔离验收、回退与交付

| 环境 | 必须记录的证据 |
| --- | --- |
| 干净 Windows x64，无驱动和开发工具 | 首次便携启动、缺驱动提示、静默模式、主窗口与托盘首次图标、安装器能打开，无启动时缺 DLL。 |
| 有兼容驱动的隔离 VM | 保存快照。分别测全新、0.3.x v1、0.4.0/0.4.1 v2、中文自定义路径、同版修复、GUI/CLI 升级、取消、卸载与重试。验证任务、旧密码哨兵、快捷方式、单一卸载键及其显示名、第三方文件、驱动保留、旧便携版正常退出。 |
| 隔离桌面 | Alt+Tab、任务栏、通知区、Explorer 重建、跨 DPI、仅托盘自启和切换主题。截屏之外记录实际 EXE 路径、版本和句柄变化。 |
| 已获准的测试网络及专用账号 | 分开观察真实 EAP Success 和完整 UDP 心跳；手动断开再连、换网卡、DHCP 变化、插拔、睡眠唤醒、夜间等待和长时间在线。记录时间、代次、错误阶段与恢复结果，不保存敏感包。不得由 HTTP 可达、模拟心跳或一次成功推断其它项目通过。 |

**回退要求：** 源码按 A1/A2/B1/B2/C1/C2/D 独立记录文件及依赖；回退某批时同步撤销依赖它的改动，保留原有用户修改。不靠清空设置或直接运行旧安装器回退。VM 用快照复原；实际升级失败按 A2 日志恢复与原版本匹配的文件、身份、入口和登记。已确认提交后的降级是独立操作，无匹配旧版备份时不承诺自动恢复，尤其不得把 v1 和 v2 混用。

**最终交付：** 在 `G/TIDELINK_0.4.2_REPORT.md` 记录下列内容，最后中文简报给出报告与候选包绝对路径：

- 基线、工具链、变更清单、命名兼容表和有意保留的旧标识。按 #1–#30 逐项填写「状态｜证据/测试名｜剩余风险或后续动作」，另列 TideLink 更名和快捷方式迁移，不把观察项当已修缺陷。
- R1–R7 的前后结果、事务失败矩阵、测试通过/忽略/失败数、实际命令、性能与资源结果、打包路径、大小、SHA-256、正反校验和 CI 实跑状态。附 E 批清理候选表，不夹带大规模删除。
- 单列「代码完成」「离线验证」「隔离 Windows 实测」「真实校园网实测」「是否允许发布」五个结论。每个未实测项给出最短复现步骤、所需环境及影响。无发布授权时不得操作正式 Release。任何可能误删、凭据不可读、重复客户端、未认证显示在线或恢复后混装的问题均不得标为已完成。
