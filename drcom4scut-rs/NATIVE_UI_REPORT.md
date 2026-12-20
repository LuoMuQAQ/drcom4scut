# 原生 Win32 界面测试报告

> 历史 0.3.11 及以前测量，数值保留供追溯。0.4.x TideLink 使用进程内认证和默认系统字体，独立核心资源及 `coreproc.rs` 已删除。[现行构建](BUILD.txt)、[0.4.2 候选验收](TIDELINK_0.4.2_REPORT.md)。

## Windows 0.3.11 发布验证

对应标签 `windows-v0.3.11`。以下结果来自改版号后重新构建的 Windows x64 产物。后续各轮章节保留开发时的版本号和原始测量记录。

- 默认配置和 `embedded-fonts` 配置的库测试分别通过 189、190 项，每组忽略 4 项。两组的 Setup 与 uninstall 各通过 2 项常规测试，各忽略 1 项。
- 独立预览通过 107 项交互断言和 280 项模拟 DPI 与命中范围断言。未运行可选桌面指针检查。
- GUI、Setup 和卸载器的 PE 清单版本均为 `0.3.11.0`。安装包和便携版内的 GUI 一致，内嵌认证核心、字体及 SHA-256 校验通过。
- 此轮未在真实校园网进行认证，未进行实际安装、卸载、计划任务变更或物理显示器切换。可执行文件未签名。

## 第五轮网卡选择与偏好动画（0.3.10）

固定窗口内的网卡列表使用当前主题，最多同时显示三行。打开时读缓存，异步枚举结束后按网卡标识恢复选择，按下到松开之间延后应用枚举结果。支持上下键、Home、End、翻页、滚轮、Enter 和 Esc。参见[浅色列表](screens/review-round5/09a-dropdown.png)、[深色列表](screens/review-round5/10a-dropdown-dark.png)、[长名称和滚动](screens/review-round5/09b-dropdown-long.png)。

开关单独计算 180 ms 动画进度，反向时从当前位置接续。仅重绘变化的开关及焦点环，静止时停止动画定时器。设置写入和开机启动任务更新在同一时刻只运行一个后台任务。连续更改合并到下一次保存，失败会撤回未保存的偏好并提示。连接、关闭窗口、退出之前会等待已有写入结束。

| 检查 | 结果 |
| --- | --- |
| 默认 / embedded-fonts | lib 分别通过 189 / 190 项，各忽略 4 项。两组的 Setup 和 uninstall 各通过 2 项，各忽略 1 项。 |
| `scripts/ui-smoke.ps1` | 107 项通过。125% 下模拟网卡枚举延迟 350 ms，单次点击至完成状态查询约 18.65 ms，先显示两张缓存网卡，随后可选第六张网卡。此计时包含脚本与消息往返，未测量屏幕实际呈现时间。 |
| `scripts/ui-dpi.ps1` | 280 项通过，覆盖 93 DPI 小工作区和 100%–300% 模拟缩放。另行执行的可选 `-CheckCursor` 遇到桌面指针移动，未计入通过数。 |
| `scripts/ui-smoke.ps1 -MeasureSwitches` | 相同 125% GNU Release 预览各往返三次。每次在 260 ms 内用 PrintWindow 采样第一条轨道的同一像素。第四轮可区分颜色数依次为 5、4、5、5、5、5，第五轮为 8、10、13、8、7、8。此值反映采到的中间状态，受采样时序影响，不能直接换算为帧率。 |
| `release/review-round5/` | GUI、Setup、卸载器和便携 ZIP 已构建，核心哈希、字体、清单和嵌入产物校验通过。 |

使用独立预览、合成凭据和模拟网卡。未修改真实开机启动任务，未进行真实网卡热插拔、认证、安装和物理显示器切换测试。

## 第四轮鼠标与开关边界回归（0.3.10）

旧版独立预览在 96 DPI 下点击设置页客户端坐标 (100, 115)，首行说明文字使第一个开关翻转。修复后，悬停、按下、释放均使用绘制开关的圆角轨道。账号和密码整行仍可点击聚焦，只有原生 EDIT 区域显示文本光标。拖选文本期间由 EDIT 管理光标。

| 检查 | 结果 |
| --- | --- |
| 默认 / embedded-fonts | lib 分别通过 184 / 185 项，各忽略 4 项。两组的 Setup、uninstall 各通过 2 项，各忽略 1 项。 |
| 独立预览 `scripts/ui-dpi.ps1 -CheckCursor` | 370 项通过，包括 40 项布局、240 项开关交互、90 项系统光标检查。模拟 96–288 DPI（步长 24）及 400 × 380 工作区下的 93 DPI。 |
| 独立预览 `scripts/ui-smoke.ps1` | 95 项通过。 |
| `release/review-round4/` | GUI、Setup、卸载器和便携 ZIP 已构建。核心哈希、嵌入内容、字体、PE 清单和 SHA256SUMS 校验通过。 |

