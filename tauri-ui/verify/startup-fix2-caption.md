# 启动字幕单调状态机、等待轻呼吸与警告遮罩修复 · 棒 2（P3-A / P3-B / P5-A）

基线：`HEAD 1c0886a` + 棒 1 未提交扫圈引擎（[startup-fix1-sweep-engine.md](startup-fix1-sweep-engine.md)），2026-12-29。在相同本地 Headless Chrome CDP、模拟 Tauri 事件与 60 Hz 手动时钟下，先保存棒 1 后 / 棒 2 前的 `measure-startup-coordination.mjs` 基线，落盘改动并执行 `npm run prepare:frontend` 后按原脚本复测。全过程严守红线：**未修改棒 1 `STARTUP_MOTION` 任一角速度引擎常量、未修改 morph 展开曲线、`js/demo/` 保持 0 字节 diff、未引入任何无分母 `%` 显示、全界面零「补建索引」禁词**。

---

## 1. 字幕单调状态机（`captionStage`）

### 1.1 状态定义与文案口径

在 `tauri-ui/js/flow.js` `createStartupState` 新增同轮单调阶段字段 `captionStage`，阶段序 `CAPTION_STAGE_RANK = { scanning: 0, preparing: 1, finishing: 2 }`，所有迁移统一通过 `advanceCaptionStage(s, nextStage)` 执行（仅当 `rank(next) > rank(cur)` 时推进，同一轮扫描内只进不退）。`getStartupView()` 严格按 `s.captionStage` 生成文案，彻底移除由瞬时 `s.phase === 'preparing'` 反推文案的旧逻辑。

| `captionStage` | 序位 | 常规启动（`!isAutoRebuild`）`line1` / `line2` | 自动补扫第 2 轮（`isAutoRebuild`）`line1` / `line2` |
| --- | :---: | --- | --- |
| `scanning` | `0` | 无分母：`正在扫描 C:` / `已访问 N 项`<br>MFT：`正在扫描 C: · MFT 索引` / `已读取 done / total 项` | `容量出来啦，目录还没理齐，我再理一遍` / (`已访问 N 项` 或 `已读取 done / total 项`) |
| `preparing` | `1` | `正在整理扫描证据` / `核对索引完成后进入首页` | `正在核对目录清单` / `核对完就进首页啦` |
| `finishing` | `2` | `扫描证据整理完成` / `即将进入首页` | `目录清单核对完成` / `即将进入首页` |

### 1.2 转移表

| 当前状态 | 触发条件 | 下一状态 | 说明 |
| --- | --- | --- | --- |
| *(新建启动)* | `startTauriIntro()` | `scanning` | 首轮启动初始化 |
| `scanning` | 收到 `scan-complete` 且证据 `pending`（或 `prepareCapacityCapCatchup`） | `preparing` | 快照/慢扫在容量完成首个 tick 即退出「正在扫描」，不再把冻结终值计数配「正在扫描」 |
| `scanning` | 收到 `scan-complete` 且同轮证据已 `ready`（或 `prepareReadyCatchup`） | `finishing` | 如快照秒回（S1a）与 MFT/目录同刻 ready（S2a/S2b/S3），跳过 `preparing` 单调直达 `finishing` |
| `scanning` | 收到 `scan-complete` 且同轮证据已 `failed`（如 `truncated`） | `preparing` | 失败直出 `morph` 前不滞留「正在扫描」 |
| `preparing` | 同轮证据变 `ready`（`scan-enhanced` 或只读回读），进入 `ready` 补满段 | `finishing` | `phase` 切回 `'sweep'` 补满至 360° 时文案单调前进至 `finishing`，绝不倒退回「正在扫描」 |
| `preparing` | 同轮证据 `failed`（`truncated`）或等待超时进入 `partial morph` | `preparing`（保持） | `S5b` 等未获 `ready` 的退出路径在 `morph+0.24s` 淡出期始终保持 `preparing` 口径 |
| `finishing` | 满圈进入 `morph` 至 `morph+0.24s` 字幕淡出完成 | `finishing`（保持） | `morph` 淡出期间不倒退、不显 `%` |
| 任意阶段 | `resetStartupForAutoRebuild(reason)` 开启第 2 轮新 `scanId` | `scanning`（新轮次） | 新一轮自动补扫独立重置为 `isAutoRebuild: true` 的 `scanning`，同轮内继续满足只进不退 |
| 任意阶段 | `stopped` / `error` 立即进入 `morph` | 保持当前状态 | 仅随 `morph` 0.24s 淡出，不发生反向回跳 |

