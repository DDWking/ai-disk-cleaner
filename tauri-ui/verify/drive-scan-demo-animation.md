# 切盘扫描新盘符（含同轮证据就绪门槛）Demo 动画原型设计与验收报告

> 日期：2026-12-28 · 分支：`feat/tauri-frontend`（仅改 `tauri-ui/js/demo/` 与新增 `tauri-ui/verify/` 验收脚本/证据/报告，未改真实应用与 Rust 后端，未写入外部金标目录）。

## 1. 原型基线与金标工程溯源

- **MH Studio 金标工程源**：`minimax-astra-fusion`（只读参照，未写入外部实验室目录）
  - 启动曲线与基础参数源：`document.json`（`initialHold=0.16`、`sweepDuration=2.0`、`sweepGamma=0.74`、`logoScale=1.25`）
  - 源码镜像对应关系（仓库内 `tauri-ui/js/demo/` 为其镜像并承载左置顶栏与悬浮微交互扩展）：
    - `src/data.js`、`src/kit.js`、`src/logoSplash.js`、`src/ring.js`、`src/aiBubble.js`、`src/state.js` → `tauri-ui/js/demo/` 同名模块（逐字节同源基线）
    - `src/layout.js`、`src/ui.js` → `tauri-ui/js/demo/layout.js`、`ui.js`（已含 `TOPBAR_LEFT_PIP` 左置盘芯片与 hover 扩展）
    - `src/scene.js` → `tauri-ui/js/demo/scene.js`
- **原型实现与零回归隔离**：
  - 新增 [`tauri-ui/js/demo/driveScanDemo.js`](../js/demo/driveScanDemo.js) 承载「单盘启动 + 切盘扫描新盘 + 同轮证据就绪落定门槛 + 证据失败/停止/切回/打断」完整可交互与可脚本驱动原型；
  - [`tauri-ui/js/demo/scene.js`](../js/demo/scene.js) 默认保持 `mode = 'classic'` 不变，传 `mode: 'driveScan'` 时挂载新原型；
  - [`tauri-ui/js/demo/ui.js`](../js/demo/ui.js) 仅增加 4 处按可选字段（`S.swapDirection`、`S.centerDSegs`、`S.scanBandD`/`S.scanTrailD`、`S.pipLabels`）触发的保护分支，未传时与原版逐像素一致（`verify-browser.mjs` 五时刻 `[1.2, 3.51, 5.6, 8.9, 25.91]` 逐像素 `diffPixels = 0`）。

## 2. 状态机规格（容量完成与证据就绪独立双门槛）

### 2.1 状态流转图

```mermaid
stateDiagram-v2
    [*] --> startup_splash: 启动仅扫系统盘 C: (scanId=1)
    startup_splash --> startup_preparing_evidence: C: capacityComplete(scanId=1) 达 100%
    startup_preparing_evidence --> startup_wake: 同轮 evidenceReady(C, scanId=1)
    startup_preparing_evidence --> evidence_failed: 同轮 evidenceFailed(C, scanId=1)
    startup_wake --> idle: wake 1.0s 完成 (C: complete & cached)

    idle --> switching: 点击左上盘芯片 (目标盘 T)
    switching --> switching: 飞行中反点芯片 (零跳变反向接续, 递增 scanId)
    switching --> idle: 落位且目标盘 hasCachedComplete && evidenceReady (缓存命中, 不重扫)
    switching --> scanning: 落位且目标盘未扫完 (分配新 scanId)

    scanning --> scanning: 点左上芯片无效（规则 C 锁切盘，无飞行/无 scanId 变化）
    scanning --> stopped: 点击底部「停止」（逃生口，废止 scanId 并解锁切盘）
    scanning --> preparing_evidence: capacityComplete(T, activeScanId) 达 100%

    preparing_evidence --> preparing_evidence: 点左上芯片无效（规则 C 锁切盘，无状态变化）
    preparing_evidence --> settling: 同轮 capacityComplete && evidenceReady && scanId一致
    preparing_evidence --> evidence_failed: 同轮 evidenceFailed(T, activeScanId)（解锁切盘）
    preparing_evidence --> stopped: 点击底部「停止」（逃生口，废止 scanId 并解锁切盘）

    settling --> idle: 0.38s 扇区变形 + 数字滚动完成 (T: complete & cached)
    settling --> switching: 允许切盘（扫描已完成，保留 T 完整缓存并飞向另一盘）

    stopped --> scanning: 点击停靠气泡「重新扫描」(新 scanId)
    stopped --> switching: 点击左上芯片切回另一盘

    evidence_failed --> scanning: 点击停靠气泡「补建索引」或「重新扫描」(新 scanId)
    evidence_failed --> switching: 点击左上芯片切回另一盘
```