开关检查使用窗口鼠标消息。可选的 `-CheckCursor` 将独立预览窗口移到鼠标下方，向命中的预览窗口或 EDIT 发送 WM_SETCURSOR，并读取系统光标。检查时需保持指针静止。测试没有移动系统指针、切换实体显示器、操作真实认证或安装客户端。

## 第三轮凭据与计划任务回归（0.3.10）

基于第二轮工作区修复，保持 352 × 392 DIP 主窗口及原始认证核心。使用 GNU Release 独立预览和合成账号。详见 [修复记录](REVIEW_FIXES.md)。

| 检查 | 本轮实测 |
| --- | --- |
| 默认 / embedded-fonts | lib 分别通过 182 / 183 项，每组跳过 4 项。两组的 Setup、uninstall 各通过 2 项常规测试。 |
| 安装器与卸载器离屏绘制 | 首次缺少输出目录，设置 `DRCOM_UI_ARTIFACT_DIR` 后重跑，两项均通过。仅检查渲染和输出，未做像素基准比对。 |
| [交互测试](screens/review-round3/round3-ui-smoke.log) | 95 项断言通过。新增换号后主按钮和托盘提交、重新输入、在线开启记忆后断开并立即重连。 |
| [DPI 与小工作区](screens/review-round3/round3-ui-dpi.log) | 40 项断言通过。 |
| [资源采样](screens/review-round3/footprint.csv) | 9 项断言通过。静默、开窗、收起时工作集分别为 9.24、16.03、14.91 MiB，Private Bytes 分别为 1.52、3.74、2.53 MiB。 |
| [开关窗口](screens/review-round3/cycles.csv) | 100 次，零失败。关态工作集峰值 15.63 MiB，关态 GDI、USER、句柄首尾均为 12、14、140。第二轮千次结果保留作历史参考。 |
| [构建校验](screens/review-round3/artifact-verification.txt) | 产物位于 `release/review-round3/`。GUI、Setup、uninstall、Portable 的哈希和大小见校验日志。核心、内嵌文件、字体、权限、DPI 清单和内外层哈希校验通过。 |

本轮未在真实校园网认证，未运行正式 GUI、安装或卸载，未改动真实计划任务。四项默认跳过的 lib 测试包括联网下载和签名校验、两项真实核心启动、一项删除旧启动项。系统托盘注册、Explorer 重启、物理显示器切换及真实中文系统任务权限仍需隔离验收。

## 第二轮：稳定性回归与性能复测（0.3.10）

同一台 Windows 11 x64 宿主机、125% 系统缩放、锁定的 `nightly-2026-09-06-x86_64-pc-windows-gnu` / GNU Release。使用独立 `ui_preview` 进程、合成凭据及临时目录。基线预览从 `2950cfa14b713d9d7c16a5e1279b67aa645b90b1` 的 Git archive 重新构建；两组使用相同测量脚本。**没有测试真实认证、真实托盘注册或安装，不包含真实 GUI/认证核心的运行时资源。** 未修剪工作集。下方第一轮内容保留为历史记录；已知问题的根因和处理见 [REVIEW_FIXES.md](REVIEW_FIXES.md)。

### 回归结果

| 检查 | 本轮结果 |
| --- | --- |
| `cargo test --locked --target x86_64-pc-windows-gnu` | lib **180** 通过 / 4 忽略；Setup **2**、uninstall **2** 通过 / 各 1 忽略；doc-tests 0。无失败。 |
| `cargo test --locked --target x86_64-pc-windows-gnu --features embedded-fonts --lib --bin drcom4scut-Setup --bin uninstall` | lib **181** 通过 / 4 忽略；Setup **2**、uninstall **2** 通过 / 各 1 忽略。无失败。 |
| `cargo test --locked --target x86_64-pc-windows-gnu --features embedded-fonts --bin drcom4scut-Setup --bin uninstall render_heroui_ -- --ignored` | Setup/uninstall 离屏快照各 **1** 通过，约 16.84 s / 17.77 s；没有 golden 像素比对。 |
| `scripts/ui-smoke.ps1` | **89** 项断言。包含 EDIT 的 Tab/Enter/Escape、提交/断开/重开掩码、浅深切换、设置开关、spinner 停止/恢复、两次收起后用同会话重试、禁用连接入口、托盘持续失败和静默自启。 |
| `scripts/ui-dpi.ps1` | **40** 项断言；模拟 100%–300% 每 25% 检查窗口尺寸、两个 EDIT、内容/掩码；300% 为 1056 × 1176 px。400 × 380 px 小工作区有效 DPI 93，窗口 341 × 380 px。未改系统 DPI。 |
| `scripts/capture-states.ps1` | **11** 张，全部 `PrintWindow=True`；首用、离线、连接中、在线、等待、恢复、失败、设置和 3 个深色场景。 |
| `scripts/measure-footprint.ps1` / `scripts/stress-cycle.ps1 -Cycles 1000` | 各版本 footprint **9** 项；基线和本轮各 **1000** 次，关后 0 个主窗口、开后 1 个，失败 0。 |

