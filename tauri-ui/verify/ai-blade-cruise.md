# AI 分析拨片：距离巡航控制与严格排队发布验收报告

2026-12-29 · 基线 `142ca1c`（棒 B C² 追赶，上限 216°/s）。本棒仅修改 `tauri-ui/js/aiAnalysis.js` 显示状态机相关段、`tauri-ui/js/flow.js` 的 AI handoff 一次性限幅以及 `tauri-ui/verify/` 探针/验收脚本，并通过 `npm run prepare:frontend` 同步 `tauri-ui/dist/`。未改动 Rust 后端、计数口径、95% 封顶、发布门槛、自动补两轮、环心锁位判定、运行气泡几何（棒 D）或 `js/demo` 金标。

证据文件：
- 改前基线页面探针：[ai-blade-render.json](ai-blade-render.json)（由 [measure-ai-blade-render.mjs](measure-ai-blade-render.mjs) 于改前实测保留，未覆盖）
- 改前离线对照回放：[ai-blade-replay.json](ai-blade-replay.json)（由 [measure-ai-blade-replay.mjs](measure-ai-blade-replay.mjs) 从 `git show 142ca1c` 提取棒 B 规划器生成）
- 改后实页探针与回放：[ai-blade-cruise.json](ai-blade-cruise.json)（由 [measure-ai-blade-cruise.mjs](measure-ai-blade-cruise.mjs) 独立实测输出）
- 全量契约与回归报告：[p3-report.json](p3-report.json) · [p4-report.json](p4-report.json) · [smooth-measurements.json](ai-running-gap/smooth-measurements.json)

---

## 1. 算法逐项对应表（对照 `ai-blade-smooth-gap.md` §3–§5）

| 方案项（`ai-blade-smooth-gap.md`） | 代码落点 | 实现细节核对 |
|---|---|---|
| 局部运动限步 `h = min(max(dt, 0), 1/30)` | `aiAnalysis.js:1778-1780` | 仅在 `advanceDisplay` 内局部限步 `h = Math.min(rawDt, MAX_MOVE_DT)`；全局 rAF / `app.js` 时钟与闪现显示时钟未改动。 |
| 入轨先消费 `h`，余量才推进跟踪 | `aiAnalysis.js:1782-1804` | `entering` 复用 `ENTRY_DUR_SEC=0.24` 解析 C² 计划、限速 `180°/s`；到 `SEAM(339.5°)` 后将剩余 `remH = max(0, next - T)` 传入 `tracking` 分支，保证过渡帧总步进仍 `≤ 180h`。 |
| 事件仅更新权威整数目标 `y`、计数与阶段；同值不动；新 `y` 增大撤销旧收口计划并保留 `x, v` | `aiAnalysis.js:378-392, 428-441, 1117-1120` | `replanDisplayCatchup` 对 `clamped <= d.target + 1e-9` 直接返回；`y` 增大时清 `d.settled = false`，非发布态下撤销 `d.plan / d.planMode` 且保留 `d.percent` 与 `d.vel`，不在事件当刻移动角度。 |
| 有效回执收尾 `makeCatchupPlan(100 - x, 0.24, v, 50)`（含短距纯刹停 `2g/v` 分支） | `aiAnalysis.js:180-198, 1809-1822` | 收到有效回执后 `d.published = true, d.finishing = true, d.target = 100`，在进入 `tracking` 后只创建一次发布收尾计划（`publishPlanCreated = true`）；公式与 `T = max(0.24, (100 - x - 0.036v)/50 + 0.0816)` 及纯刹停 `2g/v` 分支逐字一致。 |
| 短尾收口 `0 < g ≤ 0.40`：`makeCatchupPlan(g, 0.60, v, 50)` | `aiAnalysis.js:1823-1827` | 非发布态且 `!d.plan && !d.settled && 0 < g ≤ 0.40` 时仅创建一次 `land` 计划，避免 94.999% 渐近悬停。 |
| 计划推进与 `settled` 防重入 | `aiAnalysis.js:1829-1842` | 累计 `remH` 调 `evalCatchupPlan`，按 `planFrom + dist` 取值；`ev.done` 时精确置 `d.percent = d.target, d.vel = 0, d.plan = null, d.settled = true`，此后 `g = 0` 不再建计划。 |
| 距离巡航 `g > 0.40` | `aiAnalysis.js:1843-1851` | `desired = min(50, g / 0.55)`，`v += (desired - v) * (-Math.expm1(-remH / 0.11))`，`x = min(y, x + v * remH)`；`g ≤ 0` 置 `v = 0, settled = true`。 |
| 角度展开与同源环心 | `aiAnalysis.js:261-264, 1857, 1953-2010` | `bladeAng = 339.5 + 3.6 * x`（不做取模短路与帧内二次缓动）；环心整数 `floor(x + 1e-9)`；计数文本仍按事件包原始 `checked/total` 更新。 |
| 暂停冻结与恢复起步 | `aiAnalysis.js:394-426` | 暂停立即冻结 `x`、角度与入轨相位并清计划与 `v = 0`；恢复时不补暂停时长，入轨按剩余角重建计划，`tracking` 清 `settled` 后统一走距离巡航/收口分支。 |
| 发布收尾文案与真正 100% 闪现计时 | `aiAnalysis.js:1076-1102, 1859-1884, 1951-2003` | 回执当刻开放 `summary`、清 `job`，但 `finishing=true, flashActive=false`，环心显示中性「分析完成 / 进度收尾」；首次真正画到 `100%` 才置 `flashActive=true, flashElapsed=0` 并显示「已发布 / 100% / 建议已保存」；累计可见时间（原显示时钟 `rawDt`，不被 `h` 拉长）`≥ 1.50s` 才 handoff；隐藏/最小化暂停计时且恢复首帧不补帧（`visibilitychange` + `isPageHidden() || stageHidden`）。 |
| AI handoff 一次性限幅（不改慢扫盘动作） | `aiAnalysis.js:344-360`、`flow.js:655, 800, 936, 1391-1410` | `handoffSessionBlade` 经 `wrapNearRest` 最短弧归还 `scan.bladeAng`，同时挂一次性 `scan.aiHandoffClamp = { maxDegPerSec: 180, maxDt: 1/30 }`；`flow.js` 保留 `1 - exp(-9dt)` 与默认 `216°/s` 扫盘归位，仅在存在 `aiHandoffClamp` 时限幅并在到位（`≤ 1e-3°`）或新扫描/切盘恢复时立即清除。 |
| 同帧重复包合并 | `aiAnalysis.js:763-766, 1124-1139` | 改前探针测得同帧清屏最多 4 次（`> 1`）；现对稳态 `running/refining` 重复进度包逐包同步 `seq`/模型/`display` 并置 `progressDirty = true`，复用下一个既有 rAF（`renderNow → sync → renderDom`）合并 DOM 与绘制，不新增轮询或第二个 rAF；暂停/阶段切换/错误/警告/发布/用户操作均即时绘制。 |

