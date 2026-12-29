# 真实端修复棒 B：AI 进度每帧平滑追赶 + 首尾短入轨/回位验收报告

- 基线：棒 A 环心锁位（[ai-running-ring-lock.md](ai-running-ring-lock.md)）与差距量测（[ai-running-demo-gap.md](ai-running-demo-gap.md) 第 2 节与第 5 节 B）
- 范围边界：仅实施 AI 进度会话级显示值追赶、待机 `319°` ↔ 分析零点 `SEAM=339.5°` 短入轨/回位与回位角速度限幅；不动标签几何（棒 C 已拍板跳过）、不动运行气泡/DOM 卡版面（棒 D）、不改环心锁位三判定（棒 A）、不动后端计数/发布/95% 封顶、不动 `js/demo/` 金标、不新增轮询（仅用 `app.js` 现有 `rAF` 时钟驱动 `advance(dt)`）。

## 1. 会话级显示值状态机（`aiAnalysis.js`）

在 `session` 对象上挂载仅本会话有效的 `s.display`（独立于 `s.job`，避免发布回执清空 `s.job` 时截断 95→100% 末段与 1.5s 闪现），保留 `j.percent` 作为权威目标（95 封顶与防倒退规则不变），事件包只更新目标与原始计数，`advance(dt)` 每帧推进一次显示值，`decorate` 只读显示值渲染拨片与环心。

```mermaid
stateDiagram-v2
    [*] --> idle : 未启动 / 历史摘要
    idle --> entering : launch() 创建 s.display (from=wrapNearRest(scan.bladeAng))
    entering --> entering : advance(dt) 沿限速曲线 319°→339.5° (环心仅显示阶段，无 %)
    entering --> tracking : entryPlan 完结 (bladeAng=339.5°, 剩余 dt 无缝转入追赶)
    tracking --> tracking : accept() 目标严格上升→带初速 vel 重规划；同%重复包不重启
    entering --> frozen : control('pause') / paused 阶段 (当帧冻结 bladeAng, vel=0)
    tracking --> frozen : control('pause') / paused 阶段 (当帧冻结 displayPercent, 计数仍更新)
    frozen --> entering : resume (若冻结在入轨中，从当前角重续到 339.5°)
    frozen --> tracking : resume (从冻结 displayPercent 零初速平滑接续至目标)
    tracking --> published_tail : 有效 published 回执 (s.job=null, target→100, summary/下钻立即可用)
    published_tail --> done : 100% 落定且 flashElapsed>=1.5s → handoffSessionBlade(339.5°)
    entering --> done : 取消 / 重扫 / 票据作废 / 切盘失效 → handoffSessionBlade(curAng)
    tracking --> done : 取消 / 重扫 / 票据作废 / 切盘失效 → handoffSessionBlade(curAng)
    published_tail --> done : 用户提前下钻(cards/plan) / 关闭摘要 / 切版本 → handoffSessionBlade(curAng)
    done --> [*] : flow.js 既有归位路径限速(≤216°/s)短程回 319°
```

### 关键不变量
- **同源绘制**：入轨中（`phase === 'entering'`）或未知总数（`!totalKnown`）时环心只报阶段（`B: '--', U: '', C: PHASE_LABELS[phase]`），绝不显示 `%`；入轨完成后且已知总数/发布闪现时，拨片角为 `SEAM + 3.6 * d.percent`（未取整连续浮点），环心整数为 `displayIntPercent(d) = Math.min(cap, Math.floor(d.percent + 1e-9))`（沿用后端 `analysis.rs` 与 `flow.js:percentFromProgress` 向下取整规则，未发布 `cap=95`、有效回执后 `cap=100`），同一采样帧严格同源。
- **不重置 / 不倒退 / 不绕零**：`incomplete`、自动重试两轮（棒 4）、`saveFailed` 续存均延续同一 `s.display`，不重置轨迹；`replanDisplayCatchup` 仅在 `nextTarget > d.target` 时重规划，同百分比重复事件零干扰；展开角 `SEAM + 3.6 * d.percent` 单调递增，不走最短角跨 0° 跳变。
- **交接无瞬移**：`handoffSessionBlade(s)` 将当前显示角按 `wrapNearRest(ang)` 折叠到 `[319 - 180, 319 + 180)`（视觉模 360° 完全等价，零跳变）后交给 `scan.bladeAng`，由 `flow.js` 既有归位分支以 `≤ 216°/s` 短程平滑滑回 `BLADE_REST = 319°`。

