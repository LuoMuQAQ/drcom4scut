# Sol 第四轮修复任务书 · TideLink 0.4.2（Windows x64）

**目标：修复第三轮独立复审确认的 2 项 P0、3 项 P1、1 项 P2，交付可复核的本地候选。不是发布授权。** 先复现，再加正式失败测试，再改实现。网络必须能使用操作系统实际接受的指定接口；安装器不能降级已提交版本、在恢复条件不足时修改系统入口，或在正式文件丢失时清掉最后的恢复副本。不能证明安全时，明确受阻并保留现场。

**阅读到第 11 节再动手。** 若工具按 50 KB 截断，请从第 300 行附近继续读取，避免漏掉打包、实机授权边界和退回条件。

## 1. 范围、优先级与交付顺序

先读本机 `handoff.md`、[第三轮报告](../drcom4scut-rs/TIDELINK_0.4.2_ROUND3_REPORT.md) 第 2–9 节、[第三轮任务书](SOL_TIDELINK_0.4.2_ROUND3.md) 的 A01–D06。此前约束见[第二轮任务书](SOL_TIDELINK_0.4.2_ROUND2.md)、[第二轮报告](../drcom4scut-rs/TIDELINK_0.4.2_ROUND2_REPORT.md)、[首轮任务书](SOL_TIDELINK_0.4.2.md)、[首轮报告](../drcom4scut-rs/TIDELINK_0.4.2_REPORT.md)。本文件是增量，不替代此前已通过的功能或安全断言。

| 编号 | 级别 / 批次 | 主要交付 | 验收入口 |
|---|---|---|---|
| S4-01 | P0 / A | Windows `IP_UNICAST_IF` 读回、真实回环工厂、手选不回退 | W01–W05，§3 |
| S4-02 | P0 / B | 两份旧进度原对象一起回退仍不能降级提交；明确独立阶段凭据及兼容边界 | J01–J06，§4 |
| S4-03 | P1 / B | 守住清理改名到最后一份证据被消费之间的正式目标 | K01–K05，§5 |
| S4-04 | P1 / B | 准备区的临时日志也要证明归属，独占创建失败不取得删除权 | P01–P04，§6 |
| S4-05 | P1 / B | 首次系统写入前确认完整恢复条件，缺失材料时写入次数为零 | E01–E05，§7 |
| S4-06 | P2 / C | 正常、故障、恢复样本分开，原始行可独立复算 | M01–M04，§8 |
| S4-07 | 必做 / D | 保留历轮回归，离线全量、长测、静态验伪、独立打包及第四轮报告 | §9、§11 |
| S4-08 | 发布前必做 / E | 获准后在隔离 Windows、交互桌面及测试网络实测 | §10；本轮默认不执行 |

**推荐顺序：** 保存接手状态 → 原样基线 → 隔离探针复现 → 正式红测 → A → B 的阶段设计与兼容表 → B 按准备、入口、提交/恢复、终态清理顺序实现 → C → D。A 可单独验证、回退；B 的四项只设计一次恢复格式和状态转换，不分四次升级日志。检查点之间保存变更清单、原始日志和失败原因。局部阻塞可继续独立项，但不能宣称整轮通过。先交付 A 的真实套接字对照和 B 的磁盘状态表，再投入长测及打包。

### 1.1 基线与不能触碰的范围

- `G/` = `drcom4scut-rs/`；`I/` = `G/src/install/`；`U/` = `G/src/ui/compact/`；`C/` = `drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/`。GUI 实际依赖 `C/` 的 `drcom_core`，不是仓库根 `src/`。下文行号是第三轮末定位提示，以函数和当前文件为准。
- **接手实际工作树。** 编写本计划时 `main` 的 HEAD 为 `63b76f06e7c3a947d0b97e4e324148cca57883d9`（0.4.1）；已有 69 个受跟踪文件修改，另有未跟踪文件，暂存区为空。0.4.2 三轮实现均未提交。不要用 `git archive HEAD`、只导出 `git diff`、第三轮 `before/` 或旧标签替代当前字节。若用户已有后续修改，先识别、保留、重新确认差异；不能强行恢复为下面列出的哈希。
- 保留正式名称 TideLink、蓝青「潮生」图标、Win32/GDI/GDI+ 系统字体界面、352 × 392 DIP、托盘存活、静默自启、按需窗口、单进程认证。不改认证算法、报文、服务器/端口规则、心跳、夜间等待或正常停止协议。不顺手改 UI、重构上游 CLI、升级无关依赖、全库格式化、删除历史资源或引入常驻服务。
- 外部品牌与内部身份分离。保留 `drcom4scutGUI.exe`、`uninstall.exe`、`PRODUCT_ID=drcom4scutGUI`、原卸载子键、`installId`、`originSid`、v1 读取/v2 写入、旧快捷方式目标核验、`data/users/<SID>`、`%LOCALAPPDATA%\drcom4scutGUI`、`settings.v1.dat`、DPAPI 熵 `drcom4scutGUI/settings.v1`、启动项、单实例锁、退出/唤醒事件及 CLI 参数。事务恢复格式与 `stateVersion=2` 无关。
- 现用工作站可能依赖客户端联网。**只做隔离离线实验。** 不运行正式 GUI、Setup、卸载器；不唤醒、退出、暂停或接管现用客户端。不加载真实驱动，不触碰实际安装树、真实设置、凭据、产品注册表、任务、Run、桌面或开始菜单。不要提权、下载、对外发包、改变网卡/路由/系统 DNS。`LOCALAPPDATA` 不隔离 HKLM、全局事件或驱动。使用合成账号和身份、临时文件、测试专属锁和事件、入口替身；不要打印真实身份、令牌、MAC 或认证报文。
- 唯一真实套接字例外见 §3：已验证软件回环、显式回环地址、临时端口、只设置本测试套接字选项，**不发送任何应用层报文**。其余全部模拟。禁止无筛选 `--ignored`，特别不能执行会删真实 Run 值、访问驱动或下载文件的忽略测试。
- 不执行 `git clean/reset/restore`，不暂存、提交、推送、打标签、签名、上传、发布或触发远端 CI。保留 `handoff.md` 本地排除、`docs/SOL_SINGLE_PROCESS_0.4.0.md`、`docs/logo-concepts/`、`docs/logo-exploration/`、旧任务书、报告、发行目录、前三轮候选、独立证据及其他未跟踪资料。不要清他人的临时文件或缓存。

## 2. 先保存现场、重建反例，再写正式红测

### 2.1 接手快照和空间

1. 记录 `git status -sb`、`git rev-parse HEAD`、`git log -4 --oneline`、`git diff --stat`、`git diff --cached --stat`、`git ls-files --others --exclude-standard`、`git check-ignore -v handoff.md`、工具链及剩余空间。编写计划时 C 盘约余 **8.9 GiB**，不要并发保留多份完整 debug/release target。先估算峰值；不足时改用获准的短 ASCII 本地路径或报告阻塞。仅在确认无进程占用、日志及哈希已保存后释放自己本轮可再生的临时构建目录。
2. 在仓库外新建第四轮证据根。以 `git ls-files -co --exclude-standard -z` 加本地 `handoff.md` 收集实际文件，保留 `before/` 原始字节和 `before.csv`（相对路径、长度、SHA-256）。检查重解析点、忽略的必需输入和新增文件，不带 `.git`、真实配置或生产产物进测试树。对工作树与接手快照单独比对，不能把前三轮变更重复计入第四轮。若 Git 中的已跟踪文件在工作树缺失，记为缺失，不取 HEAD 补齐。
3. 第三轮 Sol 证据根 `C:\Users\huzhe\AppData\Local\Temp\tl3-3fc66670`。`before/` 为第二轮末，不是本轮起点。对照 `before.csv`（265 条）、`round3-changes.csv`（14 条）、`round3-new-files.csv`（1 条）和 `artifacts-delivery.csv`，只认 `release-delivery/`、`payload-delivery/` 为第三轮最终包。第四轮任务书新增、`handoff.md` 任务区变化是预期差异。第三轮报告 SHA-256：`13e917b3ff935dedb8d3adbcf5ad405694be6cc0b56ef889ed01cc234f34d3fd`。
4. **先跑未注入副本。** 在短路径独立测试树使用 §9 的工具链、隔离环境及 `--locked --offline`，核心 `--features offline-tests --lib`、GUI `--features offline-tests --lib --bin drcom4scut-Setup --bin uninstall`。第三轮参考：核心 45/1、GUI 216/3、Setup 6/1、卸载 4/1，合计 **271 通过、6 忽略、0 失败**。记录实际结果；若不一致，先定位来源。每批测试按二进制和 profile 分别记账，同一测试不同配置不累加。