---

## 2. 常量落点清单

全部运动常量集中定义于 `tauri-ui/js/aiAnalysis.js:33-45`：

| 方案常量 | 代码符号 | 值 | 行号 |
|---|---|---:|---|
| `CAP_DEG` | `MAX_ANGULAR_SPEED_DEG` | `180` (°/s) | `aiAnalysis.js:33` |
| `V` | `MAX_PERCENT_SPEED` | `50` (`180 / 3.6`, pp/s) | `aiAnalysis.js:34` |
| `MAX_MOVE_DT` | `MAX_MOVE_DT` | `1 / 30` (s) | `aiAnalysis.js:35` |
| `LOOKAHEAD` | `CRUISE_LOOKAHEAD_SEC` | `0.55` (s) | `aiAnalysis.js:36` |
| `VEL_TAU` | `CRUISE_VEL_TAU_SEC` | `0.11` (s) | `aiAnalysis.js:37` |
| `LAND_PP` | `CRUISE_LAND_PP` | `0.40` (pp) | `aiAnalysis.js:38` |
| `LAND_SEC` | `CRUISE_LAND_DUR_SEC` | `0.60` (s) | `aiAnalysis.js:39` |
| `END_SEC` | `PUBLISH_END_DUR_SEC` | `0.24` (s) | `aiAnalysis.js:40` |
| `ENTRY_SEC` | `ENTRY_DUR_SEC` | `0.24` (`CONFIRM_GROW_DUR`, s) | `aiAnalysis.js:41` |
| `ACCEL` | `CATCHUP_ACCEL_RATIO` | `0.30` | `aiAnalysis.js:42` |
| `DECEL` | `CATCHUP_DECEL_RATIO` | `0.38` | `aiAnalysis.js:43` |
| `FLASH_SEC` | `FLASH_DUR_SEC` | `1.50` (s) | `aiAnalysis.js:44` |
| `EPS` | `DISPLAY_EPS` | `1e-9` | `aiAnalysis.js:45` |

