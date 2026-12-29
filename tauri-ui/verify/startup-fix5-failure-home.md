# 证据失败 Partial Morph 最近角归位与自动补扫柔和过渡 · 棒 5（P4-A / P4-B）

基线：`HEAD 1c0886a` + 棒 1 扫圈引擎（[startup-fix1-sweep-engine.md](startup-fix1-sweep-engine.md)）+ 棒 2 字幕/呼吸/遮罩（[startup-fix2-caption.md](startup-fix2-caption.md)）+ 棒 3 Morph 曲线与首页落定（[startup-fix3-morph.md](startup-fix3-morph.md)）+ 棒 4 首帧缝隙/AA 缝/小窗跳变/阴影 DPR（[startup-fix4-seams.md](startup-fix4-seams.md)），2026-12-29。在相同的本地 Headless Chrome CDP、模拟 Tauri 事件与 60 Hz 手动时钟下，先备份棒 4 后 / 棒 5 前的 `measure-startup-coordination.mjs` 基线与逐帧专项探针基线，仅修改 `tauri-ui/js/flow.js`、`tauri-ui/js/stage.js`、`tauri-ui/js/app.js`、`tauri-ui/style.css` 并执行 `npm run prepare:frontend` 后串行复测。全过程严守红线：**未修改 `js/demo/` 金标（0 字节 diff）、未修改后端（0 字节 diff）、未修改棒 1–4 常量与曲线（`S1a–S4` 全量 7 场景零漂移）、未修改证据门禁与自动补扫决策逻辑（一次上限 / `truncated` 跳过 / 手动重置），不 commit、不切分支**。

---

## 1. Partial Morph 最近角归位、单拨片同步与未满弧平滑补齐（P4-A）

### 1.1 根因定位

1. **拨片未做模 360° 最近角 unwrap 导致逆向倒转（`-994°/s`）**：改前 `tauri-ui/js/flow.js` 在 `applyOverrides`（`complete` partial 分支）直接写死 `lerp(exitBladeMidDeg, BLADE_REST, smoothstep(seg(morphElapsed, 0, 0.5)))`，其中 `BLADE_REST = 319°` 而 `S5b` 退出角 `exitBladeMidDeg = 650.904°`（`91.3%`），导致拨片逆时针倒扫 **`-331.9°`**（峰值 **`-994.26°/s`**）；`stopped / error` 分支则插值到未对齐停靠角的 `scan.bladeAng`，同样可能产生逆转或停偏。
2. **顶层 `exitFrame` 冻结导致双拨片分裂（`1,891 px`）**：`tauri-ui/js/stage.js` 在 `morph` 前 `0.26s`（`S.logoAlpha > 0`）叠画静态快照 `startup.exitFrame`，其 `bladeAnglesDeg` 滞留在 `650.9°`，与底环移动中的 `S.specC.blade.ang` 分裂成两只橙色拨片；同时 `getStartupView()` 漏传 `exitIsPartial`，导致 `stage.js` 对 `startup.exitIsPartial` 的棒 4 平行缝屏蔽保护未在视口帧视图中生效。
3. **未满弧段 `open = 0` 瞬填**：改前 `morphRealArcs` 在 `partM = 0` 直接将 5 类扇区映射满 `[SEAM=339.5°, SRC_END=659.4°]`，`S5b` 缺失的 `28.6°` 弧段（`630.79° → 659.4°`）在进入 `morph` 的第 1 帧瞬间填黑。

### 1.2 最近角归位算法与同步收尾实现

在 `tauri-ui/js/flow.js` 新增命名常量 `STARTUP_PARTIAL_MORPH` 与无状态辅助函数：

```js
export const STARTUP_PARTIAL_MORPH = Object.freeze({
  arcFillDurSec: 0.25,          // 未满弧段平滑补齐至目标弧时长（秒）
  minBladeHomeDurSec: 0.45,     // 拨片最近角归位最短时长（秒）
  maxBladeHomeDurSec: 0.90,     // 拨片最近角归位最长时长（秒，早于 morph=1.0s 收敛）
  targetPeakBladeOmegaDeg: 95,  // smoothstep 峰值角速度目标（≤120°/s 留安全裕量）
});

function nearestRestAngle(fromAng, rest = BLADE_REST) {
  if (!Number.isFinite(fromAng)) return rest;
  return rest + 360 * Math.round((fromAng - rest) / 360);
}

function partialBladeHomeDuration(deltaDeg) {
  const P = STARTUP_PARTIAL_MORPH;
  const dist = Math.abs(deltaDeg);
  if (dist <= 1e-4) return P.minBladeHomeDurSec;
  // smoothstep 最大斜率为 1.5 → 峰值角速度 = 1.5 * |Δ| / dur ≤ targetPeakBladeOmegaDeg
  return Math.max(P.minBladeHomeDurSec, Math.min(P.maxBladeHomeDurSec, (1.5 * dist) / P.targetPeakBladeOmegaDeg));
}
```