## 2. 追赶公式与运动常量

### 常量体系与入轨时长依据

| 常量 | 取值 | 依据与说明 |
|---|---|---|
| `CATCHUP_NOMINAL_DUR` | `0.15 s` (`150 ms`) | 孤立 `+5pp`（`18°`）基准落定时长，落于验收区间 `120–180 ms` 正中 |
| `CATCHUP_ACCEL_RATIO` | `0.30`（`45 ms`） | 起步平滑加速段占比 |
| `CATCHUP_DECEL_RATIO` | `0.38`（`57 ms`） | 收口平滑减速段占比，与 `flow.js:2485` `makeSmoothRatePlan` 的 `b <= 0.38` 同源 |
| `MAX_ANGULAR_SPEED_DEG` | `216 °/s`（`60 pp/s`） | 拨片角速度硬上限，按真实 `dt` 核算（60Hz `≤ 3.6°/帧`，30Hz `≤ 7.2°/帧`，120Hz `≤ 1.8°/帧`） |
| `ENTRY_DUR_SEC` | `0.24 s`（`= CONFIRM_GROW_DUR`） | **直接复用 `aiAnalysis.js:25` 确认气泡展开时长 `CONFIRM_GROW_DUR = 0.24s`**（落于 `0.24–0.4s` 目标带）；对 `319°→339.5°`（`20.5°`）入轨峰值角速度仅 `129.42°/s ≤ 216°/s`（60Hz 峰值 `2.157°/帧`），若中途打断重入导致角距较大则自动按 `216°/s` 延长总时长 |
| `FLASH_DUR_SEC` | `1.5 s` | 沿用既有 1500 ms 发布 100% 闪现时长，改为 `dt` 累计（确保 100% 落定后满 1.5s 才交接回位） |
| `flow.js` 归位限速 | `maxStep = 216 * d` | 在既有 `scan.bladeAng += (target - scan.bladeAng) * (1 - exp(-9*d))` 上叠加 `216°/s` 上限：339.5°→319° 首帧自然速度 `171.3°/s` 保持不变，取消于 60%（195.5°→319°）等大角距回位被稳定限幅在 `216°/s`（60Hz `3.60°/帧`） |

### C² 解析追赶公式（`makeCatchupPlan` / `evalCatchupPlan`）

与 `flow.js:2479–2510` 的 `intSmoothstep(u) = u³ - u⁴/2` 同源，对剩余距离 `dX > 0`、当前初速 `v0 ∈ [0, vMax]`：
1. **纯减速刹停保护**：若 `v0 > 0` 且 `2 * dX / v0 <= nomT`，直接以 `T = 2 * dX / v0` 执行纯 `smoothstep` 减速 `v(τ) = v0 * (1 - smoothstep(τ/T))`，解析位移 `d(τ) = v0 * (τ - T * intSmoothstep(τ/T))`，精确满足 `d(T) = dX, v(T) = 0`，绝不过冲。
2. **三段 C² 限速梯形**：否则取 `aCap = 0.30 * nomT`、`bCap = 0.38 * nomT`，由 `T = max(nomT, (dX - 0.5 * aCap * v0) / vMax + 0.5 * (aCap + bCap))` 反解巡航速度 `vc = (dX - 0.5 * a * v0) / (T - 0.5 * (a + b)) <= vMax`：
   - `[0, a]`：`v` 从 `v0` 经 `smoothstep` 接续至 `vc`（`τ=0` 处位置、速度、加速度均连续，来包不归零速度）；
   - `[a, T-b]`：匀速 `vc ≤ vMax`；
   - `[T-b, T]`：`v` 从 `vc` 经 `smoothstep` 缓降至 `0`。
