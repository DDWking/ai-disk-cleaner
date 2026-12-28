# 启动小窗 (380×420) → 完整界面 (960×600) 展开丝滑度定位与修复报告

## 1. 录屏与测量方法
- 测试脚本：`D:\ssssswiztree\tauri-ui\verify\measure-expand-smoothness.mjs`（零 npm 依赖，Node 24 + Headless Chrome CDP + ffmpeg）
- 被测前端：`D:\ssssswiztree\tauri-ui\dist\`（启动透明小窗 380×420，模拟 MFT 扫描 `30% → 72% → complete` 触发 1.1s 展开 morph 并落稳 960×600 首页）
- 双通道实测（严格区分纯性能与录屏负载）：
  1. **Pass 1（零截屏开销纯遥测）**：真实 `requestAnimationFrame` 自由运行（测试机刷新率 165Hz，单帧 6.06ms），Tauri 窗口 IPC 经 CDP `Runtime.addBinding` 真实调用 `Emulation.setDeviceMetricsOverride` 改变视口尺寸，分别采集 **DPR=1.0**（100% 缩放）与 **DPR=1.5**（Windows 笔记本常见 150% 缩放）的 rAF 帧间隔、单帧 JS 耗时、`PerformanceObserver` longtask、canvas `width/height` 写入次数、`ResizeObserver` / `window.resize` 触发次数、所有 IPC 时刻与瞬态中心漂移。
  2. **Pass 2（单调时间戳视频录制 + Contact Strip）**：使用 CDP `Page.startScreencast`（`format: png, everyNthFrame: 1`）按真实单调时间戳录制并合成为 1080×700 桌面视口 MP4（通过 ffmpeg concat 保留真实帧停留时长），同时抽帧生成 Contact Strip。

## 2. 改前卡顿定位（哪几帧卡 + 根因）

### 2.1 卡在哪几帧
- **Pass 1B（DPR=1.5，零截屏开销，纯应用层实测）**：
  - 全部 6 个 `>20ms` 卡顿帧集中在窗口快速放大期（`open = 0.43 ~ 0.79`），且**每一帧都精确紧跟在 `canvas.width/height` 重建之后**：
    - `frame #60`（`open=0.43`, `vp=637×500`, `canvas=956×750`）：`dt = 24.2 ms`
    - `frame #69`（`open=0.53`, `vp=827×559`, `canvas=1241×839`）：`dt = 30.4 ms`
    - `frame #72`（`open=0.58`, `vp=860×569`, `canvas=1290×854`）：`dt = 30.4 ms`
    - `frame #75`（`open=0.64`, `vp=905×583`, `canvas=1358×875`）：**`dt = 36.4 ms`（超过 60Hz 两帧空洞阈值 34ms）**
    - `frame #81`（`open=0.74`, `vp=953×598`, `canvas=1430×897`）：`dt = 30.3 ms`
    - `frame #84`（`open=0.79`, `vp=958×599`, `canvas=1437×899`）：`dt = 30.2 ms`
  - 当 `frame #86` 视口到达 `960×600` 停止重建 canvas 后，30ms+ 卡顿立刻消失。
- **Pass 1A（DPR=1.0）**：
  - `frame #0`（进入 morph 首帧 `open=0`）：单帧 JS 耗时 `10.6 ms`（冷编译 `paintOverview` + 首次 `applyResize`）。
  - `frame #161`（morph → home 尾帧）：`dt` 从 `6.0 ms` 跳至 `11.9 ms / 12.2 ms`（尾部连发 7 次窗口收尾 IPC + 同步切表面样式）。
- **Pass 2 录屏视频（`smooth-expand-before.mp4`）**：
  - `#42`（`dt = 42.4 ms`, `open=0.12`）、`#43`（`dt = 48.5 ms`, `open=0.17`）、**`#44`（`dt = 127.3 ms`, `open=0.28`, `drift = (-36.5, -11.0) px`）**、`#46`（`dt = 54.6 ms`, `open=0.36`）出现 5 次 `>34ms` 停顿空洞；
  - 视觉上肉眼可见 `#44 / #50 / #59 / #64 / #68` 窗口左上角先左移再右扩，圆环反复向左上横跳 **`13.5~36.5 px`** 后再弹回中心。

