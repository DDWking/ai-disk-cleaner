# 启动 Morph 首帧缝隙平滑、AA 发丝缝清零、小窗跳变与阴影 DPR 统一 · 棒 4（P2-B / P5-B）

基线：`HEAD 1c0886a` + 棒 1 扫圈引擎（[startup-fix1-sweep-engine.md](startup-fix1-sweep-engine.md)）+ 棒 2 字幕/呼吸/遮罩（[startup-fix2-caption.md](startup-fix2-caption.md)）+ 棒 3 Morph 曲线与首页落定（[startup-fix3-morph.md](startup-fix3-morph.md)），2026-12-29。在相同的本地 Headless Chrome CDP、模拟 Tauri 事件与 60 Hz 手动时钟下，先备份棒 3 后 / 棒 4 前的 `measure-startup-coordination.mjs` 基线与逐帧专项探针基线，仅修改 `tauri-ui/js/stage.js` 并执行 `npm run prepare:frontend` 后复测。全过程严守红线：**未修改 `js/demo/` 金标（0 字节 diff）、未修改后端（0 字节 diff）、未修改 `flow.js` / `app.js` / `style.css`（棒 1 扫圈、棒 2 字幕/呼吸、棒 3 morph 1.0s/`outBack` 曲线与气泡淡入、棒 5 partial morph 拨片倒转均零改动），不 commit、不切分支**。

---

## 1. 四项问题的根因代码位与修法

### 1.1 首帧 135° 细缝与拨片平行缝平滑闭合（P2-B）

- **根因代码位**：`tauri-ui/js/stage.js`（改前 `L904–L945`，改后 `L1078–L1190`）在进入 `morph` 的首帧 `open = 0` 即完整绘制 `paintOverview(ctx, L, S)`，再于其上叠画 `paintLogoSplash`。`paintOverview` 内的 `paintRing` 按径向角 `[SEAM=339.5°, SRC_END=659.4°]` 连续画满整个圆环，直接堵死了 `paintLogoSplash` 保留透明的 **135° 标志细缝**（半宽 `4.05 * scale`）与**拨片两侧平行内角缝**（垂直距 `7.4 * scale`），导致 `splash 末帧 → morph open=0` 单帧从 `0/29`、`0/42` 瞬跳至 `29/29`、`42/42` 满黑。
- **修法**：在 `tauri-ui/js/stage.js` 引入 `STARTUP_MORPH_SEAM`（`L63–L68`）、`addAlignedStripSubpath`（`L70–L82`）与 `morph` 专用绘制包装 `paintMorphOverview`（`L1078–L1163`）：
  - 闭合进度严格随 `S.partM` 启动推进：`seamClose = smoothstep(clamp01(Math.cbrt(partM / 0.10)))`（因 `partM` 前半段为 `E.inOutCubic`，取立方根映射在 `partM ∈ [0, 0.10]` 即 `t+0.26..0.47s` 对应线性展开时间，`smoothstep` 平滑收口，确保在末扇区扫过 `663.5°` 之前完成闭合）；
  - `partM === 0`（`t+0.00..0.26s`）期间 `seamClose === 0`，对底环施加 `'evenodd'` 裁切排除三条精确对齐 Logo 几何的平行带：
    1. `135°` 细缝：半宽 `slitHalf = LOGO_GEOMETRY.slitHalfPx * baseLogoScale * (1 - seamClose)`（`open=0` 为 `5.0625px`，全宽 `10.125px`），内径 `rMinSlit = max(discR + 1.5, sqrt(rIn² - slitHalf²) - 2)`、外径 `rOut + 1`；
    2. 拨片 `334.5°` / `303.5°` 两侧平行缝（仅非 partial morph 生效，不触及棒 5）：法向区间 `[1.5px, wedgeOffset]`，其中 `wedgeOffset = LOGO_GEOMETRY.wedgeGapPx * (S.rOut / 84) * (1 - seamClose)`，距拨片边缘保留 `1.5px` 净空，绝不裁切橙色拨片 AA 边缘或环心白盘；
  - `partM ≥ 0.10`（`t+0.47s` 起）后裁切完全退出，零额外绘制开销；不改动任何 `grow` / `holeM` / `partM` / `1.0s` 曲线常量。