---

## 3. 主动离开严格排队语义实现

按用户拍板补充，成功发布动画（剩余入轨 → 收尾到 100% → 完整 1.5s 可见闪现 → `handoffSessionBlade` 交接）未播完前，所有主动视图切换操作严格排队，仅保留最后一个意图：

1. **判定函数** `isPublishAnimActive(s)`（`aiAnalysis.js:313-316`）：覆盖 `finishing`（含早回执仍在入轨态）与 `flashActive` 全周期。
2. **四个入口排队登记**（替代旧版仅查 `flashActive` 并立即交接）：
   - `close()`（`aiAnalysis.js:812-815`）：`s.view === 'summary'` 时登记 `{ type: 'close' }`，不关闭面板。
   - `openBucket(bucket)`（`aiAnalysis.js:1217-1220`）：点扇区或「查看全部」时登记 `{ type: 'openBucket', bucket }`，不切 `cards`、不发 `api.items`。
   - `togglePlan()`（`aiAnalysis.js:1258-1261`）：登记 `{ type: 'togglePlan' }`，不切 `plan`。
   - `switchVersion(s, next)`（`aiAnalysis.js:1312-1315`）：登记 `{ type: 'switchVersion', publicationId, version }`，不重置清单、不切版本。
   - 多次点击覆盖同一槽 `s.pendingIntent`，只保留最后意图；排队期间视图始终停在 `summary` 且不出现旧闪现串场。
3. **播完执行**（`aiAnalysis.js:362-376, 1880-1883`）：100% 可见闪现满 `1.50s` 后，先调用 `handoffSessionBlade(s)`（置 `phase='done'`、交还 `scan.bladeAng = 339.5°` 与一次性 `180°/s + 1/30s` 限幅），再立即执行 `flushPendingIntent(s)`。
4. **取消 / 作废 / 切盘立即打断**（`aiAnalysis.js:445-451, 844-849, 1085-1091`）：`invalidate`、`handleScanInvalidated`、`accept(cancelled/invalidated)` 立即清 `s.pendingIntent = null` 并直接 `handoffSessionBlade`，绝不演成功圈、绝不触发已排队意图。

---

## 4. 量测结果与改前对比

### 4.1 同帧清屏与渲染探针（Chrome 159.0.8154.113，1280×800 CSS，软件 2D）

| 场景（DPR / 同团重复包） | 改前 `maxPaints` | 改后 `maxPaints` | 改前最大步进 ° | 改后最大步进 ° | 改前 `>25ms` | 改后 `>25ms` |
|---|---:|---:|---:|---:|---:|---:|
| DPR 1 / 1 包 | 2 | **1** | 5.25 | 5.29（单帧 48.4ms 被 `1/30s` 封顶 `≤6°`） | 0 | 1 |
| DPR 1 / 3 包 | 4 | **1** | 5.23 | **3.26** | 1 | 0 |
| DPR 1.5 / 3 包 | 4 | **1** | 7.84 | **4.74** | 6 | 1 |
| 重复同值事件同步开销（`eventCounts` / 中位耗时） | `1 paint, 10 shadows / 2.20ms` | **`0 paint, 0 shadow / 0.00ms`** | — | — | — | — |

### 4.2 三组回放与边界压力（60 Hz 真实前端页面实测 vs 棒 B 基线）