3. **帧率无关性**：每帧按真实 `dt` 解析求值 `evalCatchupPlan(plan, elapsed)`，由中值定理任意 `dt` 下平均角速度严格 `≤ max(v0, vc) ≤ 216°/s`；孤立 `+5pp`（`v0=0, nomT=0.15s`）时 `vc = 5 / (0.15 * 0.66) = 50.505 pp/s = 181.82°/s`，60Hz 峰值单帧步进 `3.0303° ≤ 3.2°`。

## 3. 逐帧量测表（确定性手动时钟）

原始全量采样：[smooth-measurements.json](ai-running-gap/smooth-measurements.json)

### 3.1 入轨短程动画（`319° → 339.5°`，60Hz，`ENTRY_DUR_SEC = 0.24s`）

峰值单帧步进 **`2.1570°`**（`129.42°/s ≤ 216°/s`），入轨 15 帧全程环心 `U=''` 无 `%`、显示「正在准备」；入轨后遇 `total=0` 仍无 `%`，收到 `0/230` 后同帧切为 `0%` 且角 `339.5000°`：

| ms | `displayPhase` | `bladeAng (°)` | 步进 `(°)` | 环心 `B + U` | 环心 `C` |
|---:|---|---:|---:|---|---|
| 0.00 | `entering` | 319.0000 | — | `--` | 正在准备 |
| 16.67 | `entering` | 319.1022 | 0.1022 | `--` | 正在准备 |
| 50.00 | `entering` | 321.0371 | 1.3265 | `--` | 正在准备 |
| 100.00 | `entering` | 327.2828 | **2.1570** | `--` | 正在准备 |
| 150.00 | `entering` | 333.7538 | **2.1570** | `--` | 正在准备 |
| 200.00 | `entering` | 338.7225 | 1.1742 | `--` | 正在准备 |
| 233.33 | `entering` | 339.4956 | 0.1680 | `--` | 正在准备 |
| 250.00 | `tracking` | 339.5000 | 0.0044 | `--`（首包未至） | 正在准备 |
| 收到 `0/230` | `tracking` | 339.5000 | 0.0000 | `0%` | 已核对 0 / 230 项 |

### 3.2 孤立 `+5pp`（复刻差距报告 `49/230=21% → 61/230=26%`，60Hz + 第 3 帧注入同%重复包 `62/230`）

事件到达尚未 `tickManual` 时：`target=26`、面板即时显示 `已核对 61/230`，而 `bladeAng` 保持 `415.1000°`（0° 硬跳）、环心仍为 `21%`。随后 9 帧（**`150.00 ms`**）零误差落定至 `433.1000°`，峰值单帧步进 **`3.0303° ≤ 3.2°`**（`181.82°/s`），无过冲/反跳，第 3 帧重复 `26%` 包未重启缓动：

| ms | 权威目标 | `displayPercent` | `bladeAng (°)` | 步进 `(°)` | 环心 `%` | 环心计数 |
|---:|---:|---:|---:|---:|---:|---|
| 0（发包前） | 21 | 21.000 | 415.1000 | — | 21% | 已核对 49 / 230 项 |
| 0（`beforeTick`） | **26** | 21.000 | 415.1000 | **0.0000** | 21% | **已核对 61 / 230 项** |
| 16.67 | 26 | 21.094 | 415.4387 | 0.3387 | 21% | 已核对 61 / 230 项 |
| 33.33 | 26 | 21.582 | 417.1938 | 1.7551 | 21% | 已核对 61 / 230 项 |
| 50.00（注入 `62/230` 同26%） | 26 | 22.389 | 420.1000 | 2.9062 | 22% | 已核对 62 / 230 项 |
| 66.67 | 26 | 23.231 | 423.1303 | **3.0303** | 23% | 已核对 62 / 230 项 |
| 83.33 | 26 | 24.072 | 426.1606 | **3.0303** | 24% | 已核对 62 / 230 项 |
| 100.00 | 26 | 24.909 | 429.1729 | 3.0123 | 24% | 已核对 62 / 230 项 |
| 116.67 | 26 | 25.593 | 431.6334 | 2.4605 | 25% | 已核对 62 / 230 项 |
| 133.33 | 26 | 25.939 | 432.8788 | 1.2454 | 25% | 已核对 62 / 230 项 |
| **150.00** | 26 | **26.000** | **433.1000** | 0.2212 | **26%** | 已核对 62 / 230 项 |
| 166.67 | 26 | 26.000 | 433.1000 | 0.0000 | 26% | 已核对 62 / 230 项 |