### 2.2 第三轮独立复审包

独立证据根：`C:\Users\huzhe\AppData\Local\Temp\tlr3.BVPUZa`。读 `README.md`、`install-review.log`、`committed-replay/`、`winsock.log`、`winsock-control-retry.log`、`winsock-restored.log`、`metrics.py`、`metrics.log`。`winsock-control.log` 是早期命令行参数错误，不能当红测。`extra*.log` 是早期重复运行，不叠加。`review-only.diff` SHA-256：**`f49e3927232e8deeda511d22db290261a3ed887ad8b067a93afda7b2fbb3f7be`**；只增加 6 项测试，不含临时字节序对照修改。

| 原探针 | 对应任务 | 第三轮末的预期复现 |
|---|---|---|
| `review_only_real_loopback_option` | W01 | 真实选项设置成功却被读回判断拒绝；DNS 工厂报错，UDP 返回 None |
| `review_only_checkpoint_pair` | J01 | 子进程 89；只有同事务两份早期原对象一起回退时，已提交文件被降级、入口仍新、返回成功 |
| `review_only_cleanup_must_keep_recovery` | K01 | 终态清理改名后移除正式卸载器，两种终态均丢失备份并返回成功 |
| `review_only_prepare_foreign_collision` | P01 | 两种 `.next` 独占创建报 Windows 80，重读清理却删了陌生文件 |
| `review_only_check_before_system_writes` | E01 | 缺三类关键材料时仍各执行一次模拟写入；缺 `plan.json` 为提前拦截对照 |
| `review_only_long_root_restart` | K05 | **通过对照**：子进程 90，200 UTF-16 根，两种终态 295/297 单元内部路径均可恢复 |

**只能在另建的无 `.git`、无外部链接、可丢弃的完整副本中应用探针。不得在工作区、正式红测树、打包树或生产 target 应用。** 原始 JSON 内的绝对路径、文件 ID 只用来读证，绝不把它们当成本次的实际日志去恢复。临时证据可能被系统清除，若缺失或源码不匹配，按 §§3–8 的步骤在新临时树重建，列明重建差异，不声称跑了不存在的原件。以下为 Git Bash 参考命令；先设置 `R4_COPY` 为专用探针副本的绝对路径、`R4_RUN` 为另一个全新 ASCII 运行目录。不得指向项目或旧证据目录。检查临时路径实际为本地 NTFS，且副本不是任何 Git 工作树的一部分。

证据根内 `SHA256-reviewed.txt` 校验的是归档内容，`input-SHA256.txt` 则在未注入副本根核对 `flow.rs`、`transaction.rs` 和 `socket.rs`。脚本中的 `git apply` 两步只对 `R4_COPY` 执行；不得把修复后的正式测试树用作该目录。若证据根、哈希、环境或复制范围无法核实，**不要执行以下脚本**，改用各节内置的重建方法，并说明限制。

```bash
set -euo pipefail
proof='C:/Users/huzhe/AppData/Local/Temp/tlr3.BVPUZa'
: "${R4_COPY:?set an absolute disposable source directory}"
: "${R4_RUN:?set an absolute fresh scratch directory}"
(cd "$proof" && sha256sum -c SHA256-reviewed.txt)
cd "$R4_COPY"
[[ ! -e .git && -d drcom4scut-rs && -d drcom4scut_0.3.1/vendor ]]
if git rev-parse --show-toplevel >/dev/null 2>&1; then echo 'Refuse a Git worktree'; exit 2; fi
[[ ! -e "$R4_RUN" ]]
mkdir "$R4_RUN"
run=$(cd "$R4_RUN" && pwd -W)
mkdir "$run/tmp" "$run/appdata"
export TEMP="$run/tmp" TMP="$run/tmp" LOCALAPPDATA="$run/appdata"
export CARGO_TARGET_DIR="$run/target" CARGO_NET_OFFLINE=true CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0
sha256sum -c "$proof/input-SHA256.txt"
git apply --check --ignore-space-change "$proof/review-only.diff"
git apply --ignore-space-change "$proof/review-only.diff"
cd drcom4scut-rs
tc=+nightly-2026-09-06-x86_64-pc-windows-gnu
t=x86_64-pc-windows-gnu
core=../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/Cargo.toml
app_rc=0; net_rc=0
cargo "$tc" test --locked --offline --target "$t" --features offline-tests --lib review_only_ -- --test-threads=1 --nocapture >"$run/install.log" 2>&1 || app_rc=$?
cargo "$tc" test --locked --offline --target "$t" --manifest-path "$core" --features offline-tests --lib review_only_real_loopback_option -- --nocapture >"$run/winsock.log" 2>&1 || net_rc=$?
printf 'install=%s winsock=%s\n' "$app_rc" "$net_rc" | tee "$run/probe-exits.txt"
grep -E 'test result:|child=89|child=90|after_rename=|callbacks=|foreign_preserved=|loopback index=' "$run/install.log" "$run/winsock.log"
```

原安装组 **5 匹配，1 通过 4 失败**，核心 **1 匹配 1 失败**，两条测试命令各为 101。脚本只收集证据；逐行确认失败落在指定断言，不能凭脚本末尾或 `101` 认定复现。编译失败、文件被占用、条件未命中或零匹配都不是有效红测。

### 2.3 正式测试先行

- 从未注入的第三轮代码新建正式 `round4_` 回归，先只添加测试和必要的 `cfg(test)` 故障注入点，保存红测源码差异、命令、日志和退出码。五项失败反例必须先红，K05 必须先绿。M01 另给可确定复算的失败用例，不能依靠运行时间恰好分出百分位。每个测例用独立目录；跨进程 `--exact` 完整名、专属环境变量、阶段命中标记和明确退出码。父进程必须重新读盘而不是沿用子进程内存。
- 每项记录原条件、注入时刻、系统调用结果、目标及保全位置的存在性/内容/身份、入口写入与补偿计数、终态、pending、二次重试。对照组和故障组分别断言。若修复后系统主动拒绝注入操作，必须证明已到预期窗口、拒绝原因及原对象未变，不能因夹具提前报错而判通过。所有 `cfg(test)` 子进程入口先验证实际路径位于本轮独立临时根内，拒绝根目录、越界、外部链接和意外继承的故障环境变量；测试失败不得对非本轮对象做清理。
- 新的正式测试不依赖 `tlr3.*`、`tl3-*` 或本机固定索引、绝对长度的临时前缀、固定 PID、固定 GUID。独立探针、原始现场、测试开关和凭据不得进入生产构建。原反例通过正式等价测试复验；如 API 已变化，明确映射，不要求旧探针在新安全语义下原样通过。

## 3. A · S4-01：让真实 Windows 手选套接字通过正确核验

