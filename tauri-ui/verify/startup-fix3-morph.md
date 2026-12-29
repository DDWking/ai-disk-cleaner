# 启动 Morph 舒展曲线对齐 Demo 与首页平滑落定 · 棒 3（P2-A）

基线：`HEAD 1c0886a` + 棒 1 扫圈引擎（[startup-fix1-sweep-engine.md](startup-fix1-sweep-engine.md)）+ 棒 2 字幕/呼吸/遮罩（[startup-fix2-caption.md](startup-fix2-caption.md)），2026-12-29。在相同的本地 Headless Chrome CDP、模拟 Tauri 事件与 60 Hz 手动时钟下，先备份棒 2 后 / 棒 3 前的 `measure-startup-coordination.mjs` 基线及存量失败脚本输出，落盘改动并执行 `npm run prepare:frontend` 后复测。全过程严守红线：**未修改 `js/demo/` 金标（0 字节 diff）、未修改后端、未修改棒 1 扫圈角速度引擎常量、未修改棒 2 字幕文案状态机与呼吸常量、严格执行完成气泡入场拍板 A（morph 全程零气泡，进入 home 首帧起 0.22s `outCubic` 淡入微弹）**。

---

## 1. Morph 舒展曲线公式与常量（对齐 Demo `wake` + 零溢字论证）

### 1.1 方案论证：为何恢复 Demo `outBack` 弹性曲线并同步对齐环心淡入窗

改前 `tauri-ui/js/flow.js` 的 `alignStartupRing(S)` 用纯 `inOutSine(seg(t - t0, 0, 1))` 覆盖了 Demo `js/demo/state.js:482` 的 `E.outBack(E.inOutSine(seg(t, t0 + 0.06, t0 + 0.98)), 1.4)`，带来两个耦合缺陷：
1. **视觉节奏脱节**：丢失了 Demo 开场 `60 ms` 蓄力与 `+7.27 px` 舒展弹性（`rOut` 峰值 `215.27 px`），在 `morph+0.40s` 时 `rOut = 140.59 px`，落后 Demo（`195.64 px`）达 **`-55.05 px`**。
2. **环心白盘过小导致三行字溢边**：`morph+0.40s` 时 `discR` 仅 `46.60 px`，而沿用 Demo 的 `center` 淡入窗口 `[0.23, 0.44]` 已推至 `centerA = 0.81`（`0.433s` 时 `0.968`），实测三行环心读数（`当前磁盘` / `0.6 GB` / `当前 C: OS · 5 类`）像素外接半径为 **`53.60–55.44 px`**（随 `dy` 上浮），在 `discR = 46.60 px` 时直接压出白盘边缘 **`+7.6 px`**。

若仅延迟 `center` 淡入而不恢复 `outBack`，虽可缓解溢字，但整个环体仍滞后 Demo `-55 px` 且无舒展弹性；若仅恢复 `outBack` 而保持 `centerIn = [0.23, 0.44]`，虽然 `0.40s` 时 `discR = 61.93 px` 已能容纳 `fixture_OS`（`54.82 px ≤ 61.93 - 4 = 57.93 px`），但 `0.25–0.33s`（`discR = 44.08–53.75 px`）仍有半透明文字压在黑环边上。

因此本棒采用**「恢复 Demo `outBack` 弹性展开曲线 + 对齐环心淡入起窗至白盘撑开后」**组合：
- 环体 `grow` 曲线与 Demo `js/demo/state.js:482` 完全同源（保留桌面端 `CY = 400` 同轴锁定与 `breath = 1` 不晃动）；
- 环心三行读数待白盘半径越过 `55.8 px`（`el = 0.35s`，且 `logoAlpha` 已于 `0.26s` 归零，留出 `90 ms` 干净过渡间隙）后用 `0.14s outCubic` 柔和淡入上浮，于 `0.49s`（`discR = 73.72 px`）落定全显。

### 1.2 命名常量与公式（`tauri-ui/js/flow.js`）

```js
export const STARTUP_MORPH_CURVE = Object.freeze({
  growStart: 0.06,      // 与 Demo state.js:482 一致：60ms 蓄力
  growEnd: 0.98,        // 与 Demo holeM/partM 一致：0.98s 收敛
  growBackS: 1.4,       // 与 Demo outBack(..., 1.4) 一致，峰值 rOut = 215.27px (+7.27px)
  centerInStart: 0.35,  // 此刻 discR = 55.79px，已大于三行读数外接半径，彻底零溢字
  centerInEnd: 0.49,    // 0.14s outCubic 淡入完成，此时 discR = 73.72px（长卷标亦留足边距）
});
```