### 1.2 `partM = 0` 期间 5 扇区拼缝 AA 发丝缝清零（P2-B）

- **根因代码位**：`tauri-ui/js/flow.js:2306–2323`（`morphRealArcs`）与 `tauri-ui/js/demo/ring.js:46–77`（`sectorPath` / `fillSector`）在 `partM = 0`（`t+0.00..0.26s`）仍逐块绘制 5 个紧邻的 `#181817` 独立扇区（拼缝角 `399.42° / 519.59° / 559.54° / 634.43°`）。Canvas 2D `source-over` 抗锯齿合成相邻半透明边缘导致 `α = α₁ + α₂ - α₁α₂ < 1`，在 `logoAlpha` 淡出过程中露出 `5–10` 处 `alpha = 210..243` 的透明发丝缝。
- **修法**（纯绘制层策略，不改动 `S.specC.arcs` 的 5 扇区几何/比例/颜色常量）：
  - 在 `tauri-ui/js/stage.js:1090–1160`（`paintMorphOverview`）中：
    - 当 `partM <= 1e-4`（整个 `t+0.00..0.26s` 阶段）且 `origArcs.length > 1` 时，仅在调用 `paintOverview` 期间临时合并绘制单个连续 `#181817` 黑环 `[minA0, maxA1]`（`rc = 0`），并在 `finally` 中严格恢复原始 5 扇区数组，彻底消灭多边形共享内边及重复阴影叠压；
    - 当 `0 < partM < 0.06`（`t+0.26..0.44s`，扇区间隙尚处于亚像素阶段）时，在 `paintOverview` 之前于同一裁切内叠加一层内缩 `0.5px` 的无阴影 `#181817` 单环底衬（`alpha = 1 - smoothstep(partM / 0.06)`），平滑淡出，防止 `partM` 刚离零时短暂再现发丝缝。

### 1.3 `720×450` 小窗退出 `morph` 的 `6px` 垂直跳变（P2-B）

- **根因代码位**：`tauri-ui/js/stage.js`（改前 `L504–L531` 与 `L583–L596`，改后 `L696–L727` 与 `L758–L772`）在 `resize()` 与 `syncViewportSizeIfNeeded()` 中仅对 `dataset.tauri === '1' && dataset.startupStage === 'home'` 计算标题栏避让偏移 `headerTopY`。`720×450` 下 `38 * 0.5625 = 21.375 < 27`，导致 `splash / morph` 期间 `headerTopY = 0, stageY = 0, viewScale = 0.5625`，退出 `morph` 切 `home` 首帧骤变为 `headerTopY = 6, stageY = 6, viewScale = 0.555`（`ΔstageY = +6px`、`ΔviewScale = -0.0075`）。此外 `morph` 渲染分支（改前 `L907, L932–L938`）未启用与 `home` 相同的 `pinHeader` 顶栏贴边平移。
- **修法**：
  - 将 `stage.js:696–715`、`L758–L772` 的条件统一为 `isTauriDesktop = document.body.dataset.tauri === '1'`（覆盖 `splash / morph / home` 全阶段），使 `720×450` 全程保持 `headerTopY = 6, stageX = 4.8, stageY = 6, viewScale = 0.555`（`960×600` 与 `1280×800` 因 `38 * rawScale >= 27` 仍为 `headerTopY = 0`，普通浏览器与 `scale=1&dpr=1` 路径零影响）；
  - 在 `stage.js:1077, 1168–1215` 的 `morph` 渲染分支同步应用 `pinHeader`，保证小窗/非 16:10 窗口下品牌、导航、小圆环与警告行在 `morph → home` 同样零水平跳移。

### 1.4 阴影 DPR / `viewScale` 统一（P5-B）