lib 默认跳过四项测试。其中一项需联网下载驱动并验证签名，两项会启动认证核心，一项会删除真实旧版自启 Run 值。这四项都未在宿主机运行。Setup/uninstall 的两个离屏快照测试按上表单独运行。预览脚本显式传 `-Exe` 本轮独立预览路径和 `-OutDir` 临时路径。不要把正式 GUI 当预览。

迭代期间首次 DPI 脚本未适配新增诊断字段、首次静默故障测试漏传 `--ui-preview`，修正脚本后从头复验。用扩展冒烟去跑基线时曾停在 Tab 的实际焦点断言；该中断不能用来证明指定回归。另运行单一掩码用例确认：基线到达 `Connecting` 仍为明文、修复版立即掩码。

### 资源：单次静默 → 打开 → 收起（基线 → 本轮）

单位 MiB = 1,048,576 bytes。三阶段都各采样 3 s，基线和本轮的每个阶段均记录 **0.0 ms CPU**（不表示无限时长恰为零）。原始文件：[基线](screens/review-round2/baseline/footprint.csv)、[本轮](screens/review-round2/final/footprint.csv)。

| 阶段 | Working Set | Private Bytes | Private WS | GDI / USER | 句柄 | 线程 |
| --- | ---: | ---: | ---: | --- | ---: | ---: |
| 静默控制器 | 9.22 → 9.24 | 1.53 → 1.52 | 1.07 → 1.08 | 0/3 → 0/3 | 114 → 114 | 4 → 4 |
| 浅色窗口打开 | 15.85 → 16.04 | 3.71 → 3.75 | 2.86 → 2.89 | 43/18 → 43/21 | 141 → 146 | 4 → 5 |
| 收起后 | 14.73 → 14.92 | 2.51 → 2.54 | 1.69 → 1.69 | 12/14 → 12/14 | 140 → 140 | 4 → 4 |

窗口打开多 1 个线程，与 GDI+ 恢复默认后台通知线程一致；收起后沿用预览的控制器线程基线。打开时 USER/句柄增加，收起后回到同组基线。`gdiplus.dll` 是普通 PE 导入；静默状态**不调用 Startup**，不声称 DLL 未映射。正式 GUI **5,570,560 bytes**（基线 5,565,952，+4,608 bytes，仍约 5.31 MiB）。

### 千次开关压力

原始数据（包括每次 CPU 时间、窗口数量、Working Set、Private Bytes、Private Working Set、GDI/USER、句柄和线程）：[基线 1000 行](screens/review-round2/baseline/cycles.csv) · [本轮 1000 行](screens/review-round2/final/cycles.csv)；另见 [基线阶段快照](screens/review-round2/baseline/snapshots.csv)、[本轮阶段快照](screens/review-round2/final/snapshots.csv) 和 [本轮汇总](screens/review-round2/final/summary.txt)。Private WS 使用 `PROCESS_MEMORY_COUNTERS_EX2`；CPU 为被测进程累计 CPU，不含 PowerShell。耗时从外部发消息到窗口销毁或首帧响应，包含轮询和消息调度延迟。

| 指标 | 基线 | 本轮 |
| --- | ---: | ---: |
| 关闭 median / p95 / max | 17.88 / 27.36 / 36.30 ms | 18.06 / 27.82 / 37.24 ms |
| 重开 median / p95 / max | 49.52 / 72.46 / 102.05 ms | 58.63 / 80.68 / 92.71 ms |
| 循环阶段累计 CPU | 39.00 s | 45.89 s |
| GDI open/closed 峰值 | 43/12 | 43/12 |
| USER open/closed 峰值 | 19/15 | 22/14 |
| 句柄 open/closed 峰值 | 142/141 | 147/141 |

每列为 **中位数 / 峰值**（MiB）：