- **外环舒展**：`u = E.inOutSine(seg(t - t0, 0.06, 0.98))`，`S.grow = E.outBack(u, 1.4)`，`S.rOut = lerp(105, 208, S.grow)`。
- **内环/白盘/拨片联动**：`logoScale = S.rOut / 84`，`S.rIn = lerp(31.6 * logoScale, 126, S.holeM)`，`S.discR = lerp(25.5 * logoScale, 116, S.holeM)`，`S.bladeRIn/ROut` 同步按 `logoScale` 与 `S.bladeM` 插值。
- **环心读数包络**：`aIn = E.outCubic(seg(t - t0, 0.35, 0.49))`，`dy = (1 - aIn) * 6`。

---

## 2. 收敛时刻选择依据与 `chromeAlpha` 对齐

先逐一核查全部必跑回归脚本是否存在按 `1.1s` morph 总长写死的 tick 计数：

| 脚本 | morph 推进方式 | 是否写死 `1.1s` |
| --- | --- | :---: |
| `verify-startup-sync.mjs` | 速率 1/2/3 在进入 `morph` 首帧即退出循环；`errorExit` 最多 120 帧（2.0s）遇 `home` 退出 | 否 |
| `verify-evidence-tail.mjs` | 场景 ④/⑤/⑥/⑦ 循环 `tickSteps(1, 0.05)`（上限 40–200 步）遇 `home` 退出 | 否 |
| `verify-evidence-gate.mjs` | 场景 ②/④/⑤/⑥ 使用 `tickSteps(15, 0.1)`（1.5s）覆盖整段 morph 至 `home` | 否 |
| `verify-ai-real.mjs` | `?noscan=1` 直进首页，不走启动 morph | 否 |
| `verify-resize-layout.mjs` | `?noscan=1` 直进首页，不走启动 morph | 否 |
| `verify-drive-scan-demo.mjs` | 测试纯 `js/demo/scene.js`（Demo `TL.wake` 本身就是 `1.0s`） | 否 |
| `verify-drive-switch.mjs` | 切盘飞行/落定，不写死启动 morph `1.1s` | 否 |

确认全部回归脚本均无 `1.1s` 硬编码依赖，且只读 `js/demo/state.js` 内的 `grow`、`holeM`、`partM` 均固定在 `t0 + 0.98s` 收敛、`ovLabelC` 在 `t0 + 0.97s` 收敛、`TL.wake = [0.0, 1.0]`。因此直接选用 **`STARTUP_MOTION.morph = 1.0`**，并同步完成两项收口：
1. **统一 `STARTUP_CHROME_FADE`（`flow.js` ↔ `stage.js` 同源）**：将 `STARTUP_CHROME_FADE` 更新为 `{ startOpen: 0.68, endOpen: 0.98 }`，`stage.js` 直接导入该常量计算 `chromeAlpha = E.outCubic(seg(startup.open, 0.68, 0.98))`。由此 `backdropAlpha` 在 `open = 0.62`（`0.62s`）完全不透明，顶栏/导航/小圆环与不完整警告行自 `0.68s` 同窗淡入并在 **`0.98s`** 与 `grow`/`holeM`/`partM` 精确同步收敛（继续严格保证棒 2 透明窗零警告泄露约束）。
2. **消除 60 Hz 浮点累加多出 1 帧尾僵**：`flow.js` `syncStartup` 的 `morph` 出口改用 `morphElapsed >= M.morph - 1e-6`（消除 `87/60 + 60/60 - openAt = 0.9999999999999964 < 1.0` 导致的第 61 帧多余冻结），收敛于 `0.98s` 后仅留 **`1` 帧（`el = 0.9833s`，`16.7 ms ≤ 17 ms`）** 即于 `1.0000s` 进入 `home`（改前 `1.00–1.10s` 连续 6–7 帧、`100–116.7 ms` 僵直）。

---

## 3. 首页落定平滑实现（拍板 A：完成气泡 + 自定义标题栏 `0.22s outCubic`）

严格遵循拍板 A：**`morph` 全程保持 `out.aiBubble = null`（零提前气泡），自 `finishStartupToHome()` 进入 `home` 首帧起做 `0.22s outCubic` 淡入微弹**，正常完成（`scanComplete`）与证据失败 `partial morph`（`evidenceFailed`）统一适用。