**定位：** [socket.rs](../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/src/socket.rs) 的 `configure_interface`、`checked_interface_option`（20–86）、`dns_udp_socket`、`DnsRuntime::{bind_udp,connect_tcp}`、`socket_bind_at` 及 331–450 行测试；`C/src/device.rs::transport_binding`、`C/src/session.rs::run_generation`、`RealBackend`、`C/src/npcap.rs` 的 `IfIndex`、`U/controller.rs::session_config`。

### 3.1 红测和正确契约

原机软件回环接口类型 24、索引 1。向 `IPPROTO_IP/IP_UNICAST_IF` 传 `00 00 00 01`，Windows `getsockopt` 返回 `01 00 00 00`，原生 `u32` 是 1；第三轮 `u32::from_be(get()?)` 将其变成 16777216。`.1` 和 `.2` 上原始套接字能绑定并连接本地临时端口，但生产共用函数返回 `AddrNotAvailable / Err / None`。副本只把比较改成 `get()? != index`，实际函数通过，原模拟单测失败；复原后结果相反。这个对照不是对真实校园网连通性或 10022 的证明。

1. 在 Windows 专用边界明确**输入和输出各自的字节序**：保留 `set(index.to_be())`，按实际读回的原生 `u32` 严格比对索引，检查缓冲区长度 4、错误码和非零索引。可将适配收在 WinSock 包装内，公共接口只接收逻辑索引。不得随意同时接受 `x` 和 `x.swap_bytes()`，那会把另一个接口也算作正确；不得关闭校验或硬编码索引 1。若观察到其他平台契约差异，记录系统/架构、原始字节和条件，先受阻而不是猜。
2. 修正 `round3_interface_option_network_order_and_no_fallback` 的假设：发送端独立断言实际字节，接收替身返回原生索引，不从生产转换函数导出期望值；补错序、错误索引、异常长度及读取失败。原测试名称尽量保留，报告说明为何修正替身并展示改动前后的真实/模拟交叉结果。保留所有拒绝和不回退断言。
3. 将 W01 纳入 Windows 下正式测试，生产 `configure_interface` 不能被 `|_, _| Ok(())` 替换。用 `GetBestInterface` 仅查询 `127.0.0.1`，再用 `ConvertInterfaceIndexToLuid` 等确认软件回环；无法确认时停止该实测并明确环境受阻，不选任意可用接口。对端先绑 `127.0.0.1:0`，本端只用明确的 `127.0.0.1:0` / `127.0.0.2:0`，调用 `socket_bind_at(..., 0, ..., configure_interface)` 和 `dns_udp_socket(..., configure_interface)`，使用临时 socket 的 `local_addr()` 和独立原始选项读回核对。仅允许 UDP 本地 `connect`，不 `send/send_to`，不运行解析查询、不连接公网/校园网、不用认证固定端口。DNS TCP 工厂只做隔离注入契约检查，不进行 TCP 联网。
4. 保持从实际 `Device` 派生的 GUID/MAC/IPv4/IfIndex/代次关联；`Selected`、唯一解析的遗留手选 `UniqueMac` 不能回退到默认出口。`Configured` 自动选择和独立 CLI 不得被无意强制绑定。保留 DNS 实际创建回调对 wildcard 的覆写、UDP 从 36144 开始的既有端口策略、路由等待、取消和重连上限。不能让 `.local_addr()` 取代接口校验。日志只记失败阶段及必要错误类型，不泄漏凭据，也不要把本地判断失败伪装成 WSA 10022。

| 编号 | 必须覆盖 | 通过条件 |
|---|---|---|
| W01 | 独立原始 set/get、生产 helper、DNS UDP 工厂、会话共用 UDP 工厂；`.1` 和 `.2` | 记录实际索引、输入/输出四字节、读取长度、源地址及选项；`.1` 必须成功，`.2` 在原生对照可用时也必须成功。若原生对照确实无法绑定 `.2`，单列原因，不冒充双地址通过；不发送报文 |
| W02 | 非对称值如 `0x12345678`、0、读回相反字节序的另一个索引、长度异常、set/get 原生错误 | 非对称正确值通过，其他按错误拒绝；set 失败不得继续 get；禁止利用字节序对称值掩盖错误 |
| W03 | 模拟 DNS UDP wildcard、显式不匹配源、IPv6、备用解析器、TCP 工厂；测试连接后选项、地址和取消 | 同代绑定贯穿实际创建路径；设置失败不转 wildcard、不走无绑定 resolver、不尝试发送；模拟与真实回环证据分开 |
| W04 | 模拟相同 MAC/IP 不同 GUID、VPN 优先路由、索引复用、DHCP、拔插、旧解析迟到、休眠重开、取消 | 初开和重开均是指定设备；旧代事件不能恢复连接，Info/Logoff 与本代一致，端点归零，自动/CLI 行为不变 |
| W05 | 注入 `AddrInUse`、端口区间耗尽、10051/10065、地址不可用、选项拒绝、取消；用假的 bind/connect/wait，不实际扫描端口 | 仅端口冲突推进端口，验证首尾及次数；路由错误有限等待且可取消，其他失败不扫端口、不回退、不忙循环。不能据此宣称已定位历史 10022 |

## 4. B · S4-02：以真实阶段和终态决定是否可以恢复

**定位：** [transaction.rs](../drcom4scut-rs/src/install/transaction.rs) 的 `Journal`、`persist`（421–516）、`load_pending`（541–823）、`plan_bytes`、`start_entries`、`complete_entries`、`finish`、`verify_recovery`、`rollback`、`cleanup`；[flow.rs](../drcom4scut-rs/src/install/flow.rs) 的 `EntrySnapshot`、`install_files_frozen`、`recover_uncommitted`（659–669）、`cleanup_committed`、`install_package`。另查 `I/registry.rs`、`I/shortcuts.rs` 和所有维护入口。

### 4.1 原例与安全边界

合成 0.4.1 → 0.4.2。在实际 `tx.commit()` 完成六项文件应用、尚未 `start_entries()` 时，保留本事务的 `journal.json` 和 `checkpoint.json` 两个原始文件对象。只在新建临时 NTFS 树中用同卷硬链接留住对象 ID，另存字节证据；不能把普通复制当保留 ID。完成入口替身写入、`complete_entries()`、`finish()`，从盘确认 `committed=true` 后子进程退出 **89**。父进程在四棵独立树测试最新记录、还原单个旧对象、向两个最新对象写入旧字节、两个原始对象同时放回。对比事务 ID、对象 ID、六项变更、入口摘要及变更前后阶段，不编辑 JSON 字段。

原代码最后一种得到 `Ok(()) / 0.4.1 / gui-bytes / new-entry / callbacks=0 / pending=false`。这不是普通进程中断，不是硬断电，不是生产 ACL 越权证明。若新设计不允许保留多链接对象，必须另用测试文件系统模型重放同身份状态，不能只靠拒绝测试夹具回避实际阶段判断。

**故障模型必须写清：** 本轮必须能识别同事务的两份进度对象一起回退、但独立阶段证据或真实入口仍保留后续状态的场景。若所有文件、进度、独立凭据和外部入口都被一致回退到历史快照，单靠同一卷内信息无法证明历史最新性；说明限制，不承诺解决任意全盘回退。不能用第三份不断重写的相同 JSON、仅序号、时间戳、CRC、摘要或最新修改时间替代阶段证据。

### 4.2 先写设计说明，再按同一设计实现四项安装修复