- **根因代码位**：`tauri-ui/js/stage.js` 此前未导入也未调用 `js/demo/kit.js:12` 的 `setPixelRatio(pr)`，导致 `kit.js` 内部 `PR` 恒等于 `1`；同时因不可改动 `js/demo/kit.js`，其内部实现 `PR = Math.max(1, pr || 1)` 会将 `pixelRatio < 1`（如 `960×600@1x` 的 `0.75`、`720×450@1x` 的 `0.555`）截断为 `1`，而 Canvas 2D `shadowBlur` / `shadowOffsetY` 不受 `ctx.setTransform` 缩放，导致 `960×600` 阴影相对环径放大 **`1.33×`**、`1280×800@2x` 缩小 **`0.50×`**。
- **修法**（不动 `js/demo/kit.js` 且 `pixelRatio === 1` 零影响）：
  - 在 `tauri-ui/js/stage.js:16, 535–545` 导入 `setPixelRatio`，并定义 `installShadowScaleAdapter(targetCtx, getSubScale)`（`L84–L102`）作用于 `ctx` 与 `lctx` 的 `shadowBlur / shadowOffsetX / shadowOffsetY` setter：
    - `syncShadowPixelRatio()`（`L541–L544`）在 `resize()` 两条分支（`L644, L728`）与 `prepareFrame()` 入口（`L1012`）同步调用 `setPixelRatio(pixelRatio)`，并将 `shadowSubScale = pixelRatio < 1 ? pixelRatio : 1`；
    - 数学上对任意 `pixelRatio > 0`，有效阴影缩放系数为 `Math.max(1, pixelRatio) * (pixelRatio < 1 ? pixelRatio : 1) === pixelRatio`；
    - 当 `pixelRatio === 1`（含 `scale=1&dpr=1` Demo 逐像素对比路径）时，`PR = 1` 且 `shadowSubScale === 1` 原样透传，逐像素零变化。

---

## 2. 改前改后量测对照（基线：棒 3 后 → 棒 4 后）

### 2.1 `measure-startup-coordination.mjs` 关键探针汇总

| 探针项 | 改前（棒 3 后） | 改后（棒 4 后） | 验收标准 |
| --- | ---: | ---: | --- |
| `splash 末帧` 135° 细缝 / 拨片平行缝深色像素 | `0/29` · `0/42` | `0/29` · `0/42` | 对齐基线 |
| `morph open=0` 135° 细缝 / 拨片平行缝深色像素 | **`29/29` · `42/42`**（单帧瞬填满黑） | **`0/29` · `0/42`** | 不再单帧 `0→满` |
| `morph open=0.133` 135° / 平行缝 / AA 发丝缝 | `29/29` · `35/42` · **`7 处`**（`A=227..240`） | **`0/29` · `0/42` · `0 处`** | AA 检出 `0` |
| `morph open=0.150` 135° / 平行缝 / AA 发丝缝 | `29/29` · `31/42` · **`8 处`**（`A=223..243`） | **`0/29` · `0/42` · `0 处`** | AA 检出 `0` |
| `morph open=0.250` 135° / 平行缝 / AA 发丝缝 | `23/29` · `0/42` · **`10 处`**（`A=210..241`） | **`0/29` · `0/42` · `0 处`** | AA 检出 `0` |
| `720×450` `morph → home` `ΔstageY` / `ΔviewScale` / `ΔheaderTopY` | **`+6 px` · `-0.0075` · `+6 px`** | **`0 px` · `0` · `0 px`** | `ΔstageY=0, ΔviewScale=0` |
| `1280×800` `morph 末帧 → home 首帧` 突变像素 | `115 px` (`0.01%`) | `115 px` (`0.01%`) | 棒 3 零回退 |
| 9 场景 `splash` + `morph` 曲线零漂移（`headDeg / arc / omega / rOut`） | 基线 | `maxDiff = 0 / 0 / 0 / 0` | 棒 1/2/3 零漂移 |

### 2.2 首帧细缝与 `partM` 闭合逐帧数据（`1280×800`, 60fps 专项探针）

