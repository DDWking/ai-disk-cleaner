# 证据等待期进度尾段映射 + 证据失败终态处置（棒 2 实施报告）

## 1. 目标与基线

以棒 1（`tauri-ui/verify/ai-evidence-gate.md`）已落地的证据双门槛、只读回读命令 `get_scan_evidence_status` 与单一数据源 `realScan.state.evidence` 为基线，本棒在不改动后端契约、不动 `js/demo/` 原型、不动冻结引擎与 `750_000 / 36MiB` 上限的前提下，落地两项已拍板决策：

1. **决策 6（进度尾段映射）**：总进度 = 容量段 `0–90%` + 整理证据段 `90–100%`。容量真实完成时总进度仅到 `90%`；证据 `pending` 时限速渐近爬向 `99%`、永不提前 `100%`；同轮证据 `ready` 后经短时 catchup 补满 `360° / 100%` 同帧进 morph。无分母（indeterminate）全程零假 `%` 且弧线服从同一映射；快照秒回且已 `ready` 保持 `minAnimDuration = 1.0s` / `fastAnimTarget = 1.15s` 预算。
2. **决策 5 修订版（失败终态与自动补扫一次）**：容量已出但证据 `failed / timeout` 时，`reason === 'truncated'` 直接进首页只读容量终态（保留完整五类彩环与总量数字、锁死「开始 AI 分析」点击零请求、手动按钮只留「重新扫描」）；其余 `failed` 及 `timeout` 自动执行一次同盘完整重扫（活人话提示，禁止出现「补建索引」），每轮原始扫描最多自动补扫一次防循环；自动补扫再失败进入只读容量终态；手动点击「重新扫描」开启全新一轮并重新获得一次自动补扫机会；停止自动补扫走既有 `stopped` 出口。

---

## 2. 进度尾段映射常量与公式

### 2.1 `STARTUP_MOTION` 命名常量（`tauri-ui/js/flow.js`）

| 常量名 | 值 | 含义 |
| --- | --- | --- |
| `capacityProgressCap` | `0.90` | 容量段总进度上限（容量 `0..100%` 映射到总进度 `0..90%`） |
| `mftActiveProgressCap` | `0.90` | 确定性 MFT 活跃上限（原 `0.99` 改为容量段上限 `0.90`，容量满时总进度精确 = `90%`） |
| `evidenceCreepCap` | `0.99` | 整理证据 `pending` 等待期渐近爬升上限（永不 `>= 1.00`） |
| `evidenceCreepTau` | `3.2` s | `90% → 99%` 指数限速爬升时间常数 |
| `evidenceCreepMaxRatePerSec` | `0.032` /s | 整理证据段最大推进速率上限（约 `3.2%/s`） |
| `evidenceReadyCatchupMin` | `0.14` s | 同轮 `ready` 后 `90–99% → 100%` 补满最短时长 |
| `evidenceReadyCatchupMax` | `0.36` s | 同轮 `ready` 后 `90–99% → 100%` 补满最长时长 |
| `indeterminateSweepTau` | `1.25` s | 无分母（indeterminate）扫描弧线渐近逼近 `90%` 的时间常数 |
| `indeterminateSweepGamma` | `1.35` | 无分母扫描弧线起步平滑指数（`u=0` 处 `C¹` 零初速起步） |
| `minAnimDuration` | `1.0` s | 启动扫圈最短真实时长（保持不变） |
| `fastAnimTarget` | `1.15` s | 快照秒回目标扫圈总时长（保持不变） |

### 2.2 单一进度数据源与映射公式

弧线终点角 `revealFrontDeg` 与圆心百分比文本 `percent` 仍严格同源于拨片转角 `s.headDeg`：

- `progress = progressFromTurnDeg(headDeg) = clamp01((headDeg - SPLASH_START_TURN) / (360 - SPLASH_START_TURN))`
- `turnDegFromProgress(p) = p <= 0 ? 0 : SPLASH_START_TURN + p * (360 - SPLASH_START_TURN)`
- `CAP_END_DEG = turnDegFromProgress(0.90) ≈ 327.605°`
- `CREEP_CAP_DEG = turnDegFromProgress(0.99) ≈ 356.760°`
- `percent = progress >= 1 - 1e-9 ? 100 : Math.min(99, Math.floor(progress * 100 + 1e-9))`

**各阶段推进公式**：