1. 在第四轮证据目录写 `transaction-design.md`，列出每个阶段允许存在、必须存在、禁止出现、可被消费的对象及其 ID/摘要/ACL、哪些调用可写入口、崩溃后的处理、何时可释放句柄、如何兼容旧记录。固定受管六项依次为 `drcom4scutGUI.exe`、`uninstall.exe`、`licenses/NOTICE.txt`、`licenses/GPL-3.0.txt`、`licenses/lucide-LICENSE`、`install-state.json`，身份最后。继续冻结根、许可目录、旧状态、预期载荷、安装 ID/SID、必要 DACL、入口原值。不要用版本号或 PE 头代替完整性证明。
2. 推荐在不可变计划之外引入**不随两份进度覆盖的、单次发布的阶段证据**，至少区分「入口可能产生副作用」「最终提交已决定」「回滚已完成」。可选独占创建的独立记录或经证明的同卷目录阶段转换；在文件中绑定格式、事务 ID、规范根及对象身份、计划摘要、入口原态及预期结果、阶段。说明发布顺序、文件写完及同步、无覆盖发布、读回、冲突、持久化失败和清理顺序。不能让两份旧进度自己决定“无需查看后续凭据”。处理截断、缺失、同名替换、未发布临时对象和同时出现互斥终态。新名字必须纳入固定白名单、归属、路径预算和 K05。
3. 明确**唯一提交点**及其前后返回语义。文件和实际入口完整核验后才发布提交决定；一旦达到提交点，即使后续进度回写或清理失败，也只能向前核验或保留受阻，绝不进入补偿。提交点发布结果不确定时从磁盘重新判定，不能凭内存布尔值、单读 `journal.json` 或把失败当成未提交。不要出现两个可分别授权提交和回滚的决策源。记录 `finish()`、`committed()`、`commit_uncertain()` 与上层错误分支的映射。
4. 在任何可能修改外部入口前，冻结原态和预期变化。注册字段按存在性、类型、原始字节核对，路径规范化与固定字段范围分开；明确由本次写入的动态值如何冻结或验证。快捷方式按路径、目标、原始内容及本次创建/移除意图判断，保留第三方链接和不受管字段。区分「完整原态、完整新态、已知部分操作、第三方变化/不可读」。不要仅凭 `entries_started=false` 就跳过实际入口，或仅凭目标相同就覆盖未知后写内容。新旧值相同、无快捷方式、同版修复都可能缺少区分信号，此时依赖独立阶段证据，不得猜测。
5. 在 `flow` 层把真实/测试入口只读快照接入判定，必要时拆分只读加载与可执行决策。**先核验所有文件和入口，再授权任何补偿或删除。** `RegistrationSnapshot::matches_original` 等读取失败不得一律等价于「已知可补偿的部分登记」。跨账户无法核实旧快捷方式时保留受阻。入口本已恢复则不重复写；入口恢复失败不得先消费旧文件或快照。对已消费 `entries.json` 的清理重启，仍需足够终态信息；不可再假装从未写入口。
6. 若需要 `format=4`，一次引入并明确版本分派；保留 `format=0/2/3` 的真实旧夹具与专门兼容分支，不得改变安装身份或把旧缺字段反序列化成已确认状态。旧格式不可能补造当时未保存的凭据：可证明的旧终态和正常未提交现场按证据恢复；有歧义的旧进度与外部入口冲突、未知版本或未证实对象一律保全，提示使用匹配维护工具/人工核查。不要拒绝全部旧事务，也不要在未证明安全前原地改写现场。第三轮实际格式 3 的成对回退也要作为兼容测试。

### 4.3 最低决策表（所有调用方共用）

| 只读可验证状态 | 唯一允许方向 | 禁止事项 |
|---|---|---|
| 未发布准备区、未应用入口 | 仅按 §6 清理已证明对象；有歧义则保留 | 凭固定文件名删除或触碰正式文件 |
| 文件应用中或已完成，可信证据表明入口未动且实际入口为原态 | 完整核对后可按原策略逆向恢复 | 忽略外部入口差异或先改部分文件 |
| 存在入口意图，未过提交点，且能证明为本事务已知中间态 | 校验恢复材料，幂等恢复入口、再恢复文件，核实旧终态 | 重复写已恢复入口、覆盖未知改写、以进度缺字段免核验 |
| 提交决定可信且完整新终态可证 | 仅继续已提交清理；进度冲突无法安全协调时保持受阻 | 任何降级、逆向入口补偿或再次安装 |
| 已回滚且旧终态可证 | 只继续回滚清理；新装应核实原本不存在的文件仍不存在 | 再次补偿或把新出现的目标当残留删除 |
| 决策冲突、关键材料缺失、入口未知、对象/ACL/类型不符、多个事务 | 停止并可重复读盘检查，保留材料、准确报错 | 报告成功、删除唯一副本、启动驱动步骤或静默修复 |

### 4.4 阶段与回放矩阵

| 编号 | 必须覆盖 | 通过条件 |
|---|---|---|
| J01 | 原例四组，独立子进程确认已提交后退出 89；分别保留早期与提交后的两份原始字节、对象 ID 证据 | 最新组正常清理。其余组不得降级或反写入口；确证新终态才可向前完成，否则受阻，反复加载不破坏现场。六项、新入口、身份、个人哨兵逐项核实 |
| J02 | 仅旧主日志、仅旧 checkpoint、双旧字节、双旧对象；应用前、最后一项换完、入口前后、提交前后分别取样 | 进度相等不等于最新；缺失或错配独立证据、互斥终态、错误事务 ID、半写凭据均拒绝危险动作。另保留无故障完整回滚/清理对照 |
| J03 | 真实 `install_files_frozen` / 等效共享流程配注册与快捷方式替身，入口部分创建、删除、类型变化、写完、补偿后未记标志、第三方改写 | 正确识别旧/新/部分/未知；实际写入和恢复计数正确，跨进程再次恢复不得重复补偿，不覆盖第三方 |
| J04 | 独立凭据独占创建、写入、同步、发布前后、进度两次发布中间、最终确认前后注入错误或子进程退出 | 按设计表验证磁盘状态和实际处理方向；不确定绝不回滚已决定提交。解除可解除的锁后重读重试；同一步再次中断仍有证据 |
| J05 | 新装、原空目录、v1、0.4.1 v2、同版同字节、无需快捷方式、旧新登记值相同；迁移旧核心 | 不用内容相同推断阶段。原安装 ID、SID、数据不丢；v1 旧核心仅在确认提交且归属仍匹配时清理；不提前进入驱动流程 |
| J06 | 从旧实现生成真实格式 3 样本；保留格式 0/2 的完整、部分、空准备和清理残留；未知格式、多 pending | 不用新版序列化再改一个版本号冒充旧版。能证实者恢复；未证实者无副作用地受阻。覆盖 GUI/CLI 共用代码及卸载、驱动重试守卫 |

## 5. B · S4-03：终态清理保护正式安装树

**定位：** `I/transaction.rs::cleanup`（1796–1908）、`cleanup_member`（1421–1447）、`delete_verified`（1953–2000）、`verify_applied`、`verify_recovery`、`rollback`；`I/flow.rs::cleanup_committed`、`install_files_frozen`。保留第三轮 `old/` 独立副本、`swap/` 实际换出旧对象、`undo/` 逆向换出对象和同句柄验证删除，不能退回覆盖式替换。

**原例：** 已回滚和已提交两种事务，在终态校验之前或 `cleanup-renamed` 之后，测试外部移除正式 `uninstall.exe`。前者均正确拒绝且保留 `old`，后者均 `Ok(()) / pending=false / target=false / backup=false`。移除正式目标是测试注入，不是 Setup 主动删除。这里要保护的是**最后一份恢复材料被消费时对应的终态仍真实有效**。