- **模 360° 最近角顺时针归位**：
  - `S5b`（`650.904°`）：`319 + 360 * round(331.904 / 360) = 679°`，仅顺时针 **`+28.096°`**，`homeDur = 0.45s`，`smoothstep` 理论/实测峰值角速度 **`93.61°/s ≤ 120°/s`**，零逆向帧。
  - 二次失败跨圈（自动补扫第 2 轮 `roundBaseDeg = 360°`，如 `998.387°`）：`319 + 360 * 2 = 1039°`（`+40.613°` 顺时针），`homeDur = 0.641s`，实测峰值 **`94.98°/s ≤ 120°/s`**，零逆向帧。
  - `stopped / error` 退出（如 MFT 90% 停止 `614.2°`）：同样调用 `nearestRestAngle(fromAng, BLADE_REST) → 679°`（`+64.8°` 顺时针），`homeDur = 0.90s`，实测峰值 **`107.94°/s ≤ 120°/s`**，零逆向帧。
  - 归位全程同步 `scan.bladeAng = out.bladeAng`，使 `morph → home` 末帧到首帧严格保持 `679° → 679°`（或 `1039° → 1039°`），零交接跳角。
- **单拨片逐帧同角与棒 4 保护保留**：
  - `flow.js` `getStartupView()` 显式透传 `exitIsPartial: Boolean(s.exitIsPartial)`，完整保留并激活棒 4 `stage.js` 中的 `allowSeamCutout = hasRealRing && !startup.exitIsPartial && seamClose < 0.999` 平行缝裁切屏蔽保护。
  - `stage.js` 在 `startup.exitIsPartial && startup.exitFrame` 时，每帧以底环实时角 `liveBladeMid = S.specC.blade.ang` 动态合成顶层 `logoFrame.bladeAnglesDeg = [liveBladeMid - 15.5, liveBladeMid + 15.5]`，保证 `S.logoAlpha > 0` 全程顶层与底环拨片严格同轴重合（角度差恒 `0.000°`，双拨片分裂像素 **`0 px`**）。
- **未满弧段 `0.25s` 平滑补齐**：
  - `flow.js` `applyOverrides` 对 `exitIsPartial` 计算 `partialArcFillU = smoothstep(seg(morphElapsed, 0, 0.25))`、`partialSrcEnd = lerp(clamp(exitFrame.revealFrontDeg, SEAM, SRC_END), SRC_END, partialArcFillU)` 并传入 `morphRealArcs`（零弧退出时 `partM = 0` 折叠为空，不绘 `0.25°` 杂片）；
  - `stage.js` 顶层 `logoFrame` 在存在完成环时同步按同一 `0.25s` `smoothstep` 将 `revealFrontDeg` 补齐到 `ARC_TOP_LEFT.endOutDeg`，同时保持 `exitFrame.percent` 不变（绝不伪造 `100%`）；首次扫描 `stopped/error`（无完成扇区）则维持原未满弧自然淡出至空轨道。

---

## 2. 自动补扫柔和淡出过渡与 `#scan-stop-bar` 入场动画（P4-B）

### 2.1 状态机设计（纯视觉层，不延迟 `beginScan`）

触发自动补扫时，`app.js` `triggerAutoRebuild()` 保持既有同步执行序：**立即**调用 `realScan.beginAutoRebuild(...)`（`autoRebuild.active = true`、`attempted = true`、`count += 1`）与 `dispatchStartScan(targetPath)`，绝不延迟扫描启动或改变一次上限/`truncated` 跳过/手动重置规则；视觉过渡由 `flow.js` `STARTUP_REBUILD_TRANSITION` 与 `stage.js` 承载：

```js
export const STARTUP_REBUILD_TRANSITION = Object.freeze({
  fadeOutDurSec: 0.24,     // 旧弧与旧百分比徽章柔和淡出时长（0.20–0.25s）
  maxBladeAccelDeg: 1650,  // 过渡期拨片角加速度上限（60fps 单帧 |Δω| ≤ 27.5°/s < 35°/s）
  maxBladeOmegaDeg: 300,   // 过渡期拨片角速度上限（度/秒）
  trackTauSec: 0.055,      // 逼近下一轮等价起角的阻尼时间常数（秒）
});
```