1. **气泡淡入微弹（`tauri-ui/js/flow.js`、`tauri-ui/js/app.js`）**：
   - 命名常量 `STARTUP_HOME_SETTLE = Object.freeze({ durationSec: 0.22, popStart: 0.92, popBackS: 1.1 })`。
   - `createFlow` 维护 `state.homeSettleAge`（默认 `null`，`?noscan=1`、手动重扫、切盘及 `enterHomeInteractive()` 均不触发；仅 `finishStartupToHome()` 置 `0`，在 `interactive` 的 `update(dt)` 中推进至 `0.22s`；手动重扫与切盘时经 `clearHomeSettle()` 清空，不串扰后续重扫）。
   - `app.js` 的 `viewHookForCurrentMode()` 将 `homeSettleAge: flow.state.homeSettleAge` 透传给 `realScan.applyOverrides`。
   - `applyOverridesBase` 在 `flowStage === 'home'` 且 `homeSettleAge < 0.22` 时，对 `scanComplete` 与 `evidenceFailed` 气泡乘以包络：
     - `u = clamp01(homeSettleAge / 0.22)`
     - `S.aiBubble.alpha *= E.outCubic(u)`（`home` 首帧 `0` → `+17ms: 0.210` → `+100ms: 0.838` → `+220ms: 1.000`）
     - `S.aiBubble.pop *= lerp(0.92, 1, E.outBack(u, 1.1))`（沿拨片尖端轻弹舒展至 `1.000`）
   - `S.aiBubble` 结构与按钮矩形在 `home` 首帧即存在，不破坏依赖 `bubble.kind` 与即时点击的验收契约；`drawSpeechBubble` 在 `alpha ≤ 0.004` 时跳过绘制，避免首帧突现。
2. **自定义标题栏淡入微弹（`tauri-ui/style.css`）**：
   - 在 `body[data-tauri="1"]` 下保持 `.titlebar` 为 `display: flex`，非 `home` 阶段置 `opacity: 0; visibility: hidden; pointer-events: none`，`.titlebar-controls` 置 `transform: translateY(-3px) scale(0.97)`（避免 `display: none → flex` 无法触发 CSS 过渡，同时保持 `#titlebar` 自身几何框恒定在 `top: 0, height: 26px`）。
   - 进入 `body[data-tauri="1"][data-startup-stage="home"]` 后，以精确对应 `E.outCubic` 的 `0.22s cubic-bezier(0.33, 1, 0.68, 1)` 同步过渡 `opacity: 0 → 1` 与 `.titlebar-controls` 的 `transform: translateY(-3px) scale(0.97) → translateY(0) scale(1)`。普通浏览器模式（`data-tauri="0"`）仍保持 `display: none`。

---

## 4. 改前改后量测对照（基线：棒 2 后 → 棒 3 后）

### 4.1 Morph 关键指标汇总

| 指标 | 改前（棒 2 后） | 改后（棒 3 后） | 验收目标 / Demo 对照 |
| --- | ---: | ---: | --- |
| `morph+0.40s` 外环半径 `rOut` | `140.59 px`（落后 Demo `-55.05 px`） | **`194.00 px`**（同刻与 Demo 差 **`0.00 px`**；对比 Demo `0.4067s` 采样 `195.64 px` 仅 `-1.64 px`） | 对齐 Demo `outBack` |
| `morph` 峰值 `rOut`（弹性超调） | `208.00 px`（`0 px` 超调） | **`215.27 px`**（`+7.27 px` @ `0.583s`） | Demo `215.26 px`（`+7.26 px`） |
| `morph+0.40s` 白盘半径 `discR` | `46.60 px` | **`61.93 px`** | `≥ 58 px` |
| `morph+0.40s` 环心三行字外接半径 / 余量 | `54.20 px`（**溢出 `+7.60 px`**） | **`54.82 px` ≤ `discR - 4` (`57.93 px`)**，净余量 **`+7.11 px`** | `≤ discR - 4 px` |
| `morph` 全程环心溢字像素（`0..1.00s` 逐帧实测） | 溢边明显（`0.27–0.44s` 多帧压边） | **`0 px`**（全部 60 帧零溢字，含 `0.367s` 净余量 `+1.75 px`、`0.400s` `+7.11 px`） | 零溢字 |
| `morph` 总长与末段僵直帧数（收敛后） | `1.10s`（67 帧）；`1.00–1.10s` 僵直 **6–7 帧（100–116.7 ms）** | **`1.00s`（60 帧）**；`0.98s` 全曲线收敛后僵直 **`1` 帧（`16.7 ms`）** | `≤ 1` 帧（`≤ 17 ms`） |
| `morph 末帧 → home 首帧` 单帧突变像素（1280×800 同口径） | **`20,009 px`（1.95%）**，`bbox [828, 8, 1260, 309]` | **`115 px`（0.01%）**，`bbox [1182, 7, 1261, 14]`（降幅 **99.43%**；partial morph 实测 `163 px`） | **`< 1,500 px`** |
| 气泡 `alpha`（`morph` 全程 / `home` 首帧 / `home+0.22s`） | `morph: 0` / `home0: 1.000`（单帧硬弹） | **正常 & partial：`morph` 全程恒 `0` → `home0: 0` → `home+0.22s: 1.000`** | `morph` 恒 0，`+0.22s` 落定 1 |
| `.titlebar` 过渡态（`morph` / `home` 落稳） | `display: none → flex` 单帧硬弹 | `morph: opacity 0, hidden, ty=-3px` → `home 0.22s outCubic` → `opacity 1, visible, ty=0` | `0.22s outCubic` 淡入 |