1. 在任何不可逆清理前建立整个终态的保护。推荐先按固定顺序打开六项应存在的正式目标，通过同一句柄核验 ID、类型、长度、摘要和需要的权限，限制共享写入/删除，并验证根、`licenses` 和相关父目录身份，防止只固定文件却替换路径父级。全套获取失败时释放已持有句柄，保全材料；不得先删前几个再发现最后一个无法保护。核实 Windows 共享模式与现有读取/ACL/清理句柄兼容，不锁死自己的目录改名或新装空根删除。
2. 保持保护至最后相关副本与终态证据安全消费完毕。明确改名之前、改名以后、逐项删除之间、最后日志之前的检查和保护范围。目录改名仅改变位置，不代表内容永远有效。不能仅在 `cleanup-renamed` 后多算一次摘要，也不能只对被删备份加锁而不保护对应正式目标。若采用等价设计，说明何时阻止并发改变、何时保留实际可核实副本并停止。
3. 处理特殊情况：已回滚新装的目标是「不存在」，不能用先创建占位文件模拟原本不存在；使用受信目录、重新枚举和保留必要证据的策略，遇陌生对象不得删除。区分由本次创建和原有的根目录；清理中断后重新获取保护而不是信任旧句柄。终态入口、旧核心、恢复日志清理顺序要与 §4 一致。说明保护释放后发生的外部修改不属于已完成事务的保证范围。
4. 同一条清理路径必须覆盖首次完成、失败即时补偿、重启恢复及清理重试。故障处理明确「已提交，清理未完成」「回滚终态无法核实」「恢复材料缺失」，与「回滚成功」不同。不能以手工删除目录作为自动重试前提。

| 编号 | 必须覆盖 | 通过条件 |
|---|---|---|
| K01 | 复审四组：已提交/已回滚 × 校验前/清理改名后，外部尝试删除正式卸载器 | 成功移除时不报成功，材料及 pending 保留；若文件保护使移除失败，记录真实共享拒绝码并验证原对象未变。正常无干预两组均完成 |
| K02 | 遍历六项，改名后、删除 `old` 与 `swap/undo` 之间、最后证据前注入写入、删除、同内容换对象；另测根/许可目录替换 | 保护覆盖所有目标和路径关系。注入点确实到达；外部写入成功不得被覆盖，尚存的必要材料和受阻提示可定位 |
| K03 | 正式目标已持有不兼容句柄、旧副本或日志被锁、只读失败、清理中途进程退出，再次清理又中断 | 获取正式保护失败前不能消费任何恢复副本；部分清理可按终态继续，不重复入口操作；释放后可重试，不泄漏阻挡后续安装的句柄 |
| K04 | 已回滚的新装、原空目录、本次创建的新根、出现非受管数据/外来空目录、正常同版连续修复 | 正式目标应不存在时不删除陌生对象；原有根保留、仅删除可证明属于本次的空目录。对照成功后可再次安装和清理 |
| K05 | 200 UTF-16 单元含中文、空格、代理对的安装根，`cleanup-renamed` 后退出 90，父进程从盘处理两种终态；保留第三轮 15 组路径及 201 拒绝 | 原 `swap/undo` 实际最长样本分别 295/297 单元，记录新版最长组合。核实五项载荷及身份、pending 消失；新凭据也按完整内部路径验收。201 在退出请求前拒绝，不以缩短支持范围规避问题 |

## 6. B · S4-04：准备区不能把文件名当成删除授权

**定位：** `I/transaction.rs::begin_frozen`、`persist`（456–504）、`load_pending`（583–628、785–796）、`verify_owned`、`check_tree`、`cleanup`（1800–1832）；`I/acl.rs` 的私有目录、独占创建和 ACL 验证。

**原例：** `prepare-created` 后、首次独占创建前，向本轮测试准备目录单独放入 `journal.next` 或 `checkpoint.next`，字节为 `FOREIGN-CONTENT`。`begin()` 实际命中 Windows 80，下一次 `load_pending(...).cleanup()` 将其删除。尤其注意第二组：第一个日志临时文件可能已经由本次成功创建，但第二个没有。测试仅模拟受保护树内部故障，不推断普通用户可写生产私有目录。

- 将「允许出现」「创建意图」「独占创建成功及同句柄身份」「写入完成并确认」「可消费」分开。`residue=true`、私有 ACL、UUID、空文件、看起来像日志的字节、已创建另一个文件，都不能单独证明这个具体对象属于本次。检查 `.next`、`.json`、新阶段凭据及其临时名是否存在相同盲区。
- 推荐缩小无证据窗口：在可核验的准备阶段使用独占对象、记录和发布顺序保留创建凭据；进程尚存时以创建句柄/对象身份处理本次明确拥有的未完成对象；重启后若无可信身份，保留并报告具体文件。避免为凭据本身无限增加新临时日志；提交设计时说明最初一份凭据创建中断如何判定。可以选择安全阻塞不明残留，不能靠删除所有重名对象消除 pending。
- 保留严格的无副作用空准备、可信完整准备、旧空终态的维护能力。重点审查 `round2_restart_matrix_preparation_and_cleanup` 中 `prepare-partial`：若原夹具只是外部写一段 JSON，这与未知来源半写文件不可区分。拆成「真实创建流程中断、有证据」和「外来半写、无证据」两个测试，说明旧预期调整依据，不能删掉正常恢复对照或放宽陌生文件保护。可证明的早期残留应可重试；无法证明的明确受阻。
- 先对整个准备树只读检查；不信任路径拼接、单次 `exists`、忽略读取错误或盲删。逐对象核对父目录、类型、重解析链、所有者/ACL、ID 和适用内容，经同一受限句柄消费；有未知材料时不通过改名、移到别的清理分支或递归清除来绕过。旧格式缺 ID 不能默认授予删除权。

| 编号 | 必须覆盖 | 通过条件 |
|---|---|---|
| P01 | 首次 `journal.next` / `checkpoint.next` 冲突，分别在原目录及跨进程重新加载；记录真实创建失败原因 | 两个陌生占位对象字节和 ID 均保留。若设计不再尝试创建此名，证明新路径等价冲突会提前安全拒绝，旧名也不被清掉 |
| P02 | 0 字节、截断 JSON、内容合法但不同 ID、同名目录、已确认后换对象、锁、临时树内重解析替身 | 不能只凭名字或字节消费；目标和外部哨兵不动，重复读盘仍拒绝；含混合归属时先整体核查 |
| P03 | `prepare-created`、每个独占创建前后、写入中、同步后、两个发布动作之间、`prepare-persisted`、`active` 中断 | 空准备和可验证已创建材料可恢复；不可信半写保留并给准确提示。准备阶段从不修改正式载荷、系统入口或用户数据 |
| P04 | 一个创建成功另一个失败、准备区被换目录、新版凭据与旧版残留并存、人工撤掉仅由测试注入的占位后再试 | 不混淆对象，不能把冲突目录改名洗成可信清理残留。仅在剩余证据充分时继续，正常连续重试不遗留无意义 pending |

## 7. B · S4-05：首次入口写入前必须具有完整恢复能力

**定位：** `I/transaction.rs::save_entries`、`start_entries`（848–859）、`verify_staging_tree`（1638–1794）、`verify_recovery`（1450–1633）、`verify_applied`、`complete_entries`、`finish`；`I/flow.rs::install_files_frozen`（317–345）、`EntrySnapshot::{capture,matches_original,apply_links,restore,verify_links}` 及 `install_package`。

**原例：** 六项已应用后分别移除 `entries.json`、`old/uninstall.exe`、`swap/uninstall.exe`。第三轮 `start_entries()` 均 `Ok`，入口替身各写一次，随后 `finish()` 和 `load_pending()` 才报错。移除 `plan.json` 会提前拒绝，是重要对照。`entries_hash.is_some()` 不代表文件还在；`verify_owned` 遇缺失可返回成功；当前 `verify_recovery` 的入口检查还取决于 `entries_started`，不能简单在标志设置前原样调用就算完成。