#### 30Hz / 60Hz / 120Hz `dt` 归一速度验证（各 `+5pp`）

| 刷新率 | 区间 | 峰值单帧步进 `(°)` | 峰值角速度 `(°/s)` | 误差 `≤0.05°` 落定时长 `(ms)` | 最小步进 / 过冲 |
|---:|---|---:|---:|---:|---|
| 30 Hz | `26% → 31%` | 6.0426 | **181.28** (`≤ 216`) | **166.67** (`∈ [120,180]`) | `0 / 0` |
| 60 Hz | `31% → 36%` | **3.0303** (`≤ 3.2`) | **181.82** (`≤ 216`) | **150.00** (`∈ [120,180]`) | `0 / 0` |
| 120 Hz | `36% → 41%` | 1.5152 | **181.82** (`≤ 216`) | **141.67** (`∈ [120,180]`) | `0 / 0` |

### 3.3 连续来包（每 `50 ms` 来一包约 `+3pp`，共 8 包 `41% → 65%`，60Hz）

峰值角速度 **`215.22°/s ≤ 216°/s`**，单调无过冲，全帧环心 `%` 与角度同源；每次新包到达前后 `displayVel` 严格保持（未清零重启）：

| 帧 / ms | 到达目标 | 来包前速度 `(pp/s)` | 来包后速度 `(pp/s)` | 当前 `displayPercent` | `bladeAng (°)` | 步进 `(°)` | 环心 `%` |
|---:|---:|---:|---:|---:|---:|---:|---:|
| F1 / 16.67 | 44% | 0.000 | 0.000 | 41.056 | 487.3032 | 0.2032 | 41% |
| F4 / 66.67 | 47% | **30.303** | **30.303** | 42.366 | 492.0188 | 1.9188 | 42% |
| F7 / 116.67 | 50% | **45.302** | **45.302** | 44.530 | 499.8073 | 2.7679 | 44% |
| F10 / 166.67 | 53% | **52.725** | **52.725** | 47.116 | 509.1167 | 3.1881 | 47% |
| F13 / 216.67 | 56% | **56.399** | **56.399** | 49.911 | 519.1790 | 3.3961 | 49% |
| F16 / 266.67 | 59% | **58.218** | **58.218** | 52.809 | 529.6138 | 3.4991 | 52% |
| F22 / 366.67 | 65% | **59.563** | **59.563** | 58.734 | 550.9437 | 3.5753 | 58% |
| F25 / 416.67 | 65% | — | — | 61.722 | 561.6987 | **3.5870** | 61% |
| F30 / 500.00 | 65% | — | — | **65.000** | **573.5000** | 0.2618 | **65%** |

### 3.4 暂停中途冻结、恢复接续与自动重试连续性

| 阶段 / 采样 | `displayPercent` | `bladeAng (°)` | 环心 `%` | 环心 / 面板计数 | 结论 |
|---|---:|---:|---:|---|---|
| 追赶中途点暂停当帧 | `67.650` | `583.0400` | `67%` | 立即置 `displayFrozen=true` | 0° 漂移 |
| 暂停后收在途包（202/230），12 帧后 | `67.650` | `583.0400` | `67%` | 面板 `已保存 202 项 · 未发布`，环心 `202 / 230` | 显示值纹丝不动、计数即时更新 |
| 点击继续后第 1 帧 (`16.67 ms`) | `67.762` | `583.4424` | `67%` | 从 `67.65%` 零初速平滑起步 | 无回跳、无瞬跳 |
| 继续后巡航段 (`66.67–250 ms`) | `70.30 → 81.30` | `592.58 → 632.18` | `70% → 81%` | 峰值角速度 **`216.00°/s`**，最终落定 `87.00%` | 严格限速单调接续 |
| `incomplete` 自动补齐（87% → 90%） | `87.00 → 88.57 → 90.00` | 单调递增 | `87% → 90%` | 触发 `ai_retry_failed` 第 1 轮，最小步进 `0` | 延续同一轨迹不重置 |