---

## 2. 等待期轻呼吸光晕（`STARTUP_BREATH`）

在 `tauri-ui/js/flow.js` 定义命名常量 `STARTUP_BREATH` 并经 `getStartupView().waitBreath` 投影至 `tauri-ui/js/stage.js` 的 `paintStartupWaitBreath()`，复用首页 `preparing` 的品牌暖橙拨片余光与扫圈外沿尾迹语言；绘制置于 `paintLogoSplash` 之下，**不改 `js/demo/`、不改 `headDeg` / 弧长 / `%` / 中径黑环像素**。

| 常量名 | 值 | 含义 |
| --- | ---: | --- |
| `periodSec` | `1.8 s` | 缓慢呼吸周期（`~0.56 Hz`），波形 `0.5 - 0.5 * cos(2πt / T)` |
| `fadeInSec` | `0.25 s` | 进入等待区时的 `smoothstep` 柔和淡入时长，消除首帧硬亮 |
| `bladeMinAlpha` | `0.14` | 拨片外围暖橙光晕谷值 alpha |
| `bladeMaxAlpha` | `0.34` | 拨片外围暖橙光晕峰值 alpha（克制强度） |
| `arcMinAlpha` | `0.05` | 扫圈外沿尾迹谷值 alpha |
| `arcMaxAlpha` | `0.18` | 扫圈外沿尾迹峰值 alpha |
| `arcTrailDeg` | `38°` | 拨片后方已显露弧段外沿尾迹跨度 |
| `indeterminateArcMin` | `0.72` | 无分母扫描高占比停滞进入阈值（总进度 ≥ 72%） |
| `indeterminateBlendSpan` | `0.08` | 无分母高占比权重平滑淡入区间（72% → 80%） |

**启停规则**：
- 启用：仅当 `phase === 'preparing'`（证据 `pending`，90%→99% 缓爬，权重 `1`）或无分母扫描未终态且 `progress >= 0.72`（高占比停滞，权重平滑 `0→1`）。
- 立即停止：一旦 `evidenceGate === 'ready'`、`catchup?.ready`、`evidenceGate === 'failed'`、`phase === 'morph'` 或 `stopped`/`error`，`syncStartupBreathState` 立即清零 `breathStartAge = null`、`alpha = 0`、`arcAlpha = 0`，零尾帧残留。

---

## 3. 字幕白底胶囊平滑过渡（`STARTUP_CAPTION_PILL`）

在 `tauri-ui/js/stage.js` 为 `paintStartupCaption` 增加按 `startup.age` 增量驱动的平滑宽度解析器 `resolveStartupCaptionPillWidth`，命名常量如下：

| 常量名 | 值 | 含义 |
| --- | ---: | --- |
| `minWidth` / `maxWidth` / `padX` | `186` / `340` / `34 px` | 与原版一致的胶囊最小/最大宽与水平内边距 |
| `smoothTauSec` | `0.14 s` | 指数平滑时间常数（小幅切换柔和衰减收敛） |
| `maxSpeedPxPerSec` | `360 px/s` | 单帧速率上限：60 fps 下理论单帧变化严格 `≤ 6.00 px/frame` |
| `snapEpsPx` | `0.25 px` | 尾段吸附阈值，避免亚像素抖动 |

- **单帧变化量目标阈值**：**`≤ 8.0 px/frame`**（60 fps）。
- **边界保护**：同一 `age` 的重复 `renderNow()`（如 IPC 事件触发重绘）`dt = 0` 不跳步；自动补扫第 2 轮重置 `age` 时保留上一帧胶囊宽连续过渡；退出启动幕进入 `home` 时重置状态。

---

## 4. 警告透明遮罩规则（`STARTUP_CHROME_FADE`）

- 在 `tauri-ui/js/flow.js` 定义 `STARTUP_CHROME_FADE = { startOpen: 0.68, endOpen: 0.96 }`，与 `stage.js` 顶栏/导航/小圆环的 `chromeAlpha = E.outCubic(seg(open, 0.68, 0.96))` 严格同源。
- `applyOverridesBase` 对左上「统计不完整」警告行通道乘以该包络：`S.rescan.a = S.ovA * warnChromeAlpha`。
- 因为背景底色 `backdropAlpha = E.inOutCubic(seg(open, 0.04, 0.62))` 在 `open = 0.62` 时已收敛至 `1.0`，故在全部 `backdropAlpha < 0.68`（乃至整个 `open ≤ 0.68`）窗口内 `warnChromeAlpha === 0`、`S.rescan.a === 0`、`warnVisible === false`；自 `open = 0.68` 起在已不透明的陶瓷底面上随品牌/导航同窗淡入。