| 循环 | 基线关后 Private Bytes | 本轮关后 Private Bytes | 本轮开后 Private Bytes | 本轮关后 WS | 本轮关后 Private WS |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1–10 | 2.74 / 3.37 | 2.89 / 3.18 | 4.15 / 4.39 | 15.31 / 15.47 | 2.08 / 2.23 |
| 11–100 | 3.05 / 3.35 | 3.18 / 3.45 | 4.38 / 4.65 | 15.59 / 15.70 | 2.33 / 2.44 |
| 101–200 | 3.11 / 3.35 | 3.20 / 3.48 | 4.40 / 4.70 | 15.64 / 15.78 | 2.38 / 2.50 |
| 201–400 | 3.20 / 3.98 | 3.27 / 3.63 | 4.49 / 4.81 | 15.75 / 15.89 | 2.45 / 2.56 |
| 401–600 | 3.75 / 3.98 | 3.35 / 4.07 | 4.57 / 5.29 | 15.86 / 16.29 | 2.51 / 2.92 |
| 601–800 | 3.81 / 3.98 | 3.93 / 4.07 | 5.15 / 5.29 | 16.27 / 16.48 | 2.89 / 3.10 |
| 801–990 | 3.95 / 3.95 | 3.94 / 4.04 | 5.16 / 5.27 | 16.35 / 16.62 | 2.96 / 3.23 |
| 991–1000 | 3.91 / 3.95 | 4.04 / 4.04 | 5.27 / 5.27 | 16.52 / 16.52 | 3.13 / 3.13 |

上一轮 100 次报告的关后 Private Bytes 约 2.56 → 3.02 MiB；本次同机两组都出现类似先增后趋平的趋势。本轮较大的中位数跃升出现在循环 601–800；其后中位数仍有小幅增长，峰值未再超过 4.07 MiB。打开/关闭差约 1.2 MiB，符合 DIB/场景表面及窗口对象随窗口销毁释放；关后 GDI 稳定 12、USER 14、句柄仅 140 → 141，没有持续增长的计数证据。增长不呈每次固定增量，而且基线也出现，符合进程/系统缓存、堆提交保留及页驻留变化，但没有堆栈归因，不能排除小型泄漏或保证更长时段不再增长。若要归因，在隔离 VM 加 WPR 堆分配采样和虚拟内存区间快照。单次三阶段达资源目标；**千次后关态 WS 最高 16.62 MiB，超过 16 MiB 参考值**；重开中位数增加 9.11 ms，换取正确 GDI+ 会话管理，不能把全部延时差归给通知线程。

### 截图

仅包含合成数据：[连接中进入偏好](screens/review-round2/smoke/13-connecting-settings.png) · [返回连接页](screens/review-round2/smoke/14-return-to-connecting.png) · [断开复掩码](screens/review-round2/smoke/09-after-disconnect.png) · [托盘恢复](screens/review-round2/smoke/15-tray-recovery.png) · [深色在线](screens/review-round2/states/dark-online.png) · [300%](screens/review-round2/dpi/dpi-288.png) · [小工作区](screens/review-round2/dpi/small-work-400x380.png)。

### 本地构建产物和验证

输出目录：`drcom4scut-rs/release/review-round2/`（Git 忽略目录；没有覆盖旧版本化和无版本 EXE）。`uninstall.exe` 是 staging 卸载器的校验一致副本，不是单独发行包。

| 相对路径 | bytes | SHA-256 |
| --- | ---: | --- |
| `drcom4scutGUI-0.3.10.exe` | 5,570,560 | `e0b1ba2d1ed16118c5553c21909b07a59c0481fa5318030141ccf81d629459c7` |
| `setup/drcom4scut-Setup-0.3.10.exe` | 38,654,464 | `5a1f385c45c9188e0ede8305d367bfee6f2a592d19ab634202f4402e662e919d` |
| `uninstall.exe` | 14,903,296 | `6e1a84bb7d7d4327502a1a0e233209bd21d08fe19567018c7a66c5523766d9bc` |
| `drcom4scut-Portable-0.3.10-win-x64.zip` | 2,706,610 | `66f909542781e12391394689d98daa510d6edda44591c0a805cd44d73b9db2f5` |

`sha256sum -c SHA256SUMS-native-0.3.10.txt` 三项通过。`scripts/verify-native-release.py` 只读验证核心完整字节在 GUI 内且核心 SHA-256 为 `21b56c6684ee6bcbf37e41479eaf999ff8d82afc5cc9adb1d5b57e3c2cc39b73`，Setup 内嵌最新 GUI 和卸载器，Portable 内 GUI 与 Release 完全相同且 8 项内层校验通过；GUI 无两份 Noto Sans SC 字体二进制，Setup 自身及 uninstall 都含所需字体。三个 PE 的实际 manifest 均为 `amd64` / `0.3.10.0` / `PerMonitorV2`，GUI `requireAdministrator`，Setup/uninstall 保持 `asInvoker` 和各自提权流程（不执行验证）。[产物校验日志](screens/review-round2/final/artifact-verification.txt)。