> 口径：135° 细缝宽度 `slitW` 为沿环中段 `[rIn+6, rOut-6]` 5 个径向采样点法向（`-10..+10px`，步长 `0.25px`）像素透明/亮隙积分均值；拨片平行缝宽 `wedgeW` 为沿 `334.5°` 刃边法向在 `r = rIn + 6` 处到首个深色环像素的距离；AA 发丝缝 `aaMid` 沿当前环中径 `(rIn+rOut)/2` 扫描 `355°..645°`（剔除 `135°±6.5°`），`minA` 为该环中径最小 alpha。

| 阶段 / `open` | `rIn` / `rOut` (px) | `logoA` | 135° 固定探针 | 平行缝固定探针 | 135° 实测缝宽 `slitW` | 平行缝宽 `wedgeW` | `aa72` / `aaMid` | 中径 `minA` |
| --- | ---: | ---: | :---: | :---: | ---: | ---: | :---: | ---: |
| `splash` 末帧 | `39.5 / 105.0` | `1.00` | `0/29` | `0/42` | **`9.59 px`** | **`8.75 px`** | `0 / 0` | `255` |
| `open=0.000`（改前） | `39.5 / 105.0` | `1.00` | `29/29` | `42/42` | `0.00 px` | `3.25 px` | `0 / 0` | `255` |
| `open=0.000`（改后） | `39.5 / 105.0` | `1.00` | **`0/29`** | **`0/42`** | **`9.25 px`** | **`8.75 px`** | **`0 / 0`** | **`255`** |
| `open=0.050` | `39.5 / 105.0` | `0.81` | `0/29` | `0/42` | `9.40 px` | `8.75 px` | `0 / 0` | `255` |
| `open=0.100` | `40.3 / 107.1` | `0.61` | `0/29` | `0/42` | `9.67 px` | `8.50 px` | `0 / 0` | `255` |
| `open=0.150` | `43.4 / 115.3` | `0.42` | `0/29` | `0/42` | `9.48 px` | `9.50 px` | `0 / 0` | `255` |
| `open=0.200` | `48.4 / 128.6` | `0.23` | `0/29` | `0/42` | `9.05 px` | `10.75 px` | `0 / 0` | `255` |
| `open=0.250`（`partM=0` 末） | `54.6 / 145.1` | `0.04` | `0/29` | `0/42` | `8.16 px` | `12.75 px` | `0 / 0` | `255` |
| `open=0.267`（`partM` 启动） | `56.9 / 151.0` | `0.00` | `0/29` | `0/42` | `7.59 px` | `12.75 px` | `0 / 0` | `255` |
| `open=0.283` | `59.2 / 157.0` | `0.00` | `0/29` | `0/42` | `6.78 px` | `12.75 px` | `0 / 0` | `255` |
| `open=0.300` | `61.6 / 162.9` | `0.00` | `0/29` | `0/42` | `5.65 px` | `12.75 px` | `0 / 0` | `255` |
| `open=0.317` | `64.0 / 168.7` | `0.00` | `0/29` | `0/42` | `4.55 px` | `11.75 px` | `0 / 0` | `254` |
| `open=0.333` | `66.4 / 174.3` | `0.00` | `0/29` | `0/42` | `3.32 px` | `10.50 px` | `0 / 0` | `254` |
| `open=0.350` | `68.8 / 179.7` | `0.00` | `0/29` | `0/42` | `2.39 px` | `9.25 px` | `0 / 0` | `253` |
| `open=0.367` | `71.2 / 184.8` | `0.00` | `0/29` | `0/42` | `1.46 px` | `7.25 px` | `— / 0` | `252` |
| `open=0.383` | `73.5 / 189.6` | `0.00` | `0/29` | `0/42` | `0.97 px` | `6.25 px` | `— / 0` | `250` |
| `open=0.400` | `75.8 / 194.0` | `0.00` | `0/29` | `0/42` | `0.63 px` | `6.25 px` | `— / 7*` | `246` |
| `open=0.417` | `78.0 / 198.0` | `0.00` | `0/29` | `0/42` | `0.29 px` | `7.25 px` | `— / 14*` | `244` |
| `open=0.450` | `82.4 / 204.7` | `0.00` | `9/29†` | `0/42` | `0.20 px` | `7.25 px` | `— / 33*` | `247` |
| `open=0.467`（完全闭合） | `84.6 / 207.4` | `0.00` | `8/29†` | `0/42` | **`0.05 px`** | `7.00 px` | `— / 63*` | `249` |
| `open=0.533` | `93.3 / 214.0` | `0.00` | `3/29†` | `0/42` | **`0.00 px`** | （已转彩） | — | `253` |