1. **确定性 MFT 扫描中（`!s.indeterminate && !s.terminal`）**：
   - `mappedProgress = Math.min(0.90, (mftDone / mftTotal) * 0.90)`
   - `targetDeg = max(headDeg, turnDegFromProgress(mappedProgress))`
   - 典型档位收敛值：`25% → 22.5% (22%)`、`63% → 56.7% (56%)`、`100% → 90.0% (90%)`，`badgeAlpha = progressBadge`，弧与显示 `%` 偏差恒为 `0`。
2. **无分母扫描中（`s.indeterminate && !s.terminal`）**：
   - `u = max(0, vt - initialHold)`
   - `asymDeg = CAP_END_DEG * (1 - exp(-(u / 1.25)^1.35))`
   - `headDeg = min(CAP_END_DEG - 1e-4, max(prevHead, asymDeg))`
   - `badgeAlpha = 0`（零假 `%`，字幕仅报 `已访问 N 项`）。
3. **容量完成且证据 `pending`（`cap` 补到 `90%` → `preparing` 限速爬向 `99%`）**：
   - 若 `headDeg < CAP_END_DEG`，先以 C² 平滑速率计划补至 `CAP_END_DEG (90%)` 再切入 `phase = 'preparing'`；
   - `preparing` 期间：`remaining = max(0, CREEP_CAP_DEG - headDeg)`，`desiredOmega = min(maxStepDeg, remaining / 3.2)`，经 `rateSmoothTau` 平滑后推进 `headDeg = min(CREEP_CAP_DEG, headDeg + orbitOmega * dt)`；
   - 实测爬升轨迹：`1.0s ≈ 92.39%`、`3.0s ≈ 95.50%`、`6.0s ≈ 97.65%`、`8.5s ≈ 98.39%`，始终 `< 100%`；
   - 无分母在 `cap` 与 `preparing` 期间继续保持 `badgeAlpha = 0`（零假 `%`）。
4. **同轮证据 `ready` 补满落定（`prepareReadyCatchup`）**：
   - 从当前 `headDeg`（`90–99%` 或 `cap` 途中）经 `makeSmoothRatePlan` 在 `0.14–0.36s` 内（早完成则对齐 `fastAnimTarget = 1.15s` / `minAnimDuration = 1.0s`）补满到 `360° / 100%` 并同帧调用 `enterStartupMorph(s, false)`；
   - 快照秒回（`0.05s` 内容量完成且 `ready` 已到）：沿既有 demo `sweep` 曲线在 `~1.15s` 播完进 morph，不破 `minAnimDuration = 1.0s` 与 `fastAnimTarget = 1.15s`。

### 2.3 `verify-startup-sync.mjs` 期望值变更说明

| 断言项 | 变更情况 | 说明 |
| --- | --- | --- |
| `速率2` 动态跟踪目标 | `curMftRatio` → `curMftRatio * 0.90` | 随决策 6 容量段 `0–90%` 映射更新；滞后阈值 `< 6%` **未放宽**（实测 `2.5%`） |
| `速率2` 稳态收敛档位 | `[25, 50, 65, 75]` 目标改为 `mftPct * 0.90` 并新增 `100 → 90.0%` | 误差容忍 `<= 0.5%` **未放宽**（实测全档 `0.00%`）；`deltaArcVsText === 0` **未变** |
| `速率1` 快照秒回 | **零变更** | `1.0s <= morphAt <= 1.35s`（实测 `1.15s`）、`maxAbsDelta === 0`、`100%` 同帧进 morph |
| `速率3` 无总量扫描 | **零变更** | `fakePercentFramesWhileScanning === 0`、字幕无 `%`、`postCompleteMaxAbsDelta === 0` |
| `问题2a/2b/2c` | **零变更** | 常规 splash 无停止条、出错重试出口、首页重扫停止条与 AI 暂停条全部保持原断言 |

---

## 3. 自动补扫状态机与防循环设计

### 3.1 显式状态字段（`realScan.state.autoRebuild`）

定义于 `tauri-ui/js/flow.js::createRealScanController()`，并透出至 `window.__dashao.getState().scan.autoRebuild`：

```js
autoRebuild: {
  roundSeq: 0,         // 原始/手动扫描轮次（仅非自动补扫的 beginScan 递增）
  root: '',            // 归一化盘符/根路径
  attempted: false,    // 本轮是否已尝试过自动补扫（true 后禁止再次自动触发）
  active: false,       // 当前扫描是否正处于自动补扫执行中
  triggerReason: null, // 触发自动补扫的失败原因（如 'missing_index' / 'timeout'）
  parentScanId: 0,     // 触发补扫的原 scanId
  rebuildScanId: 0,    // 自动补扫分配到的新 scanId
  count: 0,            // 会话累计自动补扫次数
}
```