### 未验证与签核

未运行真实 GUI、认证核心、Setup/uninstall，不改校园网、用户设置、计划任务或已安装程序。真实 Explorer 重启、显示器跨 DPI、IME 候选/硬件输入、自动登录认证、休眠/网卡拔插后的 UDP 健康恢复、UAC/权限拒绝及升级卸载需隔离环境验证。没有证据宣称无内存泄漏。**建议先在独立测试机或 VM 做真实环境小范围验收，不建议直接上线或替换现有客户端。**

---

## 第一轮历史记录（2026-12-17）

- 日期：2026-12-17
- 版本：0.3.10（认证核心仍为 0.3.2）
- 环境：Windows 11 Pro 10.0.26300，x64，系统缩放 125%，浅色主题
- 构建：Rust `nightly-2026-09-06`，发布目标 `x86_64-pc-windows-gnu`
- 预览/测量程序：`target/x86_64-pc-windows-gnu/release/examples/ui_preview.exe`
  （与发布 GUI 共用 UI、控制器和绘制代码；模拟状态，不启动真实认证、不读写真实设置、不注册托盘）

## 1. 结论

1. 主界面已替换为纯 Win32 + GDI/GDI+ 自绘实现，不再依赖 GPUI、WebGPU/D3D11、WebView2、Electron、Tauri、Qt 或 Flutter。
2. 按已确认的 352 × 392 DIP 设计重绘，登录、连接状态、偏好设置共用固定尺寸；浅色/深色、焦点环、圆角、原生 EDIT 输入、密码显示/隐藏、键盘 Tab/Enter 和开关动画均已实现。
3. 隐藏控制器与主窗口生命周期分离：静默自启只创建后台控制器；关闭到托盘后主窗口、字体、DIB、SVG 缓存、GDI+ 会话全部释放；重新打开重建并从控制器恢复状态。
4. 发布产物显著缩小；认证核心及其 SHA-256 未改变。
5. 模拟 UI 冒烟测试 60 项断言、DPI/小工作区测试 40 项断言、100 次开关窗口压力测试全部通过。Rust lib 测试 176 项通过，另有 1 项需联网下载驱动并验证签名的测试被忽略。
6. 真实认证、真实托盘/自启、安装/卸载和真实显示器 DPI 切换未在本轮执行，详见第 9 节；本报告不把模拟状态描述为真实认证成功。

## 2. 架构与生命周期

- **隐藏控制器**：不可见顶层窗口持有单实例端点、设置、托盘、认证核心、健康监测、重连退避和日志轮询。静默启动不创建主窗口，也不创建字体/位图/DC/GDI+ 绘制对象。
- **按需主窗口**：独立的 `DrcomNativeMainWnd` 顶层窗口；首次打开或托盘唤起时创建，使用 DWM cloak 完成首帧后显示。关闭到托盘时 `DestroyWindow`，`WM_NCDESTROY` 释放 `RefCell<Ui>`、`Gfx`、字体、DIB、SVG 位图和 GDI+ 会话。
- **GDI+ 会话**：按引用计数管理，`Gfx` 在窗口存续期间持有一个会话；最后一个会话释放时调用 `GdiplusShutdown`，再次打开窗口时重新初始化。静默状态不启动 GDI+ 会话（DLL 本身是普通导入）。
- **绘制**：事件驱动；静态界面只在上次脏标记或尺寸变化时重绘，普通 WM_PAINT 仅 BitBlt 缓存。只有“正在连接”时存在 33 ms 定时器绘制 spinner；没有空闲动画或持续渲染。
- **DPI/主题**：PerMonitorV2 manifest；按有效 DPI 重建布局、字体与缓存；小工作区按比例降低有效 DPI。浅色/深色主题在运行时重建缓存和 DWM 属性。
- **输入**：学号/密码使用原生 EDIT 子控件（保留 IME、选择、撤销、剪贴板、密码掩码），通过子类化把 Enter/Tab/Escape 映射到自绘控制器，并补充单行 EDIT 的 Ctrl+A。

## 3. 视觉核对

以 `docs/ui-preview/gpui.png`、`gpui-settings.png`、`gpui-online-dark.png`（440 × 490，125%）为基准，用 `PrintWindow` 捕获 440 × 490 实际窗口，计算 RGB 三通道最大绝对差：