> 注：`*` `open ≥ 0.40` 后五类扇区按 `partM` 正式显色并开启真实扇区间隙 `0.9 * partM`；`†` `open ≥ 0.45` 时固定探针 `r=44..100` 内仅 `r ≥ rIn` 落在环内（其余已落入白盘中心孔）。

### 2.3 阴影相对环径比例量测（多分辨率 × DPR）

> 量测口径：在 `?noscan=1` 首页完成态下，沿主环正下方中轴线 `x = round((stageX + 640 * viewScale) * dpr)`，自环底外缘 `y = round((stageY + (400 + 208) * viewScale) * dpr)` 向下扫描画布背板物理像素，计算相对远端陶瓷底色的亮度跌落 `drop(dy) = max(0, bgLum - lum(dy))`，统计阴影延展距离 `reach6`（`drop ≥ 6` 最大距离）、`reach3`（`drop ≥ 3` 最大距离）与阴影亮度质心 `centroid = Σ(dy · drop) / Σ(drop)`，再分别除以当前物理环径 `diamPx = 2 * 208 * pixelRatio` 得无量纲占比。

| 视口 / DPR（`pixelRatio`） | 环径 `diamPx` | 改前 `reach6` / 占环径 | 改后 `reach6` / 占环径 | 改前 `centroid` / 占环径 | 改后 `centroid` / 占环径 | 相对 `1280×800@1x` 比例（改前 → 改后） |
| --- | ---: | :---: | :---: | :---: | :---: | :---: |
| **`1280×800@1x` (`1.00×`)** | `416.0 px` | `28 px` (`6.731%`) | **`28 px` (`6.731%`)** | `10.40 px` (`2.500%`) | **`10.40 px` (`2.500%`)** | `1.000× → 1.000×`（零变化） |
| **`960×600@1x` (`0.75×`)** | `312.0 px` | `28 px` (`8.974%`) | **`21 px` (`6.731%`)** | `10.27 px` (`3.291%`) | **`7.72 px` (`2.474%`)** | **`1.333× → 1.000×`**（质心 `1.316× → 0.990×`） |
| `720×450@1x` (`0.555×`) | `230.9 px` | `28 px` (`12.128%`) | **`15 px` (`6.497%`)** | `10.20 px` (`4.419%`) | **`5.40 px` (`2.338%`)** | `1.802× → 0.965×` |
| `960×600@2x` (`1.50×`) | `624.0 px` | `28 px` (`4.487%`) | **`44 px` (`7.051%`)** | `10.50 px` (`1.683%`) | **`15.71 px` (`2.518%`)** | `0.667× → 1.048×`（质心 `0.673× → 1.007×`） |
| `1280×800@2x` (`2.00×`) | `832.0 px` | `28 px` (`3.365%`) | **`55 px` (`6.611%`)** | `10.16 px` (`1.222%`) | **`20.88 px` (`2.510%`)** | `0.500× → 0.982×`（质心 `0.489× → 1.004×`） |

---

## 3. 逐脚本验收结果（全部串行实跑）

### 3.1 必跑与附加回归（全绿）