### 3.5 发布末段（95% → 100%）、1.5s 闪现回位与取消限速回位

| 场景 / ms | `displayPercent` | `bladeAng (°)` | 等价步进 `(°)` | 环心读数 | 关键校验 |
|---|---:|---:|---:|---|---|
| 95% 封顶 & `saveFailed` | `95.000` | `681.5000` | `0` | `95%` | `saveFailed` 绝不突破 95% |
| 有效回执到达当帧 (`0 ms`) | `95.000` | `681.5000` | `0` | `95%` | `phase='summary'`, `s.job=null`，摘要与「查看全部」下钻**立即可用**（另有 18G 实测在 `displayPercent < 99` 时立刻点开 `cards` 通过） |
| 末段 `66.67 ms` | `97.231` | `689.5303` | **`+3.0303`** | `97%` | `≤ 3.2°` |
| 末段 `150.00 ms` | **`100.000`** | **`699.5000`** | `+0.2212` | **`100%`** | 150ms 零误差落定 |
| 闪现结束交接帧 (`1516.67 ms`) | — | `339.5000` | **`0.0000`**（模 360°） | `0.6 GB` | 无硬跳，无缝切回容量读数 |
| 回位首帧 (`1533.33 ms`) | — | `336.6445` | **`-2.8555`** | `0.6 GB` | `171.3°/s ≤ 216°/s` |
| 回位落定 (`2500 ms`) | — | **`319.0029`** | `-0.002` | `0.6 GB` | 平滑归位 `319°` |
| 取消中段（`60%`, `555.5°`）当帧 | `idle` | `195.5000` | **`0.0000`**（模 360°） | `0.6 GB` | 当场清显示状态、零瞬移 |
| 取消回位巡航段 (`16.67–416.67 ms`) | `idle` | `199.1 → 285.5` | **`+3.6000`** | `0.6 GB` | 严格限幅 **`216.00°/s`** |
| 取消回位落定 (`1583.33 ms`) | `idle` | **`319.0000`** | `+0.0011` | `0.6 GB` | 无过冲落定 `319°` |

## 4. 既有断言按新契约更新清单（零放宽阈值）

以下 4 处既有测试原先假定「事件包返回后 0 帧即完成拨片角度写入」，现按棒 B 新契约拆分为「事件当帧目标与计数即时生效」+「手动时钟推进后显示值精确落定」，所有精度阈值（`< 0.01°`）均未放宽：

1. `verify-ai-real.mjs` 测试 7（`releaseFirstPacket(60, 0, 2)`）：拆分为发包后立刻断言 `state().analysis.percent===60` 与面板计数即时更新，再经 `mock.advance(1.5, 60)` 后断言 `mock.progress(60)`。
2. `verify-ai-real.mjs` 测试 8（`mock.jobs('incomplete', 97)`）：拆分为发包后立刻断言 `state().analysis.percent===95` 与「继续 3 项」，再经 `mock.advance(0.8, 60)` 后断言 `mock.progress(95)`。
3. `verify-ai-real.mjs` 测试 8（`mock.publish()`）：拆分为回执到达立刻断言 `summary`、全部实数计数与下钻按钮即时可用，再经 `mock.advance(0.25, 60)` 后断言 `mock.progress(100)`。
4. `verify-ai-real.mjs` 测试 15（三视口 `confirm/pause` 命中）与测试 17（`1280x800-running` 留存帧）：在 `confirmOk` / `releaseFirstPacket` 后推进手动时钟至目标落定，再按既有精确阈值执行暂停与锁心截图校验；同步修正测试用 mock `ai_pause`/`ai_resume`/`ai_retry_failed` 在 `total=230` 夹具下透传 `event.payload.total`。