| 状态 | 截图 | 平均差 (0–255) | >15 像素占比 |
| --- | --- | ---: | ---: |
| 登录/离线 | `screens/states/offline.png` | 4.38 | 4.73% |
| 偏好设置 | `screens/states/settings.png` | 5.95 | 4.83% |
| 深色已连接 | `screens/states/dark-online.png` | 4.36 | 4.61% |

差异主要来自 GDI 与 GPUI/DirectWrite 的字体抗锯齿和字形宽度差异；边框、按钮、字段、标题、分隔线、开关轨道与参考图已逐像素对齐检查。

全部 11 个模拟状态截图位于 `screens/states/`：离线、首次使用、正在连接、已连接、等待网络、正在恢复、连接失败、偏好设置、深色离线、深色已连接、深色设置。交互证据截图位于 `screens/smoke/`，DPI 截图位于 `screens/dpi/`。

## 4. 功能与交互测试

### 4.1 Rust 测试

```text
cargo test
lib:       176 passed, 0 failed, 1 ignored
Setup:       2 passed, 0 failed, 1 ignored
uninstall:   2 passed, 0 failed, 1 ignored
doc-tests:   0

cargo test --features embedded-fonts --lib --bin drcom4scut-Setup --bin uninstall
lib:       177 passed, 0 failed, 1 ignored
Setup:       2 passed, 0 failed, 1 ignored
uninstall:   2 passed, 0 failed, 1 ignored
```

默认跳过的两个离屏快照渲染测试已显式运行并通过（Setup 约 14.2 s，uninstall 约 17.0 s），产物写入临时目录供人工检查；没有配置 golden baseline 时不做像素比对。启用 `embedded-fonts` 时多出的 1 项为内嵌字体加载测试。另包含原生 EDIT 在 96/120/144/192 DPI 下的选择、撤销、密码显示/隐藏与下划线绘制回归。

### 4.2 UI 冒烟测试（`scripts/ui-smoke.ps1`）

对最终 GNU release 预览运行，60 项断言全部通过，覆盖：

- 初始离线界面、恢复的学号与合成密码长度（密码值不入日志）；
- 默认 U+2022 掩码、显示/隐藏切换、显示后文本保留；
- 清空字段、输入法兼容的原生 EDIT 文本输入（WM_CHAR 驱动）、Tab 从学号到密码到眼睛按钮、Enter 激活眼睛；
- 不可用网卡选择后连接进入“等待网络”，可用网卡进入模拟“已连接”；
- 断开后保留草稿；原生网卡弹出菜单可打开并自动关闭且 UI 仍响应；
- 运行时浅色/深色切换；
- 设置页键盘导航、左右方向键切换开关、Esc 返回；
- 已打开窗口再次收到打开请求时仍只有一个主窗口；
- 关闭到托盘销毁主窗口但控制器和进程存活；重新打开生成全新的原生 EDIT，并恢复状态、草稿和掩码；
- 控制器关闭后进程干净退出。

### 4.3 DPI 与工作区（`scripts/ui-dpi.ps1`）

在同一进程内通过预览专用重排命令模拟运行时 DPI 变化，40 项断言全部通过：

| 模拟 DPI | 缩放 | 窗口物理尺寸 | 结果 |
| ---: | ---: | ---: | --- |
| 96 | 100% | 352 × 392 | 通过 |
| 120 | 125% | 440 × 490 | 通过 |
| 144 | 150% | 528 × 588 | 通过 |
| 168 | 175% | 616 × 686 | 通过 |
| 192 | 200% | 704 × 784 | 通过 |
| 216 | 225% | 792 × 882 | 通过 |
| 240 | 250% | 880 × 980 | 通过 |
| 264 | 275% | 968 × 1078 | 通过 |
| 288 | 300% | 1056 × 1176 | 通过 |

每次重排都验证字体/布局重建、两个原生 EDIT 仍存在且内容保留。另以 400 × 380 小工作区验证有效 DPI 从 144 降到 93，窗口缩为 341 × 380 并完整放入工作区。

## 5. 100 次窗口开关压力测试

`scripts/stress-cycle.ps1 -Cycles 100`，GNU release 预览，模拟开启“保留系统托盘”后逐次关闭/重开主窗口：

| 指标 | 结果 |
| --- | ---: |
| 完成周期 | 100 / 100，无失败 |
| 关闭到主窗口销毁 | 中位数 19.46 ms，P95 25.90 ms，最大 33.06 ms |
| 重开到首帧可响应 | 中位数 39.70 ms，P95 43.32 ms，最大 50.60 ms |
| 每次关闭后主窗口数 | 0 |
| 每次打开后主窗口数 | 1 |
| 关闭态 GDI 对象（第 1 / 第 100 次） | 12 / 12 |
| 关闭态 USER 对象 | 14 / 14 |
| 关闭态句柄 | 140 / 140 |