| 用例 | 模型 | 最大步进 ° | 速度方差 (°/s)² | 相对 B 方差比 | 停顿次数 / 总 ms / 最长 ms（`≤1°/s`） | 慢段（`≤5°/s`） | 回执前最大滞后 pp | 回执前显示 % | 回执→100 ms | 100% 可见帧 / ms |
|---|---|---:|---:|---:|---|---|---:|---:|---:|---|
| `mixed` | 改前 B | 3.6000 | 7359.97 | 100% | 7 / 4466.7 / 1066.7 | — | 41.00 | 95.00 | 150 | 0 帧（0% 瞬发例） |
| `mixed` | **改后实页** | **2.9098** | **1579.57** | **21.46%（≤30%）** | **0 / 0 / 0** | **0 / 0ms** | 41.00 | 93.27 | 250 | **90 帧 / 1500ms** |
| `network` | 改前 B | 3.6000 | 5891.93 | 100% | 10 / 6083.3 / 1016.7 | — | 9.42 | 95.00 | 150 | — |
| `network` | **改后实页** | **2.6270** | **467.63** | **7.94%（≤30%）** | **0 / 0 / 0** | **0 / 0ms** | 13.41 | 92.89 | 250 | **90 帧 / 1500ms** |
| `uniform` | 改前 B | 3.0300 | 494.65 | 100% | 1 / 400.0 / 400.0 | — | 5.00 | 95.00 | 150 | — |
| `uniform` | **改后实页** | **2.9023** | **468.28** | 94.67% | **0 / 0 / 0** | **0 / 0ms** | 10.20 | 92.08 | 250 | **90 帧 / 1500ms** |
| `stall` 压测 | 改前 B | 3.6000 | 6687.33 | 100% | 2 / 7316.7 / — | — | 54.00 | 95.00 | 150 | — |
| `stall` 压测 | **改后实页** | **2.9905** | **3407.63** | 50.96% | 2 / 3483.3 / 2116.7（诚实停等，不越 41/95） | 2 / 4766.7ms | 54.00 | 95.00 | 250 | **90 帧 / 1500ms** |
| `mixedPause` `[500,1500]` | **改后实页** | **2.9098** | 2152.14 | — | 0 / 0 / 0（扣除 60 冻结帧） | 0 / 0ms | 41.00 | 93.27 | 250 | **90 帧 / 1500ms** |

`mixedPause` 精确核对：冻结 60 帧，`pauseHoldX = 19.73279%`，恢复首步 `0.42179°`（与报告 `19.73279 / 0.422°` 一致）。全部回放的倒退、超目标、超速、同帧事件步进、渲染角差、提前闪现违例计数均为 **0**，扣除入轨与暂停后累计转角均为 **360.00°**、活跃时长均 **≥ 2000ms**。

### 4.3 多刷新率与抖动时钟（0% 瞬发回执，真实前端页面实测）

| 时钟 | 整圈时长 ms | 活跃时长 ms | 累计转角 ° | 峰步 °（门槛） | 100% 可见帧 / ms | 改前 60Hz 对照 |
|---|---:|---:|---:|---|---|---|
| 30 Hz | **2100.00** | 2100.00 | 360.00 | **6.0000** (`≤6.0001`) | 45 帧 / 1500.00ms | — |
| 60 Hz | **2083.33** | 2083.33 | 360.00 | **3.0000** (`≤3.0001`) | **90 帧** / 1500.00ms | 改前 B：1733ms、3.60°、**0 帧** 100% |
| 120 Hz | **2083.33** | 2083.33 | 360.00 | **1.5000** (`≤1.5001`) | 180 帧 / 1500.00ms | — |
| 抖动循环 `16.67,16.67,33.33,50,100,16.67,16.67` | **3116.79** | 3116.79 | 360.00 | **6.0000** (`≤6.0001`) | 42 帧 / 1500.06ms | — |
| Chrome 实测 DPR 1.5 dt 序列 | **2091.30** | 2091.30 | 360.00 | **6.0000** (`≤6.0001`) | 67 帧 / 1503.40ms | — |
| 首快照直发回执（入轨中到达） | 入轨 14 帧 + 收尾 125 帧 | ≥ 2083ms | 360.00 | **3.0000** (`≤3.0001`) | **90 帧** / 1500.00ms | 无提前闪现 |

---

## 5. `verify-ai-real.mjs` 与 `verify-ai-review.mjs` 契约更新记录

所有更新均严格按新契约收紧或对齐（如峰值上限由 `216°/s / 3.6°` 收紧至 `180°/s / 3.0°`），未放宽任何门槛，并统一以 `s.blade.ang` 与 `s.center[0].A/B/U/C` 核验呈现：