### 2.2 独立前置条件（严禁仅凭容量完成落定）

每块盘槽（`slots.C` / `slots.D`）独立维护以下字段：

| 前置条件字段 | 含义 | 是否足以落定完整态 |
|---|---|---|
| `capacityComplete` + `capacityScanId` | 本轮空间容量统计已完成（进度弧达到 100%） | **否**（单独满足时只能停在 `startup_preparing_evidence` / `preparing_evidence`） |
| `evidenceReady` + `evidenceScanId` | 本轮可供 AI 分析使用的目录证据/索引已整理就绪 | **否**（若早到需等容量完成；且必须同轮） |
| **落定门槛（AND）** | `capacityComplete && evidenceReady && capacityScanId === evidenceScanId && evidenceScanId === activeScanId && driveKey === activeDrive` | **是**（启动段解锁 `startup_wake`；切盘段解锁 `0.38s` `settling`） |

### 2.3 切盘权限规则（规则 C：扫描/整理完成前锁切盘）

- **禁止切盘状态**：`startup_splash`、`startup_preparing_evidence`、`startup_wake`、`scanning`、`preparing_evidence`。
  - 在 `scanning` 与 `preparing_evidence` 期间，左上盘芯片呈柔和降显不可点态（`pipA = 0.58`，无 hover 环、无点击涟漪、无拒绝抖动动效）；点击芯片一律返回 `false`，保证 `phase`、`activeScanId`、`visited`、`switchCount` 零变化。
  - **逃生口**：底部固定「停止」按钮在 `scanning` 与 `preparing_evidence` 全程可用；点击「停止」立即废止当轮 `scanId` 进入 `stopped` 并解锁左上盘芯片切盘。
- **允许切盘状态**：`idle`、`settling`（扫描与证据已完成，仅处于 0.38s 变形期，中途切盘保留该盘已完成缓存）、`stopped`、`evidence_failed`、`switching`（飞行中反向切回保持零跳变接续）。

### 2.4 各状态进入/退出条件