| 命令 | 结果 | 关键指标 / 说明 |
| --- | :---: | --- |
| `npm run check:js` | PASS（exit 0） | 全部 11 个前端模块语法检查通过 |
| `npm run prepare:frontend` | PASS（exit 0） | `dist/js/stage.js` 与 `js/stage.js` SHA-256 逐字节一致 |
| `node verify/measure-startup-coordination.mjs` | PASS（exit 0） | `open=0` `slit=0/29, wedge=0/42`；`partM=0` 期 AA 缝 `0`；`720×450` `ΔstageY=0, ΔviewScale=0`；9 场景 `splash/morph` 零漂移；`runtimeErrors=[]` |
| `node verify/verify-resize-layout.mjs` | PASS（exit 0） | 5 视口（含 `960×600` / `720×450`）底色边差全 `0`、顶栏/环心/拖拽/配置/AI 运行多尺寸全通过 |
| `node verify/verify-hover-motion.mjs` | PASS（exit 0） | 12 项悬停动效、拉伸对齐、零残留与性能抽样（`gt25ms=0, gt34ms=0`）全通过 |
| `node verify/verify-startup-sync.mjs` | PASS（exit 0） | 快/中/无总量三档 `maxAbsDelta=0`、MFT 跟随差 `3.77% < 6%`、错误出口全通过 |
| `node verify/verify-evidence-tail.mjs` | PASS（exit 0） | 7 场景（含 `preparing`、`truncated`、`missing_index` 自动补扫、手动重扫与停止）全通过 |
| `node verify/verify-drive-scan-demo.mjs` | PASS（exit 0） | Demo 切盘与双门槛原型 6 场景 + 8 格联系表全通过 |
| `node verify/verify-evidence-gate.mjs`（附加） | PASS（exit 0） | 7 场景（回读恢复、错轮拒绝、超时分流与零轮询）全通过 |
| `node verify/verify-drive-switch.mjs`（附加） | PASS（exit 0） | 真实端冷切/缓存/换卷/连点/AI 锁定/宽屏拉伸全通过 |

### 3.2 Demo 逐像素对比（`scale=1&dpr=1`）与存量失败脚本改前改后对照

| 脚本 | 改前（棒 3 后） | 改后（棒 4 后） | 差异说明 |
| --- | --- | --- | --- |
| `verify/verify-browser.mjs`（Demo 5 时刻逐像素 diff） | 5 时刻（`1.2 / 3.51 / 5.6 / 8.9 / 25.91`）逐像素 **`diffPixels=0, maxDelta=0`** PASS；后段 `L294` 因原生 HTML `<input>` 存量失败（`keyLen should be 4 got 0`） | 5 时刻逐像素 **`diffPixels=0, maxDelta=0`** PASS；后段同位置 `L294` 同原文案失败 | `scale=1&dpr=1` Demo 路径逐像素零影响 |
| `verify/verify-sync-adapter.mjs`（Demo 7 时刻逐像素 diff） | 7 时刻（含 `18.81 / 20.51`）逐像素 **`diffPixels=0, maxDelta=0`** PASS；后段 `L381` 存量失败（`splash must be isolated`） | 7 时刻逐像素 **`diffPixels=0, maxDelta=0`** PASS；后段同位置 `L381` 同原文案失败 | 零变化 |
| `verify/verify-startup-demo-match.mjs` | exit 1：`L472` `tick 25%`（`diffAll=1020123`, `diffLogoBox=86724`） | exit 1：同位置 `L472` 逐位一致（`diffAll=1020123`, `diffLogoBox=86724`） | 零变化 |
| `verify/verify-four-fixes.mjs` | exit 1：前 4 组 PASS，`L923` 棒 2 副文案含「完成」触发旧断言 | exit 1：前 4 组 PASS，同位置 `L923` 同原文案失败 | 零变化 |

---

## 4. 视觉证据产物

- [07-morph-handoff-slit-and-compare.png](startup-coordination/07-morph-handoff-slit-and-compare.png)：`splash 末帧 → morph open=0` 135° 细缝与拨片平行缝无缝衔接，`open=0.14..0.25` 实黑环零 AA 发丝缝，`open=0.367` 随 `partM` 平滑收缩。
- [09-smallwin-warn-leak-and-shift.png](startup-coordination/09-smallwin-warn-leak-and-shift.png)：`720×450` 小窗 `morph → home` `ΔstageY = 0px, Δscale = 0`，`warnVisible = false`。
- [measurements.json](startup-coordination/measurements.json)：全量 60fps 逐帧数据与 `morphAudit` 实测结果。
