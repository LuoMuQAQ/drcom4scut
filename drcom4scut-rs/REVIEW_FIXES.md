# 原生界面稳定性修复与审查记录

## 第三轮复查修复

1. **切换账号。** 原生密码框独立记录密码对应的学号。学号改变时立即恢复掩码并清空原密码，提交前再次核对归属。控制器在切换记忆偏好时也拒绝将未重新输入的旧密码关联到另一个学号。新增 Rust 用例 `toggling_remember_cannot_rebind_an_old_password_before_submit`，预览测试覆盖换号时密码可见、关闭再开启记忆、主按钮和托盘拒绝提交、重新输入后按 Enter 连接。
2. **在线开启记忆后立即重连。** 如果窗口在未记住密码时重建，离开活动会话时仅为同一学号、未编辑且为空的密码框恢复已记住的密码。先应用掩码，再显示表单。测试在原窗口内断开并立即重连，无需先收起或重开。
3. **计划任务本地化。** 创建、删除任务和卸载器查询任务路径时共用解码逻辑。优先读取 UTF-8，非 UTF-8 字节使用系统 OEM 代码页转换。`task_output_decodes_gbk_and_utf8_before_classifying_failures` 使用合成的 CP936 字节覆盖任务不存在和拒绝访问，另测 UTF-8、空输入和损坏字节。未实际创建或删除启动项。
4. **复现材料。** 性能记录仅保留可执行文件名，产物验证输出采用相对路径。第二轮记录已移除用户目录信息，修正了驱动下载测试的忽略原因。

详见 [第三轮验证结果](NATIVE_UI_REPORT.md)。以下保留第二轮记录。

## 第二轮稳定性修复

基线：`main` / `2950cfa14b713d9d7c16a5e1279b67aa645b90b1`。版本保持 **0.3.10**。三个只读子 Agent 分别审查了 Win32 生命周期、控制器状态机和隔离验证；主 Agent 实施、复核并运行测试。未提交、推送、发布或运行本轮正式二进制。资源实测、产物哈希及截图见 [NATIVE_UI_REPORT.md](NATIVE_UI_REPORT.md)。

## 指定问题