### 4.2 `morph` 半径曲线逐刻对照（`measure-startup-coordination.mjs` `wakeVsMorphCurve`）

| 相对时刻 (s) | 改前 `rOut` (px) | 改后 `rOut` (px) | Demo 金标 `rOut` (px) | 改后 `ΔrOut` (px) | 改后 `discR` (px) | 改后 `centerA` | 改后 `pipAlpha` |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `0.00` | `105.00` | **`105.00`** | `105.00` | `0.00` | `31.88` | `0.000` | `0.000` |
| `0.05` | `105.63` | **`105.00`** | `105.00` | `0.00` | `31.88` | `0.000` | `0.000` |
| `0.15` | `110.61` | **`115.29`** | `116.80` | `-1.51` | `35.00` | `0.000` | `0.000` |
| `0.26` | `122.04` | **`151.02`** | `147.48` | `+3.54` | `45.91` | `0.000` | `0.000` |
| `0.40` | `140.59` | **`194.00`** | `195.64` | `-1.64` | **`61.93`** | `0.734` | `0.000` |
| `0.55` | `164.56` | **`214.70`** | `214.90` | `-0.20` | `81.82` | `1.000` | `0.000` |
| `0.70` | `186.77` | **`212.12`** | `211.86` | `+0.26` | `105.68` | `1.000` | `0.119` |
| `0.80` | `198.16` | **`209.02`** | `208.89` | `+0.13` | `113.21` | `1.000` | `0.722` |
| `0.92` | `206.25` | **`208.02`** | `208.01` | `+0.01` | `115.88` | `1.000` | `0.990` |
| `0.98` | `207.93` | **`208.00`** | `208.00` | `0.00` | `116.00` | `1.000` | **`1.000`** |

> 注：Demo 基准帧因 `t0 = 2.16s` 并非 `1/60` 整数倍，各采样点相对 `t0` 存在 `±0.0067s` 栅格相位差（如 `0.40s` 实际落在 `2.5667s = t0 + 0.4067s`）；在相同解析时刻 `t - t0` 下，改后 `rOut` 与 Demo 误差恒为 `0.00 px`。

### 4.3 正常完成（`scanComplete`）与部分弧失败（`evidenceFailed`）首页气泡淡入逐帧轨迹

| 阶段 / 时刻 | `scanComplete` `alpha` / `pop` | `evidenceFailed`（S5b partial morph）`alpha` / `pop` |
| --- | :---: | :---: |
| `morph` 全部帧（60 / 59 帧） | 恒 `0`（`bubble === null`） | 恒 `0`（`bubble === null`） |
| `home + 0.000s`（首帧） | `0.0000` / `0.92` | `0.0000` / `0.92` |
| `home + 0.017s`（+1 帧） | `0.2105` / `0.94` | `0.2105` / `0.94` |
| `home + 0.033s`（+2 帧） | `0.3892` / `0.96` | `0.3892` / `0.96` |
| `home + 0.050s`（+3 帧） | `0.5386` / `0.98` | `0.5386` / `0.98` |
| `home + 0.100s`（+6 帧） | `0.8377` / `1.00` | `0.8377` / `1.00` |
| `home + 0.167s`（+10 帧） | `0.9858` / `1.00` | `0.9858` / `1.00` |
| `home + 0.217s`（+13 帧） | **`1.0000` / `1.00`** | **`1.0000` / `1.00`** |
| `home + 0.233s`（+14 帧，≥ 0.22s） | **`1.0000` / `1.00`** | **`1.0000` / `1.00`** |