| 状态名 | 进入条件 | 状态内视觉与交互 | 退出条件 |
|---|---|---|---|
| `startup_splash` | 启动初始化（仅开系统盘 `C:`，`D:` 保持 `unscanned`） | 复用 `paintLogoSplash` + `paintSplashCaption`；弧与 `%` 严格同源 `headDeg`；禁止切盘 | `startupClock >= t0 (2.16s)` 标记 `C.capacityComplete = true` → `startup_preparing_evidence` |
| `startup_preparing_evidence` | 启动容量达到 100%，但同轮 `C.evidenceReady` 尚未为真 | Logo 弧线与中心停在 `100%` 不超、不编新百分比；下方字幕切换为「正在整理扫描证据」；禁止切盘 | 收到同轮 `evidence_ready(C, scanId)` → `startup_wake`；收到同轮 `evidence_failed(C, scanId)` → `evidence_failed`；错轮 `scanId` 丢弃 |
| `startup_wake` | 启动同轮容量 + 证据双就绪 | 复用 `computeState` `TL.wake (1.0s)` 舒展为 C: 5 类完整环，左上芯片显示 `切换到 D: 数据盘 / 未扫描 · 点击扫描`；禁止切盘 | `wakeElapsed >= 1.0s` → `idle`（`C:` 写入完整缓存并解锁切盘） |
| `idle` | 当前盘处于 `complete && hasCachedComplete && evidenceReady` | 展示完整 5 类环、外圈放射标签、环心「当前盘」、左上芯片「切换到另一盘」（可点）、停靠完成气泡（含「重新扫描」）；底部无停止条 | 点左上盘芯片 → `switching`；点停靠气泡「重新扫描」 → `scanning` |
| `switching` | 在 `idle` / `settling` / `stopped` / `evidence_failed` / `switching` 点左上盘芯片 | 复用 `mixPose` 0.72s 双环 3D 轨道交换（`yaw ±34°`、`bulge 0.16`、`inOutCubic`）；未扫描目标盘飞入时为中性浅灰单环，不预演假五类 | `flightElapsed >= flightDuration`：目标盘已缓存且 `evidenceReady` → `idle`（不重扫）；否则 → `scanning`。飞行中反点芯片 → 零跳变原地反向 `switching` |
| `scanning` | 切盘落位到未扫完盘，或点「重新扫描 / 补建索引」 | 环心明示当前盘 + 扫描中 + 实时已访问项数；进度弧沿 `SEAM` 推进，橙色拨片领跑带余光；右上固定进度气泡（无按钮）；**左上芯片锁定不可点（`pipA=0.58`，点芯片无任何变化）**；底部固定「扫描中 · 停止」胶囊为逃生口 | 容量扫完 → `preparing_evidence`；点底部「停止」→ `stopped`（解锁切盘）；点左上芯片 → 阻断自环（无变化） |
| `preparing_evidence` | 切盘新盘容量达 100%，同轮 `evidenceReady` 尚未到达 | 弧线封口停在 `100% (360°)` 不超、不编新百分比、不展开外标签也不进入完整态；环心与右上气泡显示「正在整理扫描证据」；**左上芯片继续锁定不可点**；底部「整理中 · 停止」仍可中止 | 同轮 `evidence_ready` → `settling`；同轮 `evidence_failed` → `evidence_failed`（解锁切盘）；点底部「停止」→ `stopped`（解锁切盘）；点左上芯片 → 阻断自环（无变化）；错轮 `scanId` 丢弃 |
| `settling` | 同轮 `capacityComplete && evidenceReady` 双门槛同时满足 | 底部停止条与运行气泡立即收起；`0.38s` 内弧段平滑变形至最终 5 类比例（`E.inOutCubic`）、环心总量平滑滚动至终值（`E.outCubic`）、外圈标签淡入、拨片滑回 `BLADE_REST (319°)`；**左上芯片已恢复可点** | `settleElapsed >= 0.38s` → `idle`（写入该盘完整缓存）；中途点芯片 → 保留该盘完整缓存并进入 `switching` |
| `stopped` | 在 `scanning` 或 `preparing_evidence` 点击底部「停止」 | 底部停止条立即收起；拨片 `0.55s` 滑回 `BLADE_REST`；不采用半截结果（凹槽空环）；环心显示「扫描已停止 / -- / 当前盘 · 未扫完 / 已访问 N 项」；停靠气泡出现「重新扫描」；**左上芯片恢复可点** | 点「重新扫描」→ `scanning`（新 `scanId`）；点左上芯片 → `switching` |
| `evidence_failed` | 在 `startup_preparing_evidence` 或 `preparing_evidence` 收到同轮 `evidence_failed` | **绝不进入完整态、不写入缓存、不假装就绪**；底部停止条收起；拨片 `0.55s` 回停靠位；凹槽空环；环心显示「扫描证据未就绪 / -- / 索引未生成 / 需重新扫描或补建索引」；停靠琥珀告警气泡给出「补建索引」与「重新扫描」两个出口；**左上芯片恢复可点** | 点「补建索引」或「重新扫描」→ `scanning`（新 `scanId`）；点左上芯片 → `switching` |

## 3. 各段时长与同源参数