### 3.2 失败分流状态机

```text
[扫描中 scanId=k]
  ├──(scan-cancelled / scan-error)──────────────────────▶ [stopped / error 既有出口] (autoRebuild.active=false)
  └──(scan-complete)──▶ [容量90% + 证据门禁/只读轮询]
                          ├──(同轮 ready)───────────────▶ [补满 100% → morph → 首页 scanComplete]
                          ├──(failed && reason==='truncated')
                          │       └─────────────────────▶ [零补扫 → morph(partial) → 首页只读容量终态]
                          └──(其余 failed 或 9s timeout)
                                  ├──(!autoRebuild.attempted)
                                  │     └─▶ [同步置 attempted=true, active=true, 重置进度与轮询]
                                  │         └─▶ start_scan(同盘) → [自动补扫 scanId=k+1]
                                  │               ├──(点击底部停止 → scan-cancelled)──▶ [既有 stopped 出口]
                                  │               ├──(补扫 complete + ready)──────────▶ [正常落定首页]
                                  │               └──(补扫再 failed / timeout)────────▶ [morph(partial) → 首页只读容量终态]
                                  └──(autoRebuild.attempted === true)
                                        └───────────────▶ [绝不循环 → morph(partial) → 首页只读容量终态]

[首页只读容量终态]
  └──(用户点击「重新扫描」)──▶ beginScan({ isAutoRebuild: false })
                              → roundSeq += 1, attempted = false, active = false（重新获得 1 次自动补扫机会）
```

---

## 4. 终态 UI 与全部文案清单

### 4.1 首页只读容量终态（`bubble.kind === 'evidenceFailed'`）

- **圆环与环心**：继续用已完成 `scan.complete` 载荷绘制完整 5 类彩色扇区（`buildRealArcs`）与真实总量读数（`fmt.num + fmt.unit`、`rootTitle · N 类`），绝不画成空环。
- **AI 入口锁死（双层防线）**：
  1. 气泡内「开始 AI 分析」按钮显式渲染为 `disabled: true` + 锁图标（`style: 'disabled', icon: 'lock'`）；点击该锁死按钮或停靠拨片仅触发轻脉冲与短句气泡/通知提示，**不调用 `ai_prepare` / `ai_start` / 模型请求**；
  2. `aiAnalysis.js::start()` 与 `prepare()` 在最前校验 `isEvidenceFailedForScan(scan)`，即使通过 `action('start')` 直接触发也**零 IPC / 零模型请求**且不误弹配置页。
- **手动动作**：气泡中可操作手动按钮仅保留「重新扫描」（`key: 'rescan', style: 'primaryBtn', icon: 'refresh'`）。
- **incomplete / skipped 口径统一**：
  - 左上 `warn` 行：`skipped > 0` 显示 `统计不完整 · {N} 项读不到，数字可能偏小`（保留可点详情卡）；`incomplete && skipped === 0` 显示 `统计不完整 · 已访问 {V} 项，数字可能不全`；
  - 气泡附行同步提示已访问项数与 `数字可能不全`，两处零矛盾。

### 4.2 全量新增/更新文案表（全量核验不含「补建索引」）

| 场景位置 | 文案 |
| --- | --- |
| 启动自动补扫字幕（扫描中 line1） | `容量出来啦，目录还没理齐，我再理一遍` |
| 启动自动补扫字幕（扫描中 line2） | 无分母：`已访问 {N} 项`；MFT：`已读取 {done} / {total} 项` |
| 启动自动补扫字幕（证据等待 line1 / line2） | `正在核对目录清单` / `核对完就进首页啦` |
| 自动补扫底部停止胶囊状态（`#scan-stop-status`） | `目录还没理齐，我再理一遍`（按钮：`停止` / `正在停止`） |
| 首页自动补扫进度气泡（`rescanRunning` line1） | `容量出来啦，目录还没理齐，我再理一遍` |
| 终态标题 & 锁死提示（`reason === 'truncated'`） | `目录太多装不下，AI 分析暂时帮不了你` |
| 终态标题 & 锁死提示（`reason === 'timeout'`） | `目录整理超时了，AI 分析暂时帮不了你` |
| 终态标题 & 锁死提示（其余失败原因） | `目录还没理齐，AI 分析暂时帮不了你` |
| 终态附行（`incomplete && skipped > 0`） | `已访问 {V} 项 · {S} 项读不到，数字可能不全` |
| 终态附行（`incomplete && skipped === 0`） | `已访问 {V} 项 · 统计不完整，数字可能不全` |
| 终态附行（完整容量载荷） | `容量数字已保留 · 已访问 {V} 项` |
| 终态按钮 | 可点主按钮：`重新扫描`；锁死按钮：`开始 AI 分析`（带锁图标，`disabled: true`） |
| 证据 pending 时误点 AI（`aiAnalysis.js`） | `目录还在整理中，请稍等一下再试` |