1. 为「准备进入入口阶段」增加明确的只读校验模式，区分 required / optional / consumed / forbidden。复用 §4 的统一核验，不靠设置 `entries_started=true` 来触发检查，不把应用前合法的缺失与应用后必备的缺失混为一谈。
2. 要求固定六项实际载荷、身份、对象 ID、必要权限、完整计划、最新阶段证据、原入口快照及实际原态一致。升级时六项都要有可信的 `old/` 内容和 `swap/` 实际原对象；新装原本不存在则不能强要升级副本，反而应拒绝不明旧物。核对 `entries.json` 实体、对象归属、ACL、摘要、可解析结构、SID/允许路径/字段边界和实际原态。真实生产流程不能因 `skip_acl` 或测试 `entries=None` 而被豁免。测试允许注入 ACL 与入口后端，不得跳过待测的必要材料规则。
3. 建议顺序：全量只读检查及取得保护 → 持久化入口意图并读回 → 核对保护仍有效、实际入口仍为原态 → 首次外部写入 → 验证新入口和全部载荷 → 发布唯一提交决定。保护必要材料跨越检查与首次写入间隙，兼顾本次合法的日志更新。故障发生在意图落盘与回调之间时，区分「意图已产生」「真实副作用可能发生」；确认未写入时不应额外调用破坏性的恢复回调。
4. 文件已经应用但材料缺失时，不承诺一定能自动恢复。先保证外部写入为零，再依据确凿证据决定是否能安全回滚；证据不足保留 pending 和现有文件。第一次失败和重新加载必须一致。写入已经开始后发生故障按 §4 判断，不允许恢复一半时清掉入口原始值。错误消息包含阶段与相对文件名，不列出不存在的备份、不输出真实用户信息。

| 编号 | 必须覆盖 | 通过条件 |
|---|---|---|
| E01 | 原三项缺失加 `plan.json` 缺失对照，每项独立初始化完整升级，并加一个全部材料有效正对照 | 故障时 `start_entries` 或等效授权失败，入口写入 0、无错误补偿、无提交；正常组真的写入并完成，不以所有场景都拒绝过关 |
| E02 | 遍历六项 `old` / `swap`，逐一缺失、等长改写、同字节不同 ID；新装、同版、v1 与 v2 | 按原存在性决定必要材料；旧副本及实际对象不可相互替代。任何关键异常都在系统写入前停止 |
| E03 | `entries.json` 不存在、错误摘要、结构损坏、非法链接路径、非本用户、字段越界、不可读，进度或计划冲突 | 逐项命中目标检查，而非统一先在其他校验失败。冻结入口与当前值/类型不同或捕获失败不得授权 |
| E04 | 完整核验后、入口意图写出后、首次回调前注入缺失或改写；入口步骤完成一半后中断 | 前三种若注入成功则写入 0，若系统拒绝需证明保护生效。部分写入场景按真实证据幂等补偿或保全，不能误报未写入 |
| E05 | 用共享安装流程接入有状态的链接、登记替身；故障即时路径、重启路径、再次中断、恢复后同版重装 | 记录每个创建、移除、登记字段写入及还原次数；不能只测裸 `tx`。可恢复则完整一致，受阻则不越过驱动重试/卸载守卫 |

## 8. C · S4-06：长测统计必须可独立复算

**定位：** [offline.rs](../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/src/offline.rs) 的 `smoke`（474–655，尤其 597–607、624–652），[session_smoke.rs](../drcom4scut-rs/examples/session_smoke.rs) 的 `--cycles`、`--rounds`。检查 `G/scripts/session-evidence.ps1`、本地解析工具、文档及 Windows workflow 对输出的依赖。只改离线测量，不改生产重连/停止时序。

**第三轮证据：** 现有 `delays` 合并 `Fault::None`、`LogDisabled`、`LogUnwritable`，最后一个恢复场景也叫 `None`。每 100 轮纳入 103 个样本；每轮 1 个正常 + 13 个额外场景时实际混入 4 个。另有汇总和打印两次取时。独立 `metrics.py` 按第三轮相同排序下标复算如下（单位 ms）。

| 原始日志 | 前 100 个正常 P50/P95/最大 | 103 个混合 P50/P95/最大 | 正常总耗时 |
|---|---|---|---:|
| Sol `tl3-3fc66670/verified2-session-100.log` | 62 / **82** / 424 | 62 / 75 / 424 | 210707 |
| 独立调试宿主 `tlr3.BVPUZa/smoke.log` | 61 / 62 / **71** | 61 / 62 / 72 | 207979 |

1. 在生成场景时给出明确分类和轮内序号：`normal` 为前 N 个正常会话，`fault` 为 12 个故障，`recovery` 为最后一个正常恢复。不要只按 `kind=None` 分类。保持原有各故障语义及断言，`BlockedOpen` 的人为等待单列，不能混入正常统计。多轮分别清零，若额外展示跨轮汇总必须标注并用原始值重算，不平均各轮 P95。
2. 定义停止计时的起止点，保留请求停止至真正退出/资源回收口径，取一次 `stop_ms` 同时供原始行和统计使用。明确自动结束/未进入正常连接的故障耗时意义；不要把 0 当丢失或正常停止。输出每类 `count`、单位、P50/P95/max，保留原 `scenario`、`cycle`、`kind`、`elapsed_ms`、`stop_ms`、唤醒、端点及资源行。若保留旧汇总字段，明确只代表 normal；旧混合数只能标 `legacy_mixed`，不得作为正式正常指标。
3. 为历史可比性，排序后正常 P50 取从 0 起的 `n / 2`，P95 取 `((n - 1) * 95) / 100` 的整数下标，最大取末项。`n=0` 明确无样本，不能下溢或伪造 0；`n=1` 三者等于该值。文档说明现有小样本公式，例如两个样本时的下标，并给原始数，不把单样本统计写成稳定性证据。若另提供其他分位规范，另起字段且保留旧口径复算。
4. 增加独立复算器或等价校验步骤，不能只读宿主最终汇总。校验轮次、完整序号、每类个数、13 场景顺序/角色、全程 `endpoints=0`、打印行与汇总一致，输入不全、重复、串轮、截断或自相矛盾要非零退出。新脚本不得依赖 `Temp` 中的历史工具；若用 Python，不能只靠 `assert` 保证关键检查。旧日志可按前 N 条和尾部固定序列复算，缺历史文件时用固定合成数据，不覆盖旧报告。

| 编号 | 必须覆盖 | 通过条件 |
|---|---|---|
| M01 | 固定数组或合成场景，故障及恢复值故意远离正常值；最后一项也是 `None` | 改前可稳定复现混入，改后仅前 N 条影响正常统计。用独立预期数验证，不调用被测函数生成期望值 |
| M02 | 0、1、2、100 样本，重复值、边界值、零耗时、四轮累积状态；另测坏输入 | 空集合安全，边界和样本数准确；重复/漏行/错轮/错误汇总被拒绝，支持日志中的预期故障诊断行 |
| M03 | 复算两份历史 100 轮及 Sol `verified2-session-faults.log`；保留文件摘要 | 两组表格可复现；四轮每轮 normal=1，原混合=4。Sol 每轮实际正常值 62、61、61、62 ms；说明旧报告口径，不修改原件 |
| M04 | 最终源码 `--cycles 100` 和 `--cycles 1 --rounds 4`，同一宿主多轮资源观察 | 113 条为 100+12+1；56 条为 4×(1+12+1)。逐轮原始数复算一致，端点为零，不能把历史耗时硬编码为新构建目标 |

## 9. D · S4-07：全量回归、打包和证据

### 9.1 新环境、命令与结果记录

下面是**最终验收命令模板，不是已经执行的成绩**。从实际仓库根新开 PowerShell，使用已缓存的固定 nightly GNU、GNU Binutils、Python 3 和 Pillow。测试与生产 target 分离；基线/故障注入另用独立目录。运行前确认磁盘峰值、环境未遗留交付载荷覆盖变量或测试注入环境变量。所有命令单独保存完整输出、实际匹配数、退出码及时间；下面 `Check4` 只做退出码门禁，**不能替代匹配数、日志和断言审核**。开启终端记录或用独立包装逐条捕获 stdout/stderr，原始日志建议 UTF-8。设置离线只对当前终端有效。缺少缓存依赖时记录阻塞，不联网安装。