| 动画段 | 时长 / 曲线 | 参数来源（与 Demo 原版对齐） |
|---|---|---|
| 启动扫圈 (`startup_splash`) | `initialHold = 0.16s` + `sweepDuration = 2.0s` (`t0 = 2.16s`, `γ = 0.74`) | `logoSplash.js` / `minimax-astra-fusion/document.json` |
| 启动整理证据停留 (`startup_preparing_evidence`) | `0.48s`（Demo 演示压缩值，支持外部 `manual` 事件解锁） | 新增（满足「100% 停在正在整理扫描证据」停留可见） |
| 启动展开 (`startup_wake`) | `1.00s`（`TL.wake = [0, 1.0]`） | `data.js` / `state.js` |
| 切盘双环交换飞行 (`switching`) | `0.72s`（`TL.swap = 0.72`，`E.inOutCubic`，`bulge = 0.16`，`yaw = ±34°`，`f = 1500`，`PIP.s = 0.065`）；飞行中反点按剩余距离比例 `0.72 × (0.45 + 0.55 × distRatio)` | `data.js` / `ring.js` / `layout.js` / `driveSwitch.js` |
| 切盘外标签淡出 / 淡入 | 淡出 `0..0.18s`，淡入 `0.62..0.97s`（`E.outCubic`） | `state.js:1297-1298` |
| 左上芯片文案交叉淡入 | `heroMix` 在 `0.35..0.65` 区间线性过渡 | `ui.js:1949` |
| 点击涟漪 | `0.50s`（`E.outCubic`） | `state.js:812` |
| 新盘扫描可见推进 (`scanning`) | `2.10s`（Demo 压缩时长，确保中段扫描态可清晰观察与截帧） | 新增（顺序不可跳：飞行 → 扫描 → 整理证据 → 落定） |
| 切盘整理证据停留 (`preparing_evidence`) | `0.60s`（Demo 压缩时长，支持外部 `manual` 事件解锁） | 新增（100% 满弧停留，等待同轮 `evidenceReady`） |
| 扫完扇区变形 + 数字滚动 (`settling`) | `0.38s`（弧段 `E.inOutCubic`，数字与外标签 `E.outCubic`） | `state.js:1237` (`mSwap`) / `driveSwitch.js:42` |
| 停止 / 证据失败拨片回泊位 | `0.55s`（`E.inOutCubic` 回 `BLADE_REST = 319°`） | 沿用 `state.js` `rescanBladeAt` 回停靠位语言 |

## 4. 环心、左上芯片、气泡与底部栏文案口径

> 核心原则：**左上芯片只表达「可切换目的地（切换到 X:）」与该盘缓存态**，**环心只表达「当前正在查看/扫描的盘（当前 Y:）」**，彻底消除原截图左上 `C:` 与环心 `D:` 看似矛盾的误读。

| 场景 / 状态 | 环心 (`A / B+U / C / D`) | 左上盘芯片（Title / Sub） | 气泡（位置与内容） | 底部固定胶囊 |
|---|---|---|---|---|
| 启动扫圈中（C:） | Logo 内心 `0%..99%`（与弧同源） | 未出场 | 无（Logo 下方字幕：`正在扫描 C: · MFT 索引` / `已读取 N 个文件`） | 无 |
| 启动 100% 整理证据 | Logo 内心停在 `100%` 不超 | 未出场 | 无（Logo 下方字幕：`正在整理扫描证据` / `C: 系统盘 · 容量已统计完成，正在生成目录索引`） | 无 |
| C: 稳态首页（D: 未扫） | `当前磁盘` / `762 GB` / `当前 C: 系统盘 · 5 类` | `切换到 D: 数据盘` / `未扫描 · 点击扫描` | 停靠完成气泡：`扫完啦 · 当前 C: 系统盘 · 762 GB` / `已访问 2,841,206 项 · 证据已就绪` + `[重新扫描]` | 无 |
| 切盘飞行 C → D | 出场 C 保留 `762 GB`；进场 D 预览 `正在切换` / `D:` / `当前 D: 数据盘 · 准备扫描` | 0.35..0.65 交叉淡入至 `切换到 C: 系统盘` / `已扫完 · 762 GB` | 飞行中隐藏 | 无 |
| D: 新盘扫描中（无分母） | `新盘扫描中` / `834.2 GB`（实时累计） / `当前 D: 数据盘 · 扫描中` / `已访问 1,209,141 项` | `切换到 C: 系统盘` / `已扫完 · 762 GB`（**不可点态**，`pipA=0.58`，无 hover/涟漪） | 右上固定 `(900,176)` 无按钮：`正在扫描 D: · <当前类目>` / `已访问 N 项 · 扫完更新总量` | `扫描中` + `[停止]`（逃生口） |
| D: 100% 整理扫描证据 | `正在整理扫描证据` / `1124 GB`（MFT 口径为 `100%`） / `当前 D: 数据盘 · 等待索引就绪` / `已访问 1,964,800 项` | `切换到 C: 系统盘` / `已扫完 · 762 GB`（**不可点态**，`pipA=0.58`） | 右上固定 `(900,176)` 无按钮：`正在整理扫描证据` / `D: 容量已就绪 · 准备分析索引` | `整理中` + `[停止]`（逃生口） |
| D: 0.38s 落定完整态 | `当前磁盘` / `1124 GB` / `当前 D: 数据盘 · 5 类` | `切换到 C: 系统盘` / `已扫完 · 762 GB` | 停靠完成气泡：`扫完啦 · 当前 D: 数据盘 · 1124 GB` / `已访问 1,964,800 项 · 证据已就绪` + `[重新扫描]` | 无 |
| 切回已扫系统盘 C: | `当前磁盘` / `762 GB` / `当前 C: 系统盘 · 5 类` | `切换到 D: 数据盘` / `已扫完 · 1124 GB` | 停靠完成气泡（C: 缓存态） | 无 |
| D: 扫描中点击「停止」 | `扫描已停止` / `--` / `当前 D: 数据盘 · 未扫完` / `已访问 N 项` | `切换到 C: 系统盘` / `已扫完 · 762 GB` | 停靠气泡：`我先停啦，D: 还没扫完不算数` + `[重新扫描]` | 立即收起 |
| D: 证据失败 (`evidence_failed`) | `扫描证据未就绪` / `--` / `当前 D: 数据盘 · 索引未生成` / `需重新扫描或补建索引` | `切换到 C: 系统盘` / `已扫完 · 762 GB` | 停靠告警气泡（`warn`）：`索引没整理好，这份先不算数` / `需重新扫描或补建索引后再分析` + `[补建索引]` `[重新扫描]` | 立即收起 |