```mermaid
stateDiagram-v2
  [*] --> Round1_Preparing: 容量满90%，等待证据(90-99%)
  Round1_Preparing --> Rebuild_FadeOut: scan-enhanced(failed, 可补扫)\n立即 beginAutoRebuild + start_scan\nroundBaseDeg=ceil(head/360)*360=360°\nheadDeg/orbitOmega 连续承接
  Rebuild_FadeOut --> Round2_Sweep: elapsed >= 0.24s\n旧弧/旧% alpha 1→0 淡出完毕\n拨片限加速度滑入 360°(≡0°)
  Rebuild_FadeOut --> Round2_Catchup: 淡出期内收到第2轮 complete/ready\n不阻塞，立即切入补圈并继续淡出旧弧
  Rebuild_FadeOut --> Partial_Morph: 淡出期内收到 stopped / error / 2nd failed\n立即清 rebuildFade 进 partial morph
  Round2_Sweep --> Round2_Catchup: 第2轮 complete + ready
  Round2_Catchup --> Normal_Morph: headDeg 到达 720°(local 360°)
  Normal_Morph --> Home: 1.00s 收敛落定
```

- **展开基准角 `roundBaseDeg` 保证 `headDeg` 零倒跳且 `arc` 立即归 `0`**：
  - `resetStartupForAutoRebuild` 不再新建 `headDeg = 0` 状态，而是保留 `headDeg = oldHeadDeg`（如 `334.874°`）、`orbitOmega = oldOmega`、`vt = oldVt`，并将新轮基准角设为 `roundBaseDeg = 360 * Math.ceil((oldHeadDeg - 1e-6) / 360)`（`360°`）。
  - 本轮相对角 `localHeadDeg = headDeg - roundBaseDeg = -25.126° ≤ SPLASH_START_TURN`，因此 `buildStartupFrame` 的本轮进度 `progress` 立即等于 `0`（满足 `verify-evidence-tail.mjs` 场景 ④ 瞬时 `arc < 0.05` 断言），而拨片展开角 `319° + 334.874° = 653.874°` 与触发前一帧逐度相等，单帧跳角为 `0°`。
  - 若触发时旧弧尚未显露（`oldFrame.progress <= 1e-4`），`roundBaseDeg` 维持同圈（`0°`）、`rebuildFade = null`，同样零倒跳。
- **旧弧淡出与单拨片绘制（`stage.js` `paintStartupRebuildFade`）**：
  - `rebuildFade` 在 `0.24s`（14 帧）内以 `alpha = 1 - smoothstep(elapsed / 0.24)` 柔和淡出旧黑环（含几何阴影与 135° 细缝）及旧百分比徽章，且**不重复绘制旧拨片**；紧随其后的 `paintLogoSplash` 只绘制单只实况橙色拨片，由 `advanceRebuildFade` 以 `maxBladeAccelDeg = 1650°/s²`（每帧 `|Δω| ≤ 27.5°/s`）与制动距离控制平滑顺时针滑至 `360°`（`679°`）。
  - 淡出期间抑制等待期微呼吸光晕与新轮 `%` 徽章叠出，且通过 `captionKeepOpaque = true` 承接已显示字幕，消除旧版 `age=0` 引发的字幕单帧淡出闪烁。
  - 第 2 轮进入正常 `morph` 时，`out.bladeAng = BLADE_REST + roundBaseDeg = 679°` 并同步 `scan.bladeAng`，同步消除原 `S5a` `morph → home` 处的 `319° → 679°` 角度跳变。
- **底部 `#scan-stop-bar` 滑入/淡入过渡（`tauri-ui/style.css`）**：
  - 仅针对 `#scan-stop-bar:not([hidden])` 绑定 `@keyframes scan-stop-bar-in`（`0.18s cubic-bezier(0.33, 1, 0.68, 1) both`，`opacity: 0 → 1`、`translateY: 10px → 0`、`scale: 0.96× → 1.0×`），不触及同用 `.scan-stop-bar` 类的 `#ai-control`，并完整保留 `[hidden]` 时 `display: none` / 宽高为 `0` 及显现首帧立即可点契约。

---

## 3. 改前改后 S5a / S5b 量测对照（基线：棒 4 后 → 棒 5 后）