### 4.4 红线零漂移复核

- **棒 1 / 棒 2 扫圈零漂移**：逐帧比对 9 个场景（`S1a/S1b/S1c/S2a/S2b/S3/S4/S5a/S5b`）全部 `splash` 帧：`splashFrames` 完全一致，`maxHeadDiff = 0`、`maxArcDiff = 0`、`maxOmegaDiff = 0`，`morphBubbleMax = 0`。
- **金标与后端零改动**：`git diff -- tauri-ui/js/demo` 为空（0 字节）；`git diff -- src-tauri src rust-ui` 为空（0 字节）。
- **`dist/` 逐字节一致**：`dist/js/{flow,stage,app}.js` 与 `dist/style.css` 与源文件完全逐字节相等。

---

## 5. 逐脚本验收结果（全部串行实跑）

### 5.1 必跑与附加回归（全绿）

| 命令 | 结果 | 关键指标 / 说明 |
| --- | :---: | --- |
| `npm run check:js` | 通过（exit 0） | 全量 11 个 JS 模块语法检查通过 |
| `npm run prepare:frontend` | 通过（exit 0） | `dist/` 同步完成，与源文件逐字节一致 |
| `node verify/measure-startup-coordination.mjs` | 通过（exit 0） | 9 场景 + Demo 金标 + 1280×800 / 720×450 审计通过，`morphToHomePop = 115 px`，`runtimeErrors = []` |
| `node verify/verify-startup-sync.mjs` | 通过（exit 0） | 快/中/无总量三档 `maxAbsDelta = 0`，MFT 跟随差 `3.77% < 6%`，splash 无停止条与错误出口全通过 |
| `node verify/verify-evidence-tail.mjs` | 通过（exit 0） | 7 场景全绿（含 `truncated` 只读终态、`missing_index` 自动补扫、手动重扫与停止出口） |
| `node verify/verify-evidence-gate.mjs` | 通过（exit 0） | 7 场景全绿（含 `preparing` 拦截、只读回读恢复、错轮拒绝、超时分流与零轮询） |
| `node verify/verify-ai-real.mjs` | 通过（exit 0） | 真实端 AI 分析、气泡/底条、锁环与多视口下钻全绿 |
| `node verify/verify-resize-layout.mjs` | 通过（exit 0） | 5 种视口尺寸与拖拽同步全部通过 |
| `node verify/verify-drive-scan-demo.mjs` | 通过（exit 0） | Demo 切盘与双门槛原型 6 场景全绿 |
| `node verify/verify-drive-switch.mjs`（附加） | 通过（exit 0） | 真实端切盘飞行、双门槛、缓存与宽屏拉伸全绿 |
| 细粒度专项探针（`probe-fix3-morph.mjs`） | 通过（exit 0） | 验证 60 帧全零溢字、`0.40s` 余量 `+7.11 px`、正常/partial 气泡 `0 → 1` 轨迹与 `.titlebar` CSS 过渡 |

### 5.2 存量失败脚本改前改后对照

全部 3 个历史存量失败脚本的失败断言位置与核心输出在改前、改后完全一致，未引入任何新增失败：

| 脚本 | 改前（棒 2 后） | 改后（棒 3 后） | 差异说明 |
| --- | --- | --- | --- |
| `verify-startup-demo-match.mjs` | exit 1：在 `tick 25%`（`L472`）因透明启动底色与 Demo 实心陶瓷底像素对照不匹配失败（`diffAll=1020123`, `diffLogoBox=86724`） | exit 1：同位置 `L472` 失败，像素与几何差逐位一致（`diffAll=1020123`, `diffLogoBox=86724`） | 零变化（未触及 morph 阶段） |
| `verify-four-fixes.mjs` | exit 1：前 4 组 PASS，在 `L923` 因棒 2 `preparing` 副文案「核对索引完成后进入首页」含「完成」二字触发旧断言失败 | exit 1：前 4 组 PASS，同位置 `L923` 同原文案失败 | 零变化（另注：其后方 `L1041/L1043` 曾按旧版无超调 1.1s 写死 `trajectory.length >= 64` 与 `sizeRegressions === 0`，属历史旧口径） |
| `verify-sync-adapter.mjs` | exit 1：前 2 组（含 `dist/` vs 原 Demo 7 时刻逐像素 diff = 0）PASS，在 `L381` 因旧 `splash must be isolated` 断言失败 | exit 1：前 2 组（7 时刻逐像素 diff = 0）PASS，同位置 `L381` 失败 | 零变化 |