## 5. 弧 / 百分比 / 已访问数三者口径

1. **有真实分母阶段（启动 Logo 段 & `scanMode='mft'`）**：
   - 进度弧前缘角度 `headDeg`（启动段 `revealFrontDeg`，切盘 MFT 段 `fillDeg`）与中心百分比严格同源；
   - 扫描未满前 `percent = Math.min(99, Math.floor(progress * 100))`；容量达到 100% 后停在 `100%` 且弧线封口在 `360°`，**绝不超 100%、绝不编造第二套“整理百分比”**；
   - 同步在字幕/环心附行展示已访问项数，便于用户感知仍在推进。
2. **无分母阶段（切盘默认目录扫描 `scanMode='directory'`）**：
   - **全程不编造任何百分比**（环心、气泡、芯片均不出现 `%`）；
   - 进度弧按已访问项数驱动平滑沿 `SEAM` 推进至 `336°`（保留明显凹槽空槽，提示尚未扫描完），环心大字报实时累计已扫描容量（GB），附行实时递增 `已访问 N 项`；
   - 容量完成后弧线封口至 `360° (100%)` 进入 `preparing_evidence` 等待同轮 `evidenceReady`；只有同轮证据就绪后才走 `0.38s` 扇区变形与数字滚动落定最终五类。

## 6. 停止、切回与打断行为（含规则 C）

- **新盘扫描中 / 整理中锁定切盘（规则 C）**：在 `scanning` 与 `preparing_evidence` 状态下，点击左上盘芯片一律无效（无飞行、无 `scanId` 变化、无 `visited` 或阶段跳变，也不造醒目拒绝动效）。
- **底部「停止」按钮作为逃生口**：在 `scanning` 或 `preparing_evidence` 点底部「停止」→ 立即递增 `activeScanId` 废止当轮 → 底部停止胶囊立即收起 → 拨片 `0.55s` 回停靠位 → 丢弃半截扇区（回退凹槽空环）→ 停靠气泡出现「重新扫描」且**左上盘芯片恢复可点**。
  - 停下后点击同一左上盘芯片即可飞回已扫系统盘 C:，且旧盘 `scanId` 迟到的 `progress` / `evidence_ready` 事件仍全部被拦截（实测 `staleEventsDropped = 2`，C: 画面与数据零污染）。
- **切回已扫完的系统盘 C:**：命中缓存（`status === 'complete' && hasCachedComplete && evidenceReady`），**不重扫、不重演扫描动画、不弹出底部停止条**，只走 `0.72s` 双环飞行 + 标签淡入落定完整态。
- **飞行中反点芯片 & `settling` 期间切盘**：
  - 飞行中反点芯片：从实时视觉 `pose / det` 无跳变反向接续（实测跳变 `0.000 px`），未落地的新盘保持 `unscanned`，不触发多余扫描。
  - `settling` 期间（扫描与证据均已完成，仅在 0.38s 变形中）：允许中途切盘并保留该盘已完成缓存，避免重复扫盘。

## 7. 默认假设清单与取舍说明