---

## 5. 首页手动重扫现状差距与棒 3 复用点

### 5.1 首页手动重扫（非启动路径）现状差距

- **已在本棒闭环**：
  - 启动失败进首页的只读容量终态渲染与锁死 AI 入口已完整闭环；
  - 手动点击「重新扫描」会通过 `triggerRealScan(..., { isAutoRebuild: false })` 重置 `autoRebuild.attempted = false` 并递增 `roundSeq`，新轮次若再次发生可补扫的证据失败，非切盘态的 `checkNonStartupEvidenceTimeout()` 已能遵守每轮一次自动补扫并在二次失败后落入同一套只读容量终态。
- **本棒按范围红线刻意未改（留待棒 3）**：
  - 首页重扫与切盘扫新盘目前在 `scan-complete` 后仍立即切换环面（无首页专属 `90–99%` 进度尾段与 `preparing_evidence` 视觉停留态，未在 `driveSwitch.js` 落定门禁接入双门槛）；
  - 切盘扫描期间的切盘锁（规则 C）与已扫完盘命中缓存不重扫仍在 `driveSwitch.js` 旧调度逻辑，未在本棒改动。

### 5.2 供棒 3（切盘接线 / 规则 C 锁 / 缓存切回）直接复用点

1. `tauri-ui/js/flow.js`：
   - `STARTUP_MOTION.capacityProgressCap (0.90)` / `evidenceCreepCap (0.99)` / `evidenceCreepTau` / `evidenceCreepMaxRatePerSec`（切盘扫描进度尾段可直接共享同一组常量与映射语义）；
   - `realScan.canAutoRebuild(reason, root)`、`realScan.beginAutoRebuild(...)`、`realScan.finishAutoRebuild()` 与 `realScan.state.autoRebuild`（切盘触发新扫描时传入 `isAutoRebuild: false` 即可自动按盘重置每轮一次自动补扫配额）；
   - `evidenceFailedShortMessage(reason)` 与 `applyOverridesBase` 中的 `evidenceFailed` 只读容量终态气泡渲染（切盘目标盘若最终证据失败可直接复用同一终态视图，无需另写第二套 UI）。
2. `tauri-ui/js/aiAnalysis.js`：
   - `analysis.start()` / `prepare()` / `notifyEvidenceLocked(reason)` 已统一以 `isEvidenceFailedForScan(scan)` 阻断请求，切盘后自动对当前活动盘生效。
3. `tauri-ui/js/app.js`：
   - `triggerAutoRebuild({ root, reason, parentScanId })` 已按 `root` 与 `realScan.canAutoRebuild` 封装，棒 3 在切盘门禁失败分流处可直接调用。

---

## 6. 改动文件清单

- **前端（已通过 `npm run prepare:frontend` 同步至 `tauri-ui/dist/`）**：
  - `tauri-ui/js/flow.js`：新增 `STARTUP_MOTION` 尾段映射常量与 `0–90–99–100%` 映射（MFT / indeterminate / pending creep / ready catchup / 快照秒回）；新增 `evidenceFailedShortMessage`、`realScan.state.autoRebuild` 防循环状态机与只读容量终态 `evidenceFailed` 气泡 + `incomplete` 统一 `warn` 行 + 锁死 AI 按钮拦截；新增 `resetStartupForAutoRebuild` 与自动补扫活人话字幕。
  - `tauri-ui/js/aiAnalysis.js`：在 `start()` 与 `prepare()` 最前以 `isEvidenceFailedForScan` 阻断 `ai_prepare` / 模型请求，新增 `notifyEvidenceLocked`。
  - `tauri-ui/js/app.js`：接入 `triggerAutoRebuild` / `dispatchStartScan`、手动重扫重置自动补扫轮次、自动补扫期底部停止胶囊活人话显示与点击停止放行、`checkNonStartupEvidenceTimeout` 非切盘失败分流。
  - `tauri-ui/style.css`：将 splash 隐藏停止胶囊规则细化为 `body[data-startup-stage="splash"]:not([data-auto-rebuild="1"]) .scan-stop-bar`，常规 splash 仍严格隐藏、自动补扫期放行底部停止。