---

## 5. 改前改后量测对照（基线：棒 1 后 → 棒 2 后）

### 5.1 字幕单调性、快照冻结计数与警告遮罩（`measure-startup-coordination.mjs` 9 场景）

| 场景 | `preparing` 后倒退回「正在扫描」帧数 | `morph+0.24s` 仍显「正在扫描」帧数 | 快照「正在扫描」配冻结终值帧数 | `warnVisible` 透明窗泄露帧（`bgA < 0.68`） | 改后 `captionEvents` 轨迹 |
| --- | ---: | ---: | ---: | ---: | --- |
| **S1a 快照秒回** | `0 → 0` | `14 → 0` | **`97 → 0`** | `0 → 0` | `正在扫描 C:` → `0.07s 扫描证据整理完成` → `home` |
| **S1b 快照+证据延迟** | **`32 → 0`** | `14 → 0` | **`107 → 0`** | `0 → 0` | `正在扫描 C:` → `0.07s 正在整理扫描证据` → `2.57s 扫描证据整理完成` → `home` |
| **S1c 快照半途 ready** | `0 → 0` | `14 → 0` | **`97 → 0`** | `0 → 0` | `正在扫描 C:` → `0.07s 正在整理扫描证据` → `0.47s 扫描证据整理完成` → `home` |
| **S2a MFT 4 s** | `0 → 0` | `14 → 0` | — | `0 → 0` | `正在扫描 C:` → `0.12s MFT 索引` → `4.12s 扫描证据整理完成` → `home` |
| **S2b MFT 迟到首包** | `0 → 0` | `14 → 0` | — | `0 → 0` | `正在扫描 C:` → `0.57s MFT 索引` → `4.07s 扫描证据整理完成` → `home` |
| **S3 无分母目录** | `0 → 0` | `14 → 0` | — | `0 → 0` | `正在扫描 C:` → `4.02s 扫描证据整理完成` → `home`（全程 0 帧 `%`） |
| **S4 证据延迟 3 s** | **`32 → 0`** | `14 → 0` | — | `0 → 0` | `正在扫描 C:` → `0.12s MFT` → `2.07s 正在整理扫描证据` → `5.07s 扫描证据整理完成` → `home` |
| **S5a 自动补扫** | `0 → 0` | `0 → 0` | — | `0 → 0` | R1: `正在扫描`→`MFT`→`正在整理扫描证据`；R2: `我再理一遍`→`4.42s 目录清单核对完成`→`home` |
| **S5b 部分弧退出** | **`13 → 0`** | **`13 → 0`** | — | **`24 → 0`** | `正在扫描 C:` → `0.12s MFT` → `1.27s 正在整理扫描证据` → 保持至 `morph` 淡出 → `home` |

- **`S5b` `warn_toggle` 时刻迁移**：改前 `idx=124 (t=2.0667s, open=0, backdropA=0)` → 改后 `idx=168 (t=2.8000s, open=0.6818, backdropA=1)`。
- **`720×450` 小窗 `incomplete` `morph open=0`**：`warnVisible: true → false`（`backdropAlpha = 0`）。
- **无分母 `%` 与禁词**：`S3` 字幕含 `%` 帧数 `0`、徽章可见帧数 `0`；全部 9 场景含「补建索引」帧数 `0`；`runtimeErrors = []`。

### 5.2 等待期呼吸光晕方差 & 胶囊宽度平滑（60 fps 同场景实测）