1. **切回已扫完盘默认命中缓存不重扫**：原 Demo `state.js` 是静态脚本（C/D 均为常量预置），没有“未扫/已扫”差异；新原型按单盘首扫 + 按需切盘扫新盘模型，默认已扫完且证据就绪的盘在切回时直接走飞行 + 落定，避免重复扫盘。手动刷新统一通过停靠气泡「重新扫描」触发。
2. **未扫描盘在芯片与起飞期使用中性浅灰单环**：原真实端 `driveSwitch.js` 在无缓存时用 `OV_D` 静态 5 色预览弧进场，容易误导用户以为新盘已有完整分类数据。原型改为中性浅灰单环，落位后才长出实时扫描扇区，证据就绪后才变形落定为最终五类。
3. **无分母扫描弧在容量完成前封顶 `336°`**：留出约 `24°` 凹槽余量，直到容量完成才封口至 `360°` 进入 `preparing_evidence`，避免用户把无分母估算误认为已完成。
4. **`evidence_failed` 不保留半截容量进首页完整态**：按「所有准备必须在动画阶段内做完、证据失败绝不假装就绪」决定，原型直接回落凹槽空环 + 琥珀告警气泡（「补建索引」/「重新扫描」）。

## 8. 离线验收结果与证据图

### 8.1 新增原型验收脚本：`verify-drive-scan-demo.mjs`（全绿通过）

执行：`node tauri-ui/verify/verify-drive-scan-demo.mjs`（headless Chrome 1280×800，零异常、零 `console.error`），报告落盘于 [`demo-drivescan-verify-report.json`](./demo-drivescan-verify-report.json)：

- **场景 1（启动仅扫 C: + 100% 停在整理证据 + 同轮 `evidenceReady` 解锁）**：PASS（`C` 扫描 1 次、`D` 扫描 0 次；错轮 `scanId=999` 被拒；同轮就绪后落定 `762 GB`）
- **场景 2（C→D 飞行 → 扫描中 → 100% 整理证据 → 同轮 `evidenceReady` → 0.38s 变形落定）**：PASS（50% peak `yaw = -34° / +34°`；扫描中段 `visited = 1,209,141` 无假 `%`；`preparing_evidence` 拦截错轮 `scanId`；0.38s 中段滚数 `1110.6 GB` → 落定 `1124 GB`）
- **场景 3（切回已扫系统盘 C: 命中缓存）**：PASS（`C` 扫描次数 `1 → 1` 不重扫，`cacheHitSwitchCount = 1`）
- **场景 4（扫描中点停止 → 收起底条 + 停靠「重新扫描」→ 恢复）**：PASS
- **场景 5（同轮 `evidenceFailed` 出口 + 点「补建索引」恢复）**：PASS（绝不进完整态，点击恢复后落定 `1124 GB`）
- **场景 6（规则 C 扫描/整理锁切盘 + 停止逃生口切回零污染 + 飞行反点 / `settling` 切盘）**：PASS（`scanning` 与 `preparing_evidence` 点芯片各被拦截且 `phase / activeScanId / visited / switchCount` 零变化，`blockedSwitchWhileScanningCount = 2`；点「停止」后同一芯片正常飞回 C:，注入 2 条旧 `scanId` 迟到事件全部丢弃 `staleEventsDropped = 2`；飞行中反点 `midFlightReverseJumpPx = 0`；`settling` 中途切盘保留 D: 完整缓存）

**关键帧证据图（`tauri-ui/verify/`）**：

- 8 格全流程联系表：[`demo-drivescan-contact-strip.png`](./demo-drivescan-contact-strip.png)
- 启动 100% 停在「正在整理扫描证据」：[`demo-drivescan-00-startup-evidence.png`](./demo-drivescan-00-startup-evidence.png)
- C→D 双环交换飞行中：[`demo-drivescan-01-flight.png`](./demo-drivescan-01-flight.png)
- D: 落位扫描中（中段）：[`demo-drivescan-02-scanning-mid.png`](./demo-drivescan-02-scanning-mid.png)
- D: 容量 100% 停在「正在整理扫描证据」：[`demo-drivescan-03-preparing-evidence.png`](./demo-drivescan-03-preparing-evidence.png)
- D: 0.38s 扇区变形落定完整态：[`demo-drivescan-04-settled-d.png`](./demo-drivescan-04-settled-d.png)
- D→C 切回已扫完系统盘落定（缓存）：[`demo-drivescan-05-return-cached-c.png`](./demo-drivescan-05-return-cached-c.png)
- D: 扫描中点击底部停止 → 停靠重扫气泡：[`demo-drivescan-06-stopped-d.png`](./demo-drivescan-06-stopped-d.png)
- D: `evidenceFailed` 终态回落补建索引/重扫：[`demo-drivescan-07-evidence-failed.png`](./demo-drivescan-07-evidence-failed.png)

