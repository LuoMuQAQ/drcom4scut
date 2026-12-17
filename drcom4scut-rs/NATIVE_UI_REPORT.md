# 原生 Win32 界面重构测试报告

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
5. 模拟 UI 冒烟测试 60 项断言、DPI/小工作区测试 40 项断言、100 次开关窗口压力测试全部通过；Rust 单元测试 176 项通过（另有 1 项显式忽略的离屏快照测试）。
6. 真实认证、真实托盘/自启、安装/卸载和真实显示器 DPI 切换未在本轮执行，详见第 9 节；本报告不把模拟状态描述为真实认证成功。

## 2. 架构与生命周期

- **隐藏控制器**：不可见顶层窗口持有单实例端点、设置、托盘、认证核心、健康监测、重连退避和日志轮询。静默启动不创建主窗口，也不创建字体/位图/DC/GDI+ 绘制对象。
- **按需主窗口**：独立的 `DrcomNativeMainWnd` 顶层窗口；首次打开或托盘唤起时创建，使用 DWM cloak 完成首帧后显示。关闭到托盘时 `DestroyWindow`，`WM_NCDESTROY` 释放 `RefCell<Ui>`、`Gfx`、字体、DIB、SVG 位图和 GDI+ 会话。
- **GDI+ 会话**：按引用计数管理，`Gfx` 在窗口存续期间持有一个会话；最后一个会话释放时调用 `GdiplusShutdown`，再次打开窗口时重新初始化。静默状态不加载 GDI+。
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