| 场景 | 等待期类型 / 帧数 | 拨片呼吸 `alpha` `[min, max]` / 方差 | 弧尾迹 `arcAlpha` `[min, max]` / 方差 | `ready` 后及 `morph` 最大呼吸 alpha | 胶囊目标单帧跳宽 → 平滑后最大单帧变化 |
| --- | --- | --- | --- | ---: | ---: |
| **S1a** | 无等待（0 帧） | `0` / `0` | `0` / `0` | **`0`** | `0.00 → 0.00 px` |
| **S1b** | `preparing`（75 帧） | `[0, 0.3400]` / **`0.009987`** | `[0, 0.1800]` / **`0.003149`** | **`0`** | `0.00 → 0.00 px` |
| **S1c** | 无 `preparing` 停滞（0 帧） | `0` / `0` | `0` / `0` | **`0`** | `0.00 → 0.00 px` |
| **S2a** | 正常 MFT（0 帧） | `0` / `0` | `0` / `0` | **`0`** | `0.00 → 0.00 px` |
| **S2b** | MFT 迟到首包（0 帧） | `0` / `0` | `0` / `0` | **`0`** | `0.00 → 0.00 px` |
| **S3** | 无分母高占比停滞（119 帧） | `[0, 0.3400]` / **`0.009667`** | `[0, 0.1800]` / **`0.003127`** | **`0`** | `0.00 → 0.00 px` |
| **S4** | `preparing`（166 帧） | `[0, 0.3400]` / **`0.007163`** | `[0, 0.1800]` / **`0.002574`** | **`0`** | `0.00 → 0.00 px` |
| **S5a** | R1 `preparing`（58 帧） | `[0, 0.3400]` / **`0.011049`** | `[0, 0.1800]` / **`0.003423`** | **`0`** | **`91.00 → 6.00 px`**（达标 `≤ 8.0 px`） |
| **S5b** | `preparing`（34 帧） | `[0, 0.2742]` / **`0.007518`** | `[0, 0.1372]` / **`0.001863`** | **`0`** | `0.00 → 0.00 px` |

> 注：S1a/S1b/S1c/S2a/S2b/S3/S4/S5b 中当前文案测量宽均落在 `minWidth=186 px` 内，最大跳宽发生在 S5a 自动补扫长文案（`186 px ↔ 277 px`，原版单帧硬跳 `±91.00 px`，共 2 次），平滑后压降至 **`6.00 px/frame`**（降幅 **93.4%**，严格低于 `8.0 px/frame` 目标阈值）。

### 5.3 红线零漂移核对（对照棒 1 后基线 JSON）

逐帧比对 9 个场景全部帧的 `headDeg`、`arc`、`actualOmega`、`rOut` 与 `velocityBreakpointCount`：
- 全部 9 场景：`maxHeadDiff = 0`、`maxArcDiff = 0`、`maxOmegaDiff = 0`、`maxROutDiff = 0`、`velocityBreakpointCount` 逐场景完全一致。
- `git diff -- tauri-ui/js/demo`：空（0 字节改动）。
- `dist/js/{flow,stage,app}.js` 与 `js/{flow,stage,app}.js` 逐字节一致。

---

## 6. 串行验收实跑记录

全部命令在 `tauri-ui/` 目录下严格串行执行：

| 命令 | 结果 | 关键指标 / 备注 |
| --- | --- | --- |
| `npm run check:js` | 通过（exit 0） | 全部 11 个前端模块语法检查通过 |
| `npm run prepare:frontend` | 通过（exit 0） | `dist/` 已同步，与源文件逐字节一致 |
| `node verify/measure-startup-coordination.mjs` | 通过（exit 0） | 9 场景 + Demo 金标 + 720×450 审计通过，`runtimeErrors = []` |
| `node verify/verify-startup-sync.mjs` | 通过（exit 0） | 快/中/无总量三档偏差恒 0；无分母字幕与徽章全程 0 帧 `%`；MFT 跟随差 `3.77% < 6%`（注：首跑曾触发脚本 `bootSplash()` 壁钟 rAF 抖动导致 `age0=10ms` 撞上棒 1 尾帧 `stalls=1`，复跑通过，列为范围外发现） |
| `node verify/verify-evidence-gate.mjs` | 通过（exit 0） | 全部 7 场景通过（含 ① `preparing` 字幕 `正在整理扫描证据` 断言） |
| `node verify/verify-evidence-tail.mjs` | 通过（exit 0） | 全部 7 场景通过（含无分母零假 `%`、自动补扫文案无「补建索引」） |
| `node verify/verify-ai-real.mjs` | 通过（exit 0） | 真实端 AI 分析全链路与锁环检查通过 |
| `node verify/verify-drive-switch.mjs` | 通过（exit 0） | 切盘飞行、双门槛、缓存命中、宽屏拉伸全部通过 |
| `node verify/verify-drive-scan-demo.mjs` | 通过（exit 0） | 原型全流程 6 场景通过 |
| `npm run check:js`（终验） | 通过（exit 0） | 最终语法复核通过 |