资源快照（每窗口同时只有一个）：见 `screens/perf/summary.txt` 与 `cycles.csv`。GDI、USER、句柄在 100 次后没有增长，说明窗口生命周期没有逐周期泄漏。

## 6. 运行占用

### 6.1 预览 harness（GNU release，模拟状态）

| 状态 | 工作集 | Private Bytes | Private Working Set | GDI | USER | 句柄 | 线程 | 空闲 CPU |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 静默控制器，无窗口 | 9.22 MiB | 1.52 MiB | 1.07 MiB | 0 | 3 | 114 | 4 | 3 秒内 0 ms |
| 浅色窗口打开 | 15.91 MiB | 3.72 MiB | 2.90 MiB | 43 | 18 | 141 | 4 | 3 秒内 0 ms |
| 关闭到托盘后 | 14.79 MiB | 2.53 MiB | 1.72 MiB | 12 | 14 | 140 | 4 | 3 秒内 0 ms |

说明：

- 静默启动时 GDI 对象为 0，符合“后台不加载绘制资源”；窗口打开后才有字体、DIB、SVG 缓存和 GDI+。
- 关闭后 GDI 从 43 降到 12，Private Bytes 下降约 1.19 MiB。剩余 12 个 GDI / 14 个 USER 是 Windows 进程级窗口管理器和 GDI+ 运行时在进程首次显示窗口后保留的缓存；隔离探针显示“显示并销毁一个普通顶层窗口”本身就会留下约 7 个 GDI、4 个 USER 对象，且 100 次循环中该基线不增长。
- 空闲 CPU 采样 3 秒为 0 ms（低于系统计时分辨率），与事件驱动绘制设计一致。
- 外部观察的按需打开（直到诊断查询可响应）在不同运行中约 67–95 ms；静默控制器窗口出现约 98–173 ms。这些数字包含 PowerShell 枚举/调度开销，不作为精确启动基准。
- `screens/perf/footprint.txt`、`footprint.csv` 保存原始值；`screens/perf/summary.txt`、`cycles.csv`、`snapshots.csv` 保存压力测试原始值。

### 6.2 旧进程只读参考（非受控）

本机在测试前已有用户运行的旧 GPUI 客户端进程（PID 43476，`release/drcom4scutGUI.exe`，启动于 11:27）。仅用进程 API 读取计数，未停止、未注入、未读取窗口内容：

| 指标（13:17 一次采样） | 旧 GPUI 进程 |
| --- | ---: |
| 工作集 | 46.94 MiB |
| Private Bytes | 26.77 MiB |
| Private Working Set | 1.74 MiB |
| GDI / USER | 68 / 30 |
| 句柄 / 线程 | 451 / 14 |
| 峰值工作集 | 94.46 MiB |

该进程可能处于真实在线状态且窗口/缓存状态未知，因此这不是同条件 A/B 基准，只作为数量级参考；新实现的受控数据以上表为准。

## 7. 发布产物

| 产物 | 新大小 | SHA-256 | 旧产物大小 |
| --- | ---: | --- | ---: |
| `release/drcom4scutGUI-0.3.10.exe` | 5,565,952 B (5.31 MiB) | `b412521c7f60f6e2db9f6ceeb2880b0af53ee22d29cabbde9360104035909835` | 24,095,232 B |
| `release/setup/drcom4scut-Setup-0.3.10.exe` | 38,648,832 B (36.86 MiB) | `7290a567220b5fe24638025705cb3c315cf4140423fb9368a997ab9d0b8044ff` | 57,176,064 B |
| `release/drcom4scut-Portable-0.3.10-win-x64.zip` | 2,704,664 B (2.58 MiB) | `20554ebfc297bf0c0af4496e7e2a8033388e3b9eaf76b9fbe34e811240a1adf4` | 18,007,859 B |
| 内嵌 uninstall.exe（Setup payload） | 14,902,272 B | `9b330ac195e27338ff5a5bbc4d630925808076c28ed0d0ed4ebdba65f047cdff` | — |

上述三个发布文件的校验清单也写入 `release/SHA256SUMS-native-0.3.10.txt`。

对比：GUI 体积减少约 76.9%，便携 ZIP 减少约 85.0%，Setup 减少约 32.4%。Setup/uninstaller 仍内嵌 Noto Sans SC 字体；主 GUI 使用系统字体，没有 12 MiB 字体 payload。GUI 中仅保留字体/OFL NOTICE 文本资源。