### 3.1 核心指标汇总

| 场景 / 探针项 | 改前（棒 4 后） | 改后（棒 5 后） | 验收目标 |
| --- | ---: | ---: | --- |
| **S5b** `morph` 拨片峰值角速度（`max / min`） | `0.06 / -994.26 °/s` | **`93.61 / 0.00 °/s`** | `≤ 120°/s`，零逆向 |
| **S5b** `morph` 拨片逆向帧数（`ω < -0.5°/s`） | **`30 帧`** | **`0 帧`** | `0 帧` |
| **S5b** `logoAlpha > 0` 期间双拨片分裂像素（`>18°`） | **`1,891 px`** | **`0 px`** | `0 px` |
| **S5b** 顶层 `exitFrame` 与底环拨片最大角度差 | **`165.952°`** | **`0.000°`** | 逐帧同角 |
| **S5b** `morph open = 0` 未满弧终点角 `maxA1` / 缺口暗像素 | `659.40°`（瞬填） · `5/27` | **`630.79°` · `0/27`** | 不在 `open=0` 瞬填 |
| **S5b** 未满弧平滑补齐帧数与时长（`630.79° → 659.40°`） | `0 帧 / 0.00s` | **`15 帧 / 0.250s`** | 约 `0.25s` 平滑补齐 |
| **S5b** `morph` 速度断点 / `blade_teleport` 位姿断点 | `31 处 / 10 处` | **`0 处 / 0 处`** | 清零 |
| **S5b 附加 · 2nd fail**（`roundBaseDeg=360°`，`998.4° → 1039°`） | 倒转 | 峰值 **`94.98°/s` · `0` 逆向 · `0 px` 分裂 · `0.25s` 补弧** | 达标 |
| **S5b 附加 · MFT 90% stopped**（`614.2° → 679°`） | 停偏/未归位 | 峰值 **`107.94°/s` · `0` 逆向 · 落定 `rescanStopped`** | 达标 |
| **S5a** 补扫切换窗口（`t = 2.75..3.10s`）最大单帧 `|ΔheadDeg|` | **`334.874°`**（`-20,092.44°/s`） | **`3.254°`**（`+195.22°/s`，触发首帧 `+0.575°`） | 无单帧大跳角 |
| **S5a** 全 `splash` 最低角速度 `minSplashOmegaDegPerSec` | **`-20,092.44 °/s`** | **`0.00 °/s`** | 零倒跳 |
| **S5a** 旧弧淡出过渡帧数与时长（画布 `avgRingAlpha`） | `0 帧`（单帧 `1 → 0`） | **`14 帧 / 0.24s`**（`1.000 → 0.028 → 0.000`） | `0.20–0.25s` 平滑淡出 |
| **S5a** `#scan-stop-bar` 入场过渡帧数（`0.18s`，16ms 采样） | **`0 帧`**（硬弹） | **`10 帧` 渐入**（`8 帧 ∈ (0.01,0.99)`，`ty: 10→0px`） | `~0.18s` 滑入/淡入 |
| **S5a** 补扫段与第 2 轮 `splash` 速度断点数 | `5 处`（另 `morph→home` 拨片跳 `+21604°/s`） | **`0 处`**（注：见 3.4 节 `idx 346` 说明） | 补扫与第 2 轮零断点 |
| **棒 1–4 零漂移复核**（`S1a–S4` 全 7 场景 + `morphAudit`） | 基线 | **`maxHead/Arc/Omega/ROut/Blade = 0`，`slit0=0, aa=0, ΔstageY=0, pop=115px`** | 棒 1–4 零改动 |

### 3.2 `S5b` Partial Morph 未满弧补齐与单拨片逐帧轨迹（60fps 实测）