### 2.2 根因确认（对应五大怀疑方向）
1. **【主因 ①】非原子双 IPC（`setPosition` + `setSize`）拆步**：每次缩放发两次独立 IPC（Win32 两次独立 `SetWindowPos`），导致 47 次（DPR=1.0）/ 28 次（DPR=1.5）位置与尺寸拆步，造成 **`17.5~36.5 px` 瞬态中心漂移**（肉眼斜向微抖）。
2. **【主因 ②】`morphResizeInFlight` + `await Promise.all` 串行节流且在 `.finally()` 跨帧抢跑**：165Hz 下 161 帧仅发出 46 步缩放（DPR=1.5 仅 28 步），窗口每步跳变 40~150px 呈阶梯感，且 `.finally()` 与 vsync 失步。
3. **【主因 ③】每步触发 `ResizeObserver` + `window.resize` → 重复重建 canvas + 3× 重绘 + 冗余 `isMaximized` IPC**：0.86s 内重建 `#stage` 画布 **86 次（DPR=1.0）/ 52 次（DPR=1.5）**（单次最高销毁/分配 1440×900 缓冲），同时每次 resize 触发 3 次 `renderNow()` 并额外发送 **47 次 `isMaximized` IPC**。
4. **【次因 ④】时钟与奇偶像素量化**：主循环用 `performance.now()` 初始化 `lastNow` 而非纯 rAF 时间戳、未做异常大 `dt` 保护；奇数逻辑宽度造成 `(work - w)/2` ±0.5px 抖动；morph 首帧未预热 `paintOverview`（首帧 JS 10.6ms）。
5. **【次因 ⑤】尾部收尾连发多次 IPC**：`finalizeHomeWindowMode` 在 `open=1.0` 瞬间连发 `setPosition` + `setSize` + `setMinSize` + `setResizable` + `setShadow` + `setBackgroundColor`（window+webview）+ `isMaximized`。

## 3. 修复方案
1. **Rust 侧原子窗口命令**（`src-tauri/src/lib.rs`、`Cargo.toml`、`build.rs`、`capabilities/default.json`）：
   - 新增 `set_window_bounds_centered(width, height, refresh_monitor)`：基于缓存显示器 `work_area` 计算居中物理矩形，通过最新优先合帧槽 `WindowMorphState` 在主线程执行**单次 Win32 `SetWindowPos`（同时设位置与尺寸，`SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER`）**，立即返回不阻塞前端 rAF。
   - 新增 `finalize_home_window(...)`：单次 IPC 原子取消残留中间帧、校准 960×600 居中并批量设置 `minSize(720×450)`、`resizable(true)`、`shadow(true)`、`backgroundColor(#f3f0e8)`。
   - 启动 `prepare_startup_splash_window` 同样复用原子 `apply_atomic_window_rect`。
2. **展开期画布与窗口尺寸解耦**（`js/stage.js`、`js/app.js`）：
   - `splash` 与 `morph` 期 `#stage` 画布物理缓冲固定为最终主窗尺寸（`960×600 * dpr`），通过 CSS `left: 50%; top: 50%; transform: translate(-50%, -50%)` 锁定视口正中心；展开全程与切入首页交接均 **0 次 canvas 重建**。
   - 展开期 `ResizeObserver` / `window.resize` 仅执行轻量 `stage.syncViewportMetrics()`（零 DOM 写、零重绘、零 `isMaximized` IPC）；进入 `home` 后恢复原有实时全视口重绘（拉伸无灰边不回归）。
   - 启动扫圈期在离屏 `layer` 一次性预热 `paintOverview/paintBrand/paintNav/paintSpirit`，消除 morph 首帧冷编译尖峰。