### 8.2 既有脚本回归与存量失败基线核验

- **`verify-browser.mjs`**：
  - 改动前基线与改动后结果完全一致：与金标 `minimax-astra-fusion/src/scene.js` 在 5 个时刻 `[1.2, 3.51, 5.6, 8.9, 25.91]` 逐像素 `diffPixels = 0, maxDelta = 0`（PASS）；
  - **存量失败**：第 294 行 `ASSERT FAILED: keyLen should be 4 got 0`（改动前基线即失败，原因是配置栏已改为原生 HTML `<input>` 覆盖层而非 canvas `keydown` 模拟，与本次 `js/demo/` 改动无关）。
- **`verify-startup-demo-match.mjs`**：
  - **存量失败**：改动前基线即在第 472 行失败（`tick 25% logo/outside-caption pixels must be identical to demo`，当前工作树透明启动窗无陶瓷底色与金标带底色帧对比产生像素差，与本次 `js/demo/` 改动无关）。
- **`ai-issues-fix-proposal.md` 内嵌离线脚本**：改动后实跑全绿（`AFTER contract OK`）。

## 9. 后续移植到真实应用需要对接的点清单

1. **后端按盘槽独立管理扫描与证据状态（`src-tauri/src/scan.rs`、`snapshot.rs`、`evidence.rs`）**：
   - 将全局单一 `current_id / snapshot / cancel` 拆为按规范根 + 卷身份键控的盘槽；每槽独立记录 `capacityComplete(scanId)`、`evidenceState(pending | ready | failed, scanId, generation, reason)`；
   - `scan-complete` 与 `scan-enhanced`（含 `evidenceReady` / 失败原因）携带同一 `scanId` 与 `root`，并补充只读 `scan_status(scanId)` 防事件丢失时永久卡在 `preparing_evidence`。
2. **前端启动与切盘状态机统一双门槛（`tauri-ui/js/flow.js`、`driveSwitch.js`、`app.js`）**：
   - `flow.js` 启动 `startup` 阶段与 `driveSwitch.js` 落位阶段统一接入 `preparing_evidence` 状态：收到 `scan-complete` 后若同轮 `scan-enhanced(evidenceReady=true)` 未到，停在 100% 满弧 + 「正在整理扫描证据」，同轮就绪后才触发启动 `morph` 或切盘 `0.38s` `settle`；
   - 收到同轮 `evidenceReady=false` / 错误时进入 `evidence_failed` 出口，展示「补建索引 / 重新扫描」气泡，不假装可分析；
   - `app.js` `switchRealDrive` 与 `flow.js` 芯片命中规则同步实施 **规则 C**：`scanning` 与 `preparing_evidence`（及启动段）禁止切盘命中，芯片降显为不可点态，仅在 `idle` / `settling` / `stopped` / `evidence_failed` / `switching` 放行切盘；用户如需中途换盘先点底部「停止」逃生口再切盘。命中目标盘有效缓存时直接走 `0.72s` 飞行 + 落定，**不再无条件 `startRealScan(sw.root)`**。
3. **芯片与环心文案投影（`tauri-ui/js/stage.js`、`flow.js`、`driveSwitch.js`）**：
   - `stage.js` 左上盘芯片标题统一投影为「切换到 `<盘符> <卷标>`」，副标题按盘槽状态投影「未扫描 / 已扫完 · 容量 / 未扫完 / 索引未就绪」；
   - 环心副标题统一投影「当前 `<盘符> <卷标>`」，扫描中由底部 `#scan-stop-bar` 绑定 `stop_scan(activeScanId)`，停止后无缝收起并回落停靠重扫气泡。
4. **AI 入口收敛（`tauri-ui/js/aiAnalysis.js`）**：
   - 因为证据已在动画落定前就绪，落定完整态后可直接做单次本地 `ai_prepare`，消除点击「开始 AI 分析」时提示「扫描证据尚未就绪，请稍后再试」的空窗。