- **验证脚本**：
  - `tauri-ui/verify/verify-evidence-tail.mjs`（新增）：7 组棒 2 专项离线 CDP 验收场景（①–⑦ + 快照秒回 + 禁词「补建索引」检查）。
  - `tauri-ui/verify/verify-evidence-gate.mjs`：适配棒 2 的 `ready` 短补满 catchup（场景 ②③）与首轮超时自动补扫一次（场景 ⑤），未放宽任何既有门禁断言。
  - `tauri-ui/verify/verify-startup-sync.mjs`：仅更新速率 2 的 MFT 目标映射期望值（`× 0.90`，并增加 `100% → 90%` 检查），其余断言强度零放宽。
- **后端（`tauri-ui/src-tauri/`）与 Demo 原型（`tauri-ui/js/demo/`）**：**零改动**。

---

## 7. 实跑验证结果与存量失败对比（串行执行）

| 检查项 | 改动前基线 | 改动后结果 | 说明 |
| --- | --- | --- | --- |
| `npm run prepare:frontend` + `npm run check:js` + `node --check`（3 个验收脚本） | 通过（exit 0） | **通过（exit 0）** | `dist/` 已同步，全部前端模块与脚本语法零错 |
| `node verify/verify-evidence-tail.mjs`（新增） | — | **7/7 PASS（exit 0）** | ①MFT 三档（25/63/100%→22.5/56.7/90%, Δ=0）；②pending 爬升 92.39→98.39% 不到 100、ready 0.15s 补满 100 进 morph、快照 1.155s；③indeterminate 扫描/整理期 0 帧假 %；④`missing_index` 自动补扫 1 次后 `ready` 落定；⑤`truncated` 零补扫直达只读终态、5 类环与 0.6 GB 保留、点 AI 零 `ai_prepare`/零 `ai_start`；⑥自动补扫再失败不循环，点重扫开新轮再获 1 次自动机会；⑦停止自动补扫走 `rescanStopped`；报告见 `verify/evidence-tail-verify-report.json` |
| `node verify/verify-evidence-gate.mjs` | 7/7 PASS（exit 0） | **7/7 PASS（exit 0）** | 与棒 1 全部门禁场景衔接通过，报告见 `verify/evidence-gate-verify-report.json` |
| `node verify/verify-startup-sync.mjs` | 6/6 PASS（exit 0） | **6/6 PASS（exit 0）** | 速率 1 `morphAt=1.15s`（Δ=0）；速率 2 稳态 25/50/65/75/100%→22.5/45/58.5/67.5/90%（Δ=0, 滞后 2.5%）；速率 3 零假 %；问题 2a/2b/2c 全过 |
| `node verify/verify-ai-real.mjs` | PASS（exit 0） | **PASS（exit 0）** | P3 全量通过 |
| `node verify/verify-ai-real.mjs --p4` | PASS（exit 0） | **PASS（exit 0）** | P4 全量通过 |
| `node verify/verify-drive-scan-demo.mjs` | PASS（exit 0） | **PASS（exit 0）** | Demo 原型未触碰，6 场景全过 |
| `cargo test --lib`（`tauri-ui/src-tauri`） | 45 passed, 0 failed | **45 passed, 0 failed（exit 0）** | 后端零改动，全量单测通过 |
| `node verify/verify-browser.mjs`（存量） | exit 1：`keyLen should be 4 got 0` (L294)；5 帧金标 diff = 0 | **exit 1（完全一致）**；5 帧金标 diff 仍为 **0** | 原生 `<input>` 配置栏导致的存量失败，未触碰 |
| `node verify/verify-startup-demo-match.mjs`（存量） | exit 1：`tick 25%` (L472)，`diffOutsideCaption=984010`, `diffLogoBox=82357` | **exit 1（同位置 L472）**，`diffOutsideCaption=988377`, `diffLogoBox=86724` | 存量透明窗与金标底色对比失败；`diffLogoBox` 增加系无分母弧线按决策 6 改映射至 `0–90%` 所致（预期变化），未触碰脚本 |
| `node verify/verify-sync-adapter.mjs`（存量） | exit 1：`splash must be isolated` (L381)；7 帧金标 diff = 0 | **exit 1（完全一致）**；7 帧金标 diff 仍为 **0** | 存量失败位置与报错完全一致，classic 金标 diff 严格保持 0 |