3. **rAF 统一单调时钟与 60Hz 稳态窗口步进**（`js/app.js`、`js/bridge.js`）：
   - 主循环 `tick(now)` 统一由 rAF 时间戳驱动并钳制极端异常单帧 `dt <= 0.05s`。
   - 窗口展开采用与 demo `S.grow` 同频的 `E.inOutSine(seg(open, 0, 0.82))`，偶数逻辑尺寸量化且单调不回退；rAF 同步最新优先非阻塞调度 + 15ms 最小窗口步进间隔（高刷屏稳态 ~60Hz 原生 `SetWindowPos` 防 DWM 交换链抖动，同时画布 rAF 保持满刷新率）。

## 4. 改前 vs 改后量化对照表

| 指标 | 改前（BEFORE） | 改后（AFTER） | 变化 |
| --- | ---: | ---: | --- |
| **DPR=1.0 纯遥测 rAF 间隔（avg / p95 / max）** | `6.99 / 12.1 / 12.3 ms` | `6.75 / 12.0 / 12.2 ms` | 紧贴 165Hz 刷新周期 |
| **DPR=1.0 纯遥测 >34ms 帧间隔空洞** | `0` | **`0`** | 达标 |
| **DPR=1.0 单帧 JS 耗时 max** | `10.6 ms` | **`4.2 ms`** | **-60.4%** |
| **DPR=1.0 `#stage` canvas 重建次数** | `86` | **`0`** | **100% 消除** |
| **DPR=1.0 `ResizeObserver` 累计耗时** | `32.8 ms` | **`0.0 ms`** | **完全消除** |
| **DPR=1.0 展开期 IPC 构成** | `setPos:46 + setSize:46 + isMax:47 + tail:4` (143) | `set_window_bounds_centered:47 + finalize:1 + isMax:1` (49) | **-65.7%** |
| **DPR=1.0 非原子 pos/size 拆步数** | `47` | **`0`** | **100% 消除** |
| **DPR=1.0 瞬态窗口中心漂移 (x, y)** | `(17.5, 5.5) px` | **`(0, 0) px`** | **<1px 达标** |
| **DPR=1.5 纯遥测 rAF 间隔（avg / p95 / p99 / max）** | `11.08 / 18.2 / 30.4 / 36.4 ms` | **`10.82 / 12.2 / 18.1 / 18.4 ms`** | **max -49.5%** |
| **DPR=1.5 纯遥测 >20ms / >34ms 空洞** | `6 / 1` | **`0 / 0`** | **>34ms 归零** |
| **DPR=1.5 `#stage` canvas 重建次数** | `52` | **`0`** | **100% 消除** |
| **DPR=1.5 瞬态窗口中心漂移 (x, y)** | `(35.5, 10.67) px` | **`(0, 0.33) px`** | **<1px 达标** |
| **Pass 2 录屏（含 PNG 编码负载）最大间隔 / >34ms** | `127.3 ms / 5`（rAF max `103.0 ms`） | `55.5 ms / 2`（rAF max `42.4 ms`） | **-56.4% / 中心零漂移** |
| **展开尺寸阶梯回退次数** | `0` | **`0`** | 严格单调 |
| **展开 morph 总时长** | `1109 ms` | **`1103 ms`** | 与 1.1s 设计一致 |

## 5. 证据产物路径
- 改前视频：`D:\ssssswiztree\tauri-ui\verify\smooth-expand-before.mp4`
- 改前抽帧图：`D:\ssssswiztree\tauri-ui\verify\smooth-expand-before-strip.png`
- 改前遥测 JSON：`D:\ssssswiztree\tauri-ui\verify\smooth-expand-before-metrics.json`
- 改后视频：`D:\ssssswiztree\tauri-ui\verify\smooth-expand-after.mp4`
- 改后抽帧图：`D:\ssssswiztree\tauri-ui\verify\smooth-expand-after-strip.png`
- 改后遥测 JSON：`D:\ssssswiztree\tauri-ui\verify\smooth-expand-after-metrics.json`
- 四修 + 新增丝滑度综合验收报告：`D:\ssssswiztree\tauri-ui\verify\four-fixes-verify-report.json`