## 5. 改动文件清单

| 文件 | 改动摘要 |
|---|---|
| [aiAnalysis.js](../js/aiAnalysis.js) | 新增 `CATCHUP_*` / `MAX_ANGULAR_SPEED_DEG` / `ENTRY_DUR_SEC` / `FLASH_DUR_SEC` / `PHASE_LABELS`、C² 追赶函数 `makeCatchupPlan`/`evalCatchupPlan`、`wrapNearRest`、`createDisplayState`、`displayIntPercent`、`handoffSessionBlade`、`replanDisplayCatchup`、`setDisplayFrozen`、`syncDisplayFromJob`、`advanceDisplay`；接入 `launch`/`accept`/`control`/`openBucket`/`togglePlan`/`switchVersion`/`close`/`invalidate`/`handleScanInvalidated`/`advance`/`decorate`/`snapshot` |
| [flow.js](../js/flow.js) | `realScan.update(dt)` 既有空闲归位分支（`:1388–1400`）增加 `216°/s` 单帧步进限幅与 `1e-3°` 收口贴合，消除大角距取消回位时的首帧大跳；未动扫盘 90–99% 证据尾段与 morph |
| [verify-ai-real.mjs](verify-ai-real.mjs) | 按新契约更新 4 处既有即时角度断言；新增测试 18A–18H 逐帧量测（入轨、孤立 +5pp、30/60/120Hz、连续包、暂停/恢复、自动重试连续性、95% 封顶/发布末段/立即下钻/闪现回位、取消限速回位）并落盘 `smooth-measurements.json` |
| `tauri-ui/dist/*` | `npm run prepare:frontend` 同步产物 |

## 6. 串行回归结果与存量对比

全部脚本严格串行实跑，改前基线（棒 A 验收记录）与改后均无存量失败脚本：

| 检查项 | 改前基线 | 改后结果 | 耗时 | 备注 |
|---|---|---|---|---|
| `npm run prepare:frontend` | PASS (exit 0) | **PASS (exit 0)** | `0.76s` | 同步 `tauri-ui/dist/` |
| `npm run check:js` | PASS (exit 0) | **PASS (exit 0)** | `1.52s` | 全部前端 JS 语法通过 |
| `node verify/verify-ai-real.mjs` | PASS (exit 0, 89 项) | **PASS (exit 0, 101 项)** | `23.83s` | 原有 + 棒 A 锁心全绿；新增棒 B 12 项逐帧/状态断言全绿 |
| `node verify/verify-ai-real.mjs --p4` | PASS (exit 0, 27 项) | **PASS (exit 0, 27 项)** | `11.07s` | 下钻/核对清单/环心锁位全绿 |
| `node verify/verify-evidence-tail.mjs` | PASS (exit 0) | **PASS (exit 0)** | `5.97s` | 扫盘 90–99% 证据尾段未受影响 |
| `node verify/verify-startup-sync.mjs` | PASS (exit 0) | **PASS (exit 0)** | `7.16s` | 启动三速率同步全绿 |
| `node verify/verify-drive-switch.mjs` | PASS (exit 0) | **PASS (exit 0)** | `16.30s` | 切盘飞行/缓存/AI 锁全绿 |
| `node verify/verify-drive-cache-ai.mjs` | PASS (exit 0) | **PASS (exit 0)** | `3.55s` | 切盘缓存复用与票据校验全绿 |
| `node verify/verify-evidence-gate.mjs` | PASS (exit 0) | **PASS (exit 0)** | `10.10s` | 证据门禁与只读回读全绿 |
| `node verify/verify-drive-scan-demo.mjs` | PASS (exit 0) | **PASS (exit 0)** | `2.88s` | 切盘演示原型回归全绿 |