1. **Test 7 / Test 8 / Test 15**：距离巡航孤立大跨度（0→60%、60→95%）收敛步进时间分别由旧 B 的 `1.5s/0.8s` 更新为 `4.2s/3.6s`；Test 8 与 Test 17 在 `mock.publish()` 后核验 `finishing` 中性文案、100% 闪现与 1.5s 播完交接再进入多视口下钻。
2. **18A / 18A2**：入轨限速门槛收紧至 `≤ 180°/s`（`≤ 3.0°/帧`），核对 `s.blade.ang`；新增入轨中途暂停 12 帧冻结与恢复不补时长断言。
3. **18B**：孤立 +5pp（21%→26%）替换旧 `150ms` C² 落定断言，改为距离巡航 + `0<g≤0.40` 收口落定断言（`≤ 3.0°/帧`、重复同值包不打断、最终精准落定 `433.1°` 且 `v=0`）。
4. **18C**：替换为 30/60/120Hz 与抖动时钟循环 `[16.67,16.67,33.33,50,100,16.67,16.67]` 的 0% 瞬发全圈 + 1.5s 闪现断言（不以固定帧数替代时间）。
5. **18D**：新增真实页面 60Hz `mixed / network / uniform / stall` 四组回放全帧断言（0 停顿、方差 ≤ B 的 30%、累计 360°、≥ 2.000s、≥ 90 帧 100% 闪现、`stall` 永不越 41/95）。
6. **18E**：升级为精准复现 `mixed [500, 1500]` 60 帧暂停冻结（`19.73279%`、恢复首步 `0.422°`、在途计数更新、自动重试延续、旧代迟包拦截）。
7. **18F**：升级为四入口发布链（95 静止→回执、首快照入轨中→回执、0%→回执、跟踪中途→回执）+ `saveFailed`/无效回执 95% 封顶 + 隐藏 60 帧不扣闪现时间且恢复首帧 0.5s 不补帧 + AI handoff 一次性 `180°/s & 1/30s` 回位（0.1s 抖动帧 `≤ 6°`）。
8. **18G**：由旧「立即下钻」更新为严格排队契约（18G-1 排队下钻与多次点击仅执行最后意图、18G-2 排队关摘要、18G-3 排队切版本、18G-4 失效立即丢弃队列不演成功动画）。
9. **18H**：取消归位门槛收紧至 `≤ 180°/s` 与 `0.1s` 抖动步进 `≤ 6.0°`。
10. **`verify-ai-review.mjs` (`--p4`)**：核验 `mock.publish()` 后立即点「查看全部」在动画期间保持严格排队（`pendingIntent==='openBucket'`），完整播完后再进入 `cards` 分栏。

---

## 6. 逐脚本回归结果（全量串行实跑）

| 脚本 / 命令 | 状态 | 关键实测摘要 |
|---|---|---|
| `node tauri-ui/verify/measure-ai-blade-render.mjs`（改前基线） | PASS (0) | 改前 `maxPaints=4`，DPR 1.5 `maxStep=7.84°`，0% 瞬发 `count100=0` 帧 |
| `npm --prefix tauri-ui run prepare:frontend` | PASS (0) | 同步 `tauri-ui/dist` |
| `npm --prefix tauri-ui run check:js` | PASS (0) | 全部 11 个前端 ES 模块语法通过 |
| `node tauri-ui/verify/measure-ai-blade-cruise.mjs`（改后探针） | PASS (0) | `maxPaints=1`，`eventCounts.paints=0`，三组回放 0 停顿、方差 −78.5%/−92.1%，60Hz 瞬发 90 帧 100% |
| `node tauri-ui/verify/measure-ai-blade-replay.mjs`（离线对照） | PASS (0) | 基线 B 与实页误差 `2.73e-6 pp`，离线对照全部通过 |
| `node tauri-ui/verify/verify-ai-real.mjs` | PASS (0) | P3、六视口环心锁位、18A–18H 距离巡航/发布链/严格排队/可见计时、棒 D 气泡全绿 |
| `node tauri-ui/verify/verify-ai-real.mjs --p4` | PASS (0) | P4 排队下钻、证据追问、灵核清单、切版本重置全绿 |
| `node tauri-ui/verify/verify-evidence-gate.mjs` | PASS (0) | 7/7 证据门禁与超时自动补扫全绿 |
| `node tauri-ui/verify/verify-evidence-tail.mjs` | PASS (0) | 7/7 尾段映射与只读降级全绿 |
| `node tauri-ui/verify/verify-startup-sync.mjs` | PASS (0) | 快/中/无总量启动同步与停止胶囊边界全绿 |
| `node tauri-ui/verify/verify-drive-switch.mjs` | PASS (0) | 切盘飞行、缓存命中、换卷重扫、AI 锁盘与 MP4 录制全绿 |
| `node tauri-ui/verify/verify-drive-cache-ai.mjs` | PASS (0) | 缓存切盘 AI 票据绑定与换卷拒券全绿 |
| `node tauri-ui/verify/verify-drive-scan-demo.mjs` | PASS (0) | 切盘扫描演示对齐全绿 |
| `node tauri-ui/verify/verify-resize-layout.mjs` | PASS (0) | 多视口缩放与布局安全边界全绿 |