| 编号 | 根因与修复 | 验证 |
| --- | --- | --- |
| P1-01 重连密码 | 原来 EDIT、持久化设置、重连读取同一个密码槽。现在 EDIT 持有草稿；`Controller::session` 独立拥有本次认证使用的账号/密码，也代表持续连接意图；`Settings` 只保留允许持久化的数据。活动期间关闭窗口不捕获隐藏字段，关闭记住密码清除持久化密码而不终止会话；重新开启时可显式记住会话凭据。断开和退出释放会话；改账号但未重输密码时不复用旧账号密码。 | Rust 覆盖记住开/关/切换和换号；预览中未记住密码两次收起重开、替换 EDIT 均为空，注入失败后通过共同启动路径恢复；手动断开后，注入重试保持离线。没有读取或记录真实密码。 |
| P1-02 入口门禁 | 托盘绕过按钮的检查并可能覆盖启动错误。按钮、EDIT Enter、托盘及自动登录进入 `begin_connection`，此处和 `attempt_start` 共用 `start_gate`。真实客户端只有设置/配置、Npcap 和核心准备成功后才允许连接；忙、退出、在途、已持有核心或无重连意图均不启动。禁用时不保存草稿、不覆盖原错误。 | 暂缺 Npcap、核心不可用、配置初始化失败三组预览注入验证 Action/Enter/托盘路径；Rust 覆盖自动登录、重连及重复请求门禁。未运行真实认证核心。 |
| P2-01 GDI+ | 禁用了通知线程却没有 Hook/Unhook，末引用 shutdown 还可和下一次 startup 交错。选择 **A：默认后台线程**、空 `StartupOutput`；mutex 覆盖完整启动/关闭，最后一个 guard 关闭，`Canvas` 先释放 Graphics，路径、画刷、画笔在绘制调用内销毁。按需窗口在主消息环中途创建，Setup/uninstall 离屏测试没有同样的消息环，因此不选择需要为整个会话消息环配对 Hook/Unhook 的 B。普通 PE import 会加载 DLL；没有可视窗口时不启动 GDI+ 会话，不等于 DLL 未映射。 | [微软接口文档](https://learn.microsoft.com/en-us/windows/win32/api/gdiplusinit/ns-gdiplusinit-gdiplusstartupoutput)、并发会话绘制测试、Setup/uninstall 离屏快照及双组千次压力数据。 |
| P2-02 动画串页 | 定时器只看连接状态，复用了上一页 spinner 底图。启动与 tick 统一要求连接页、连接中、可见且未最小化、系统允许动画；切页/隐藏清补丁，脏帧不写旧缓存。偏好开关独立推进；多个开关重定向以当前进度为起点。 | 自动化等待设置页停表、角度不变、开关结束、返回和最小化/恢复；截图对照见报告。 |
| P2-03 明文残留 | 活动页隐藏的是原 EDIT，原掩码状态未更新。统一复掩码，覆盖提交（包括失败）、状态切换、设置、关闭尝试和托盘入口；通过 `EM_SETPASSWORDCHAR`，不重写文本。 | 独立合成复现：同一脚本在基线对“提交即掩码”断言失败，在修复版通过；冒烟对真实 `EM_GETPASSWORDCHAR` 断言，既有多 DPI 选择/撤销测试仍通过。 |
| P2-04 托盘恢复 | 只重试注册，主动隐藏后连续失败无入口。`TaskbarCreated` 使旧注册作废并立即重建；正常轮询也能发现 `NIM_MODIFY` 失败。主动收起后连续三次维护失败才恢复主窗口，恢复成功或托盘成功重置计数；冷启动静默不弹。 | 模拟注册失败给预览控制器发送本机注册的 `TaskbarCreated`，验证短暂失败不弹、持续失败恢复、无托盘不关闭唯一窗口、静默启动不弹、重复唤起仍一个窗口。未重启实际 Explorer。 |
| P3-01 校验路径 | 旧清单 Setup 项缺 `setup/`。`publish-portable.ps1` 从同一输出目录读 GUI/Setup 和生成的 ZIP，写 ASCII 清单并使用相对路径。两个发布脚本支持单独的 `-ReleaseDirectory`。 | 新、旧两份外层清单均从各自目录运行 `sha256sum -c`，各 3 项通过。另用 `scripts/verify-native-release.py` 检查新包字节与 PE manifest。 |

## 主动审查与处理

- **排队 Enter 可反转连接意图。** EDIT 的异步 Enter 改走幂等 Connect，而不是根据执行时状态反向操作；按键连发不重复执行。删除连接/退出时冗余的计划任务调整，避免旧连接请求被自启警告的嵌套消息循环恢复。自启仍由初始化和实际偏好变更处理。
- **显式选择的网卡短暂消失时可能改用其他网卡。** 打开菜单不再清空绑定；保留未连接占位，等原网卡出现。按 ID 优先、MAC 其次匹配最新枚举；可用性和启动 `--mac` 使用同次枚举，防止同 ID 新 MAC 使用旧参数。合成网卡测试覆盖消失和恢复。
- **设置读写失败可能覆盖历史数据。** 初始化失败不保存默认值；控制器只在候选写入成功后提交设置，DPAPI 临时文件校验成功才原子替换原文件，碰撞不删其他写者文件。自启错误尝试补偿写旧设置，补偿失败明示；删除计划任务不再把查询失败当作任务不存在。实际权限拒绝/计划任务未操作本机。
- **FFI 重入与销毁。** 在线绘制从控制器快照取账号，不再在 `RefCell` 借用内调用 EDIT `WM_GETTEXT`；预览查询只在借用外读长度和掩码。同步焦点、显示、菜单、Shell 操作留在借用外，入口用 `try_borrow_mut` 防止借用冲突 panic 越过 Win32。关闭防重入，创建主窗口防重入；`WM_NCDESTROY` 清除 `GWLP_USERDATA` 再回收，避免用旧状态。托盘绑定存放在本次注册的 HWND，删除注册前解除绑定，不使用跨代全局 HWND。`GetMessageW` 不再把 `-1` 当成功。
- **单实例有发布竞态及等待句柄顺序问题。** 先创建唤醒事件再争用锁；后台监听显式停表（停止事件）和 join 后才关 Windows 句柄。测试的退出事件名称与生产隔离。既有合成名字唤起测试通过；未对生产运行实例发送消息。
- **核心启动失败清理可能使用已释放的属性缓冲。** GUI 封装 `coreproc.rs` 用对齐缓冲并放入清理对象，确保 `DeleteProcThreadAttributeList` 先于缓冲释放。未更改认证核心二进制、源码或参数/协议语义；未用真实核心验证异常启动时序。
- **GDI 回退、DIB 与主题资源。** GDI+ 失败时释放 `Canvas` 再调用原始 GDI；检查主表面 DIB 的 `SelectObject`；主题变更异步重绘两个 EDIT（含边框）。查阅了 FONT/BRUSH/PEN/DIB 及 DC 配对、菜单释放、主题/DPI 缓存回收。绘图故障注入（包括共享 `winutil` 离屏缓冲）未穷举，不能据压力数据推断所有低内存路径安全。
- **旧测试有真实副作用。** 保留断言，把两个会启动认证核心的旧测试及一个删除真实 HKCU Run 值的旧测试改为显式隔离测试；不在宿主机执行。压力脚本记录每阶段私有工作集和累计 CPU，状态截图遇到 `PrintWindow` 失败会停止。

## 本轮新增 Rust 回归

- `hidden_draft_cannot_replace_session_or_save_unremembered_password`
- `remember_toggle_does_not_end_session_and_account_switch_is_explicit`
- `start_gate_blocks_initialization_duplicates_exit_and_retry_without_intent`
- `tray_recovery_requires_user_close_and_consecutive_failures`
- `adapter_refresh_keeps_explicit_identity_until_it_returns`
- `concurrent_sessions_can_draw_across_last_release`
- `write_with_failed_validation_preserves_original_and_cleans_own_temp`

## Git 范围与建议

业务改动集中于 `controller.rs`、`window.rs`、`paint.rs`；共享 Windows 支持涉及托盘、GDI+、EDIT、单实例、设置校验、网卡匹配和 GUI 的核心进程资源管理。其余是构建校验、预览脚本 | 原始数据 | 报告。没有改动 `src/`（根目录认证程序）、`drcom4scut_0.3.1/` 或 `resources/drcom4scut.exe`，不改变窗口布局、颜色、素材、版本或安装数据格式。

**建议下一步进入独立测试机或 VM 小范围验证，不建议直接覆盖生产客户端或发布。** 先验证实际 Explorer 重建和系统 DPI 迁移、单实例升级退出和安装卸载、计划任务权限；再在经授权的校园网环境验证 Npcap、网卡拔插/休眠恢复、核心崩溃后真实认证和 UDP 健康信号。千次压力只证明所测预览工作负载下的趋势，不能代替真实环境验证。