验证：

- GUI manifest 包含 `requireAdministrator` 和 `PerMonitorV2`；通用控件 v6。
- 主 GUI 不含 `NotoSansSC` 内部字体名，也没有 12 MiB 字体二进制 payload（字体名称仅出现在 OFL NOTICE 文本资源中）；Setup 保留嵌入字体及许可。
- Setup 二进制中可逐字节找到本次 `drcom4scutGUI-0.3.10.exe` payload（5,565,952 字节）和 uninstall payload，确认安装器没有嵌入旧客户端。
- 内嵌认证核心 `resources/drcom4scut.exe` SHA-256 仍为 `21b56c6684ee6bcbf37e41479eaf999ff8d82afc5cc9adb1d5b57e3c2cc39b73`。
- 发布脚本默认不覆盖 `release/drcom4scutGUI.exe`，因为本次测试时该文件正被用户旧客户端占用；新版本产物为带版本号的文件。

## 8. 复现

```powershell
cd drcom4scut-rs
cargo +nightly-2026-09-06-x86_64-pc-windows-gnu build --release --target x86_64-pc-windows-gnu --example ui_preview

powershell -NoProfile -File scripts/capture-states.ps1 `
  -Exe target\x86_64-pc-windows-gnu\release\examples\ui_preview.exe
powershell -NoProfile -File scripts/ui-smoke.ps1 `
  -Exe target\x86_64-pc-windows-gnu\release\examples\ui_preview.exe
powershell -NoProfile -File scripts/ui-dpi.ps1 `
  -Exe target\x86_64-pc-windows-gnu\release\examples\ui_preview.exe
powershell -NoProfile -File scripts/measure-footprint.ps1 `
  -Exe target\x86_64-pc-windows-gnu\release\examples\ui_preview.exe
powershell -NoProfile -File scripts/stress-cycle.ps1 -Cycles 100 `
  -Exe target\x86_64-pc-windows-gnu\release\examples\ui_preview.exe
```

完整构建和打包：

```powershell
cd drcom4scut-rs
powershell -NoProfile -File .\publish-setup.ps1
powershell -NoProfile -File .\publish-portable.ps1
```

脚本只启动并结束自己创建的预览进程；真实单实例、托盘、认证核心、驱动、启动任务均未被操作。

`cargo fmt --all -- --check` 在当前 nightly 下仍会试图重排未改动的 `src/coreproc.rs` 导入与一处断言；为保持认证核心源码零改动，没有格式化该文件。本次新增/修改的 UI Rust 文件已单独用 rustfmt 格式化。

## 9. 未执行 / 未验证事项

- **真实网络认证**：未执行。本轮只验证模拟状态机与 UI；没有把 EAP/网络/心跳模拟结果称为真实认证成功，也没有中断用户当前网络。
- **真实客户端进程**：未启动新 GUI 发布 EXE 做端到端测试，因为其启动会初始化真实设置/托盘/核心，并受单实例锁影响；用户正在运行的旧客户端保持运行。
- **真实托盘与 Explorer 重启恢复**：未实际触发；代码保留并由控制器维护逻辑覆盖，但模拟预览不注册真实托盘图标。
- **单实例唤起**：未用生产 EXE 做双开测试；`platform` 的互斥体/唤起事件单元测试通过。
- **安装/卸载**：只构建并运行单元测试，未实际安装、卸载、写入注册表或启动任务，避免改动本机环境。
- **物理 DPI/显示器变化与系统主题切换**：未修改真实显示设置；使用预览命令在进程内触发同一条重排/主题路径，真实 `WM_DPICHANGED` / `WM_SETTINGCHANGE` 的物理事件未实测。
- **原生 IME 组合输入**：未在自动化中完成真实输入法候选词组合；原生 EDIT、子类化与多 DPI 选择/撤销/密码掩码回归已通过。Ctrl+A 的按键状态依赖真实键盘队列；自动化窗口在后台运行时无法取得前台焦点，因此没有把伪造结果写入报告。
- **首帧无闪烁**：代码保留 DWM cloak、完整首帧合成后再显示；本轮没有用高速录屏逐帧验证。
- **GDI/USER 基线**：窗口关闭后仍有 Windows 进程级 GDI/USER 缓存（12/14），低于“无逐周期增长”的泄漏判定，但本报告没有把其完全归零。GDI+ 会话本身已在最后一个 UI 资源释放时关闭。
- **旧 GPUI 运行时对比**：旧进程只读参考不是受控基准，且旧进程仍由用户使用；未对旧进程做启动/关闭/网络测试。
- **安装包签名**：EXE 未代码签名。