| `open` (s) | 底环拨片 `bladeMid` (°) | 顶层 `exitFrame` 拨片 (°) | 角速度 `ω` (°/s) | `logoAlpha` | 双拨片分裂像素 | 缺口暗像素 (`631..657°`) | 底环弧终角 `maxA1` (°) |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `0.0000` | `650.904` | `650.904` | `0.00` | `1.000` | **`0`** | `0/27` | **`630.79`** |
| `0.0167` | `651.017` | `651.017` | `+6.78` | `0.936` | **`0`** | `0/27` | `631.15` |
| `0.0500` | `651.868` | `651.868` | `+31.44` | `0.808` | **`0`** | `2/27` | `633.76` |
| `0.1000` | `654.450` | `654.450` | `+60.72` | `0.615` | **`0`** | `9/27` | `640.86` |
| `0.1500` | `658.188` | `658.188` | `+80.76` | `0.423` | **`0`** | `13/27` | `649.33` |
| `0.2000` | `662.620` | `662.620` | `+91.56` | `0.231` | **`0`** | `17/27` | `656.42` |
| `0.2333` | `665.732` | `665.732` | **`+93.60`** | `0.103` | **`0`** | `20/27` | `659.04` |
| `0.2500` | `667.284` | `667.284` | `+93.12` | `0.038` | **`0`** | `22/27` | **`659.40`** |
| `0.3000` | `671.716` | `671.716` | `+85.38` | `0.000` | **`0`** | `27/27` | `659.43` |
| `0.9833 → home` | `679.000 → 679.000` | — | `0.00` | `0.000` | **`0`** | — | `699.05` |

### 3.3 `S5a` 自动补扫旧弧淡出与 `#scan-stop-bar` 过渡逐帧实测

- **旧弧淡出与拨片连续滑移（`t = 2.750s` 触发起 60fps 采样）**：

| 相对步数 / 时刻 | `headDeg` (°) | 单帧 `ΔheadDeg` (°) | `ω` (°/s) | `bladeMid` (°) | 模型 `fadeAlpha` | 画布 `avgRingAlpha` | 分裂像素 |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `0` (`+0 ms`) | `334.874` | `0.000` | `0.00` | `653.874` | `1.0000` | `1.0000` | `0` |
| `1` (`+17 ms`) | `335.449` | `+0.575` | `+34.48` | `654.449` | `0.9862` | `0.9843` | `0` |
| `4` (`+67 ms`) | `339.923` | `+1.950` | `+116.98` | `658.923` | `0.8114` | `0.8431` | `0` |
| `7` (`+117 ms`) | `348.451` | **`+3.254`** | **`+195.22`** | `667.451` | `0.5208` | `0.5725` | `0` |
| `10` (`+167 ms`) | `355.675` | `+1.991` | `+119.46` | `674.675` | `0.2230` | `0.2549` | `0` |
| `13` (`+217 ms`) | `359.270` | `+0.818` | `+49.09` | `678.270` | `0.0265` | `0.0275` | `0` |
| `14` (`+233 ms`) | `359.749` | `+0.479` | `+28.77` | `678.749` | `0.0023` | `0.0000` | `0` |
| `15` (`+250 ms`) | `359.998` | `+0.249` | `+14.93` | `678.998` | `0.0000` | `0.0000` | `0` |
| `16` (`+267 ms`, R2 启) | `360.112` | `+0.113` | `+6.81` | `679.112` | `0.0000` | `0.0000` | `0` |

- **`#scan-stop-bar` CSS 动画真实时钟采样（每 16ms 采样 `getComputedStyle` + `getAnimations()`）**：
  - `1.4 ms`: `opacity = 0.000, ty = +10.00 px` (`scan-stop-bar-in`, `running`, `currentTime = 0 ms`)
  - `18.6 ms → 169.6 ms`（连续 **10 帧**过渡）：`opacity: 0.098 → 0.334 → 0.523 → 0.706 → 0.812 → 0.849 → 0.915 → 0.951 → 0.994 → 0.999`，`ty: +9.02 → +6.66 → +4.77 → +2.94 → +1.88 → +1.51 → +0.85 → +0.49 → +0.06 → +0.01 px`
  - `186.5 ms`: `opacity = 1.000, ty = 0.00 px` (`finished`, `currentTime = 180 ms`)

### 3.4 `measure-startup-coordination.mjs` 残余记录说明

- `S5a` 在 `idx 346`（`morph → home`，`t = 5.7667s`）仍有 1 条 `headDeg_rewind(-360deg)`：系只读量测脚本 `measure-startup-coordination.mjs:492` 在 `startup === null`（已入 `home`）时硬编码回退 `const headDeg = s ? s.headDeg : 360` 所致（第 2 轮展开角终值为 `720°`）；实机与画布上拨片 `679° → 679°` 零跳变。
- `S5a` / `S5b` 首轮起手 `t = 0.017 / 0.117 / 0.267s` 的 3 条 `vt_rate_jump` 为棒 1 MFT 首包基线口径，未改动棒 1 任何常量。

---

## 4. 逐脚本验收结果（全部串行实跑）

### 4.1 必跑与附加回归（全绿）