```powershell
$ErrorActionPreference = 'Stop'
$repo = (Get-Location).Path
$gui = Join-Path $repo 'drcom4scut-rs'
$core = Join-Path $repo 'drcom4scut_0.3.1\vendor\drcom4scut-0.3.2\Cargo.toml'
$tc = '+nightly-2026-09-06-x86_64-pc-windows-gnu'
$t = 'x86_64-pc-windows-gnu'
$work = Join-Path ([IO.Path]::GetTempPath()) ('tl4-' + [guid]::NewGuid().ToString('N').Substring(0,10))
if (($work -match '[^\x00-\x7F]') -or (Test-Path -LiteralPath $work)) { throw 'Choose a fresh short ASCII directory' }
if (!(Test-Path -LiteralPath $core) -or !(Test-Path -LiteralPath "$gui\publish-setup.ps1")) { throw 'Start in repository root' }
New-Item -ItemType Directory -Path $work | Out-Null
$env:TEMP = Join-Path $work 'tmp'
$env:TMP = $env:TEMP
$env:LOCALAPPDATA = Join-Path $work 'appdata'
$env:CARGO_TARGET_DIR = Join-Path $work 'test-target'
$env:CARGO_NET_OFFLINE = 'true'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:PYTHONDONTWRITEBYTECODE = '1'
$prod = Join-Path $work 'prod-target'
$payload = Join-Path $work 'payload-delivery'
$release = Join-Path $work 'release-delivery'
$scratch = Join-Path $work 'scratch'
New-Item -ItemType Directory -Path $env:TEMP,$env:LOCALAPPDATA,$scratch | Out-Null
function Check4([string]$step) {
    $code = $LASTEXITCODE
    "$step`t$code" | Add-Content -LiteralPath "$work\exits.tsv" -Encoding UTF8
    if ($code -ne 0) { throw "$step failed ($code)" }
}
Write-Output $work
Get-Command cargo,rustc,windres,ar,objdump,python
& rustc $tc --version --verbose; Check4 'toolchain'
& python -c 'import PIL; print(PIL.__version__)'; Check4 'Pillow'
Set-Location -LiteralPath $gui
& cargo $tc test --offline --locked --target $t --manifest-path $core --features offline-tests --lib round4_ -- --test-threads=1 --nocapture; Check4 'round4 core'
& cargo $tc test --offline --locked --target $t --features offline-tests --lib round4_ -- --test-threads=1 --nocapture; Check4 'round4 app'
& cargo $tc test --offline --locked --target $t --manifest-path $core --features offline-tests --lib round3_ -- --test-threads=1; Check4 'round3 core'
& cargo $tc test --offline --locked --target $t --features offline-tests --lib round3_ -- --test-threads=1; Check4 'round3 app'
& cargo $tc test --offline --locked --target $t --manifest-path $core; Check4 'core default'
& cargo $tc test --offline --locked --target $t --manifest-path $core --no-default-features --lib; Check4 'core library'
& cargo $tc test --offline --locked --target $t --manifest-path $core --features offline-tests --lib; Check4 'core offline'
& cargo $tc test --offline --locked --target $t --lib --bin drcom4scut-Setup --bin uninstall; Check4 'app default'
& cargo $tc test --offline --locked --target $t --features offline-tests --lib --bin drcom4scut-Setup --bin uninstall; Check4 'app offline'
& cargo $tc test --offline --locked --release --target $t --lib; Check4 'app release'
```

- `round4_` 两组必须都有实际执行，核对每个预期测试名及子进程触发；第三轮参考 `round3_` 核心 4、GUI 15。若改名、拆分或增加 `--test`、bin、例程、脚本，给对应表并显式补跑；确认 [Windows workflow](../.github/workflows/tidelink-windows.yml) 覆盖新增入口。需要时只改项目内相关 workflow，不在远端执行。不能用 271 加上重复 profile、参数化子场景、命令次数或旧探针的数量推算总数。
- 保留原始 R1–R7、第二轮 T01–T07/N01–N05、第三轮 A01–A04/B01–B07/C01–C04/D01–D06。特别核对无 Success 不报认证、旧 UDP 事件隔离、换址两协议退役、正常停止无误报、驱动缓存失败可单独重试、旧备份与同名目录、全部暂存检查、v1 迁移、入口部分写入还原、托盘内嵌资源和构建路径。
- 保留 `round2_restart_matrix_preparation_and_cleanup`、`round2_entry_interruption_restores_across_processes`、`round3_prior_checkpoint_preserves_complete_tree_or_material`、`round3_terminal_checkpoint_conflicts_and_partial_next_are_non_destructive`、`round3_actual_displaced_and_inverse_move_detect_late_writes`、`round3_upgrade_preflight_freezes_all_targets`、`round3_utf16_path_boundaries_and_long_upgrade_rollback`。原有空准备、未知材料与半写冲突的判断变更须按 §6 给出理由和双向对照。
- 保留 `selected_guid_survives_duplicate_mac_and_device_reopen`、`round3_selected_transport_rejects_reused_index_and_preserves_configured_policy`、`round3_actual_timer_and_session_wake_share_network_deadline`、`round2_controller_probe_threads_wait_and_cancel`。实际控制器模拟空枚举 6 次 50 ms 唤醒只一次预检、稳定等待网络、0 会话；可控 60 秒含首尾至多 31 次，取消后不重启。保留 2/5/15/30/60 秒退避、5 分钟冷却和夜间等待。

### 9.2 长测、图标、预览、默认特性构建

接续同一 PowerShell 环境。每个 `--out` 必须为尚不存在的新目录。开始打包前先按 §8 用独立解析器验收日志；新验证命令依实际落地路径写进报告。不要在同一 target 内并发链接仍正在运行的测试 EXE。已有脚本由子 PowerShell 调用，继承 `CARGO_NET_OFFLINE=true`，生产特性和输出目录不要沿用离线测试构建。

```powershell
& cargo $tc build --offline --locked --release --target $t --features offline-tests --example session_smoke --example icon_asset; Check4 'offline hosts'
& cargo $tc build --offline --locked --release --target $t --example ui_preview; Check4 'preview build only'
$examples = Join-Path $env:CARGO_TARGET_DIR "$t\release\examples"
& "$examples\session_smoke.exe" --cycles 100 --out "$work\session" 1> "$work\session-100.log" 2> "$work\session-100.err"; Check4 '100 sessions'
& "$examples\session_smoke.exe" --cycles 1 --rounds 4 --out "$work\faults" 1> "$work\faults-4.log" 2> "$work\faults-4.err"; Check4 'four fault rounds'
& "$examples\icon_asset.exe" "$work\generated.ico"; Check4 'icon generation'
& "$examples\icon_asset.exe" --probe-resource "$work\icon-probe"; Check4 'icon resources'
& python .\scripts\check-icon.py "$work\generated.ico"; Check4 'icon comparison'
& powershell.exe -NoProfile -File .\scripts\test-resolve-preview.ps1 -Scratch $scratch; Check4 'preview paths'
# Pause here: verify the two raw smoke logs and all gates before packaging.
& powershell.exe -NoProfile -File .\publish-setup.ps1 -BuildDirectory $prod -PayloadDirectory $payload -ReleaseDirectory $release; Check4 'setup package'
& powershell.exe -NoProfile -File .\publish-portable.ps1 -ReleaseDirectory $release; Check4 'portable package'
& python .\scripts\verify-native-release.py $release $payload; Check4 'release verification'
& python .\scripts\test-verify-native-release.py $release $payload $scratch; Check4 'negative cases'
& python -O .\scripts\test-verify-native-release.py $release $payload $scratch; Check4 'optimized negatives'
& python .\scripts\test-verify-source.py 63b76f06e7c3a947d0b97e4e324148cca57883d9 $scratch; Check4 'historical source verifier only'
Get-ChildItem -LiteralPath $release,$payload -Recurse -File | ForEach-Object {
    [pscustomobject]@{ Path=$_.FullName; Bytes=$_.Length; SHA256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }
} | Export-Csv -LiteralPath "$work\artifacts.csv" -NoTypeInformation -Encoding UTF8
Set-Location -LiteralPath $repo
& git -c core.whitespace=cr-at-eol diff --check; Check4 'whitespace'
& git status -sb; Check4 'status'
Write-Output $work
```

- 上面第二段按门禁分段执行，注释不是自动验证器。Windows PowerShell 5.1 重定向可能输出 UTF-16LE，保存原始文件并让解析器识别 BOM，或另存 UTF-8 副本核对行数。若 `Get-FileHash` 不可用，用 `hashlib.sha256` 等独立重算，不能跳过。每组正常受控停止目标小于 3 秒；`BlockedOpen` 人为卡住时不能假退出，释放后回收。记录端点、线程、句柄、私有提交、唤醒、配置和系统负载。一次 +1 不能当作持续泄漏或证明无泄漏。若改到相关源码必须重跑最终验证。
- 不启动 `ui_preview` 交互桌面。确需复核离屏渲染时先核查目标，只允许已知 Setup/卸载测试二进制中精确筛选的 `render_compact_` 离屏用例，各 1 项；不执行其他忽略项。`check-icon.py` 打印逐帧差异，需实际审查输出，绝不能用生成文件覆盖批准的 `resources/app.ico`。
- 交付仅在本轮全新 `release-delivery/` 和 `payload-delivery/`。清单为 `TideLink-0.4.2.exe`、`setup/TideLink-Setup-0.4.2.exe`、`TideLink-Portable-0.4.2-win-x64.zip`、`SHA256SUMS-native-0.4.2.txt`、`payload-delivery/drcom4scutGUI.exe`、`payload-delivery/uninstall.exe`。报告列每项绝对路径、字节数、SHA-256。对比独立 GUI、安装载荷和便携 ZIP 唯一 GUI 逐字节相同，核对 Setup 内载荷。禁止 `-UpdateUnversioned` 和覆盖历史包。
- 三份 PE 检查 AMD64、TideLink、0.4.2.0、PerMonitorV2、GUI `requireAdministrator`、Setup/卸载 `asInvoker`、10 档图标、导入、字体、许可、无独立认证核心；查测试探针、专属退出变量、合成凭据/后端等 ASCII 和 UTF-16LE 哨兵。发行反向校验普通和 `-O` 各至少 12 条；历史源码工具用 0.4.1 的 225 个 Git blob 和 5 个反例，不能称为第四轮源码验证或生成冒充正式版的源码 ZIP/总校验清单。没有通过本地关键门禁时不要交付为通过的候选，有诊断构建则明确隔离标记。

## 10. E · S4-08：另行授权的发布验收

**本节仅排期，不授予执行权限。** 在独立、可回滚的 Windows x64 VM、隔离桌面和获准网络上，先确认快照、专用账户、脱敏日志和恢复方式。以下没有实测的项目逐项列为发布阻塞，不因离线全绿而消失。

| 环境 | 需取得的独立证据 |
|---|---|
| 干净 Windows x64，默认长路径策略、管理员和普通用户 | 全新/已有空根安装、0.3.x v1 / 0.4.0 / 0.4.1 v2 升级、同版修复、GUI/CLI、200/201 边界、实际 ACL/所有者、HKLM、跨账号链接、合成 DPAPI 旧设置、偏好与自启、卸载及重试 |
| 带快照的故障 VM | J/K/P/E 关键点使用真实锁、共享冲突、入口局部故障、重启和再次中断；正常退出、杀测试子进程、旧记录故障注入和实际硬断电分开记录。VM 快照还原不是产品自行恢复 |
| 驱动、UAC 和交互桌面 | 首次便携、无驱动、缓存失败、只重试驱动、取消/重启分支；100 次窗口收放、托盘、跨 DPI/主题、Explorer 重建、断网 60 秒后恢复，未决事务时不得越过维护保护 |
| 双网卡隔离环境 | 记录系统构建、真实非回环索引的设置/读回，默认路由 A、手选 B、同/异 IP 和 MAC、VPN、索引复用、DHCP、拔插、休眠、端口冲突和取消。分别证实 EAP、DNS、UDP 物理出站与 Logoff。回环、Info 字段、`local_addr` 和模拟设备都不能替代物理证据 |
| 获准校园网及发布流程 | EAP Success、完整 UDP 心跳、长期运行、夜间等待、人工断连重连、历史 Windows 10022 独立定位。另行审批远端 CI、最终提交、源码 ZIP、签名策略、总校验清单、标签与发布；本轮一律不执行 |

## 11. 最终交付、退回条件与回退

新建 **`drcom4scut-rs/TIDELINK_0.4.2_ROUND4_REPORT.md`**，不修改前三轮报告和原始数据。更新 [PATCHES.md](../drcom4scut_0.3.1/vendor/drcom4scut-0.3.2/PATCHES.md) 的 vendored 核心变更与测试依据；修正用户可见行为和恢复提示所需的 [Windows 说明](../drcom4scut-rs/README.md)。仅可在本地 `handoff.md` 当前任务区补充报告入口，保持本地排除。所有文档写明未发布。

1. **逐项结论：** S4-01–S4-08 分别列「原失败 → 正式红测名称/日志 → 实现文件和函数 → 绿测与复算 → 未测范围」。W01–W05、J01–J06、K01–K05、P01–P04、E01–E05、M01–M04 共 **29 组**对应到测试名、实际匹配数、子场景、结果和证据路径。没有跑的写原因，不写成通过。补上阶段决策表、磁盘时序、兼容清单和不保证的故障模型。
2. **证据与可追溯性：** 给新根路径、环境、剩余空间、接手快照清单、`round4-changes.csv`、`round4-new-files.csv`、`round4.diff` 及各自摘要。相对接手快照列新增/修改/缺失、前后字节与 SHA-256；报告本身另列，避免自引用摘要。保存每条命令退出码、完整输出、关键前后记录、真实回环原始字节、两份长测逐行及复算结果、六项候选摘要、旧包未覆盖证明。用独立过程重读核对。敏感信息只用合成值。
3. **审查边界：** 明确区分第三轮原样、第三轮附加故障注入、本轮红测、本轮正式绿测、独立打包以及授权实机。若测试被改写，附语义前后对应，尤其 WinSock 假返回值、准备区外来半写和清理期间被系统拒绝的故障注入。不得以拒绝所有安装/恢复、全局忽略错误、减少覆盖、完全禁用手选、静默切换默认出口或任何绕开关键检查的方式过关。
4. **回退依赖：** A 的接口适配、真实/模拟测试与说明成组回退；B 的准备、记录读写、入口授权、终态、清理与维护守卫成组回退，先盘点新格式未决记录及兼容性，不能将新记录交给不识别它的旧安装器；C 的采样、输出、解析和文档成组回退。开发回退依据本轮接手快照和独有差异，由用户另行确认，不直接回到 Git 0.4.1。用户现场只依据可核实的材料或获准 VM 快照恢复，不建议删事务、清用户数据或旧版强行覆盖。
5. **退回条件：** 任一 P0/P1 仍可复现，正式测试零匹配或缺少关键对照，入口与文件不一致却返回成功，未知材料被删，手选绑定无真实回环成功证据，或候选无法对应最终源码，均退回本轮继续修复。统计仍不自洽时 S4-06 不通过。即使全部本地项目完成，最终状态也只能写「第四轮本地候选，待独立复审及授权实机验收，禁止正式发布」。