| 命令 | 结果 | 关键指标 / 说明 |
| --- | :---: | --- |
| `npm run check:js` | PASS（exit 0） | 全部 11 个前端模块语法检查通过 |
| `npm run prepare:frontend` | PASS（exit 0） | `dist/js/{flow,stage,app}.js` 与 `dist/style.css` SHA-256 逐字节一致 |
| `node verify/measure-startup-coordination.mjs` | PASS（exit 0） | `S5b` 拨片峰值 `93.61°/s`、零逆向、`morph` 零断点；`S5a` 补扫窗最大单帧 `ΔheadDeg = 3.254°`、`minSplashOmega = 0`；`S1a–S4` 零漂移；`runtimeErrors = []` |
| `node verify/verify-evidence-tail.mjs` | PASS（exit 0） | 7 场景全绿（含场景 ④ 自动补扫一次、`arc < 0.05` 与 `stop-bar` 立即显现，场景 ⑥ 二次失败只读终态，场景 ⑦ 停止自动补扫） |
| `node verify/verify-evidence-gate.mjs` | PASS（exit 0） | 7 场景全绿（含只读回读恢复、错轮拒绝、`9s` 超时补扫一次后再超时只读退出、零轮询） |
| `node verify/verify-startup-sync.mjs` | PASS（exit 0） | 快/中/无总量三档 `maxAbsDelta = 0`、MFT 跟随差 `3.77% < 6%`、`splash` 零停止条与首页停止条全绿 |
| `node verify/verify-ai-real.mjs` | PASS（exit 0） | 真实端 AI 分析全链路、气泡/底条、锁环与多视口下钻全绿 |
| `node verify/verify-drive-switch.mjs` | PASS（exit 0） | 真实端切盘飞行、双门槛、`truncated`/`missing_index` 补扫与宽屏拉伸全绿 |
| `node verify/verify-drive-scan-demo.mjs` | PASS（exit 0） | Demo 切盘与双门槛原型 6 场景 + 8 格联系表全绿 |
| `node verify/verify-resize-layout.mjs`（附加） | PASS（exit 0） | 5 种视口尺寸与拖拽同步全绿 |
| `node verify/verify-hover-motion.mjs`（附加） | PASS（exit 0） | 12 项悬停动效、拉伸对齐与零掉帧全绿 |

### 4.2 存量失败脚本改前改后对照（零新增回归）

| 脚本 | 改前（棒 4 后） | 改后（棒 5 后） | 差异 |
| --- | --- | --- | --- |
| `verify/verify-browser.mjs` | Demo 5 时刻 `diffPixels=0, maxDelta=0` PASS；`L294` 存量失败（`keyLen should be 4 got 0`） | 同位置 `L294` 同原文案失败，Demo 5 时刻逐像素 `diff = 0` | 零变化 |
| `verify/verify-sync-adapter.mjs` | Demo 7 时刻 `diffPixels=0, maxDelta=0` PASS；`L381` 存量失败（`splash must be isolated`） | 同位置 `L381` 同原文案失败，Demo 7 时刻逐像素 `diff = 0` | 零变化 |
| `verify/verify-startup-demo-match.mjs` | exit 1：`L472` `tick 25%`（`diffAll=1020123`, `diffLogoBox=86724`） | exit 1：同位置 `L472` 逐位一致（`diffAll=1020123`, `diffLogoBox=86724`） | 零变化 |
| `verify/verify-four-fixes.mjs` | exit 1：前 4 组 PASS，`L923` 棒 2 副文案含「完成」触发旧断言 | exit 1：前 4 组 PASS，同位置 `L923` 同原文案失败 | 零变化 |

---

## 5. 视觉产物与红线复核

- [05-autorebuild-hard-reset.png](startup-coordination/05-autorebuild-hard-reset.png)：`S5a` 自动补扫第 2 轮中段、补满、morph 与首页落定无跳变。
- [06-partial-morph-backwards-blade.png](startup-coordination/06-partial-morph-backwards-blade.png)：`S5b` `morph open=0 / +0.10s / +0.20s / +0.35s` 全程单拨片顺时针归位、未满弧 `0.25s` 平滑补齐、透明窗零警告泄露。
- [measurements.json](startup-coordination/measurements.json)：全量 60fps 逐帧数据。
- **红线校验**：`git diff --stat -- tauri-ui/js/demo src-tauri src rust-ui` 为空（0 字节）；仅修改 `tauri-ui/js/{flow,stage,app}.js`、`tauri-ui/style.css` 及同步产物 `tauri-ui/dist/` 与报告/验证产物，未 commit、未切分支。
