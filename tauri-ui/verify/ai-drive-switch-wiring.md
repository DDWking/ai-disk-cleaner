# 真实端切盘扫描接线（棒 3 实施报告）

## 1. 目标与已拍板决策落实

以棒 1（`tauri-ui/verify/ai-evidence-gate.md`）的证据双门槛/只读回读/单一数据源谓词与棒 2（`tauri-ui/verify/ai-evidence-tail.md`）的 `90/99/100` 尾段进度映射、自动补扫一次与只读容量终态为基线，本棒将已验收的 Demo 原型（`tauri-ui/js/demo/driveScanDemo.js`，零改动）切盘行为完整移植到真实端：

1. **决策 1（切盘才扫新盘）**：启动仅扫系统盘；切盘起飞阶段不提前发 `start_scan`，飞行落位后仅在未命中缓存或换卷时发 `start_scan`，不做双盘后台并行。
2. **规则 C / 决策 4（扫描与整理证据锁切盘）**：磁盘扫描中（含棒 2 自动补扫）与整理证据中（`preparing`，含自动补扫整理期）禁止切盘——左上盘芯片呈 `pipA = 0.58` 淡态不可点、点击返回 `false` 零副作用；底部「停止」保持可用作逃生口，停止后立即解锁可切。`idle` / `settling`（前提：证据已 `ready`）/ `stopped` / `evidence_failed` / `error` / `flying`（反点接续）均允许切盘。
3. **决策 8（AI 锁切盘）**：仅通过只读谓词 `analysis.isSessionActive()` 接入统一切盘门禁（不改动 AI 会话自身结束状态语义）——AI 会话 `launching` / 运行中 / 暂停未取消 / 未完成态均锁切盘；`published` / `cancelled` / `invalidated` 终态走完后自动解锁。
4. **决策 9（缓存切回 + 换卷失效）**：命中同卷有效缓存（`ready` 或只读 `evidence_failed` 终态）直接 0.72s 飞行并落定回显，**零 `start_scan`**，随缓存轮次恢复证据态；检测到卷序列号变化或用户手动「重新扫描」时失效重扫。
5. **芯片与环心统一口径**：左上芯片标题「`切换到 {盘符} {标签}`」（`drive.letter` 含冒号，如「`切换到 D: 新加卷`」），副行「`已扫完 · {容量}`」或「`未扫描 · 点击扫描`」；环心始终明确标示当前盘（`当前磁盘` / `当前 {盘符} {标签}`），消除 C/D 混读。

---

## 2. 切盘门禁谓词表（单一入口）

单一入口：`tauri-ui/js/flow.js::evaluateDriveSwitchGate(...)`（由 `tauri-ui/js/app.js::getDriveSwitchGate()` 统一封装并喂给 `interactionHooks().canSwitchDrive`、`switchRealDrive()`、`viewHookForCurrentMode()` 与 `hover.js` `pipAvailable`）。

| 锁定来源（`lockReason`） | 触发条件（门禁关闭：`allowed = false`） | 视觉与点击表现 | 解锁条件（恢复 `allowed = true`） |
| --- | --- | --- | --- |
| 1. **启动期未就绪**（`startup`） | `flow.state.startup != null`（含 `sweep` / `preparing` / `morph` 及 `pipReady === false`） | 启动期无交互芯片或仍在展开过渡；点击芯片零反应 | 启动展开完成进入首页（`flow.state.startup === null`）且 `rawDrives.length >= 2` |
| 2. **磁盘扫描中**（`scanning`） | `realScan.state.active && (realScan.state.status === 'scanning' \|\| realScan.state.autoRebuild?.active)`（涵盖冷切扫新盘、手动重扫、棒 2 自动补扫扫描段） | 芯片整体淡态 `pipA = 0.58`（含 `stage.js` 泊位小圆环同比例淡化）、禁用悬浮浮起与 `pointer` 光标；点击芯片与直接调用 `switchDrive()` 零副作用；底部「停止」保持可用 | 扫描停止（`stopped`）、出错（`error`），或容量完成且同轮证据走完进入可切换终态（`ready` 含 `settling` / 只读 `evidence_failed`） |
| 3. **整理证据中**（`preparing`） | `isScanPreparingEvidence(realScan.state)` 即 `status === 'complete' && evidence.status === 'pending'`（含自动补扫整理段） | 同上：`pipA = 0.58` 淡态锁定、点击芯片零反应；底部「停止」胶囊显示「整理中」或自动补扫活人话文案并保持可点 | 同轮证据 `ready`（立即解锁，包括 0.38s `settling` 期间）、不可补扫/二次失败进入只读 `evidence_failed` 终态、或点击底部「停止」调用 `stopPreparing()` 进入 `stopped` |
| 4. **AI 会话未结束**（`ai_active`） | `analysis.isSessionActive() === true`（`session.launching === true` 或 `session.job && !['published','cancelled','invalidated'].includes(session.job.phase)`，覆盖 `preparing`/`running`/`refining`/`saving`/`pausing`/`paused`/`incomplete`/`saveFailed`） | 同上：`pipA = 0.58` 淡态锁定、点击芯片与 `switchDrive()` 零反应，AI 会话状态零扰动 | AI 发布完成（`published`，`session.job` 置空）、取消（`cancelled`）或失效终态（`invalidated`）走完后解锁 |
| *辅助保护*（`settings` / `unavailable`） | 设置页打开中，或非 Tauri 桌面 / 固定盘数量 `< 2` | 设置页覆盖或单盘无切盘芯片 | 关闭设置页 / 检测到 `>= 2` 块固定盘 |

- **放行态特例**：
  - `driveSwitch.phase === 'flying'`：飞行期间尚未发起新盘 `start_scan`，门禁保持放行，支持飞行中反点 / 多次快速连点无缝接续（`maxJumpPx < 1.5`）。
  - `driveSwitch.phase === 'settling'`（`settleKind === 'complete'`）：仅在 `isCapacityAndEvidenceReady` 为真且缓存已落库后进入，门禁放行；中途切盘保留该盘完整缓存。

---

## 3. 缓存键定义与换卷失效机制

### 3.1 后端卷身份字段（最小增量）

- `tauri-ui/src-tauri/src/drives.rs`：`DriveInfo` 新增可选字段 `volume_serial: Option<String>`（`serde(rename_all = "camelCase", skip_serializing_if = "Option::is_none")` → JSON 字段 `"volumeSerial"`）。
- 数据来源：复用现有 `GetVolumeInformationW` 调用的第 4 参数 `lpVolumeSerialNumber`，非零格式化为 8 位大写十六进制（如 `"1A2B3C4D"`），为 0 或读取失败返回 `None`；**零新增路径导出面、零新增 Win32 导入、零新增 Tauri 命令权限**。
- `tauri-ui/js/bridge.js::normalizeDrive` 透传 `volumeSerial`（兼容 `volume_serial`/`volumeId`/`volumeGuid`）。

### 3.2 前端缓存键与命中条件

定义于 `tauri-ui/js/flow.js`：

```js
volumeIdentity = drive.volumeSerial
  ? `serial:${drive.volumeSerial.toUpperCase()}`
  : (drive.totalBytes > 0 ? `fallback:${drive.totalBytes}:${drive.label}` : 'unknown');

cacheKey = `${normRoot(root)}::${volumeIdentity}`;
```

- **入库时机**：仅当扫描达到可复用终态时写入 `realScan.state.cacheByRoot`：
  1. `settledKind = 'ready'`：同轮 `scan-complete` + 同轮 `evidence.status === 'ready'`；
  2. `settledKind = 'evidence_failed'`：同轮 `scan-complete` + 同轮 `evidence.status === 'failed'` 且已完成棒 2 失败分流（`reason === 'truncated'` 或自动补扫二次失败，即只读容量终态）。
  - 扫描中、`preparing`、`stopped`、`error` 绝不写入有效缓存。
- **命中条件**（`realScan.getValidDriveCache(drive)`）：
  1. `normRoot(drive.root)` 存在完整 `record`（含 `categories`）；
  2. `settledKind === 'ready'`（`evidenceReady === true`）**或** `settledKind === 'evidence_failed'`（非 `cancelled_or_invalidated`）；
  3. 卷身份未变（`entry.volumeIdentity === resolveDriveVolumeIdentity(drive)`）。
- **换卷检测**：切盘起飞时并发执行只读 `fetchRealDrives()` 刷新盘卷信息并调用 `driveSwitch.updateFreshDrives()`；飞行落位（`finishFlight`）用最新 `volumeSerial` 校验缓存，失配时立即 `invalidateCache(root)` 并触发新盘 `start_scan`。
- **只读终态恢复保护**：`restoreFromCache` 恢复 `evidence_failed` 缓存时将 `autoRebuild.attempted = true`，避免切回只读容量盘时误触发自动补扫；手动点击「重新扫描」调用 `beginScan({ isAutoRebuild: false })` 重置配额。

---

## 4. Demo 原型（`driveScanDemo.js`）→ 真实端实现对照表

| Demo 状态机（`js/demo/driveScanDemo.js`） | 真实端实现落点 | 关键参数/视觉一致性 | 有意差异与原因 |
| --- | --- | --- | --- |
| `startup_splash` → `startup_preparing_evidence` → `startup_wake` → `idle(C:)` | `flow.js::syncStartup` + `app.js::syncEvidencePolling`（棒 1/棒 2 既成基线） | 启动仅扫系统盘；双门槛落定；`minAnimDuration=1.0s` | 真实端采用棒 2 `0–90–99–100%` 尾段映射与 600ms 只读回读兜底 + 9s 超时，而非 Demo 固定 0.48s 演示停留 |
| `switching`（0.72s 双环 3D 轨道飞行 + 飞行中反点无跳变） | `driveSwitch.js::beginSwitch` / `update` / `applyOverrides`（`phase === 'flying'`） | 完全同源参数：`swap=0.72s`、`inOutCubic`、`yaw=±34°`、`bulge=0.16`、`PIP.s=0.065`、`pipCrossfade [0.35..0.65]`、未扫盘灰环 `#d8d3c8`、反点 `maxJumpPx < 1.5` | 真实端在 0.72s 飞行期间并发调用只读 `list_drives` 刷新卷序列号（支持换卷检测）与 3+ 盘循环切换，且绝不在飞行中发 `start_scan` |
| `idle`（缓存命中切回不重扫） | `driveSwitch.js::finishFlight` → `realScan.restoreFromCache(drive)` | 零 `start_scan`、携带缓存 5 类彩环飞行落定、恢复 `evidenceReady`、`ovLabelC` 延续 `[0.62..0.97s]` 滑入 | 真实端额外支持「卷序列号换卷失效」与「只读 `evidence_failed` 缓存回显不重扫」（决策 9） |
| `scanning`（新盘扫描中，锁切盘 + 底部停止逃生口） | `driveSwitch.js::finishFlight` → `app.js::startDriveSwitchScan` → `realScan`（`status === 'scanning'`）+ `app.js::syncStopOverlay` | 落位后才扫新盘；芯片 `pipA=0.58` 锁定、点芯片零副作用；底部 HTML 停止胶囊可用 | 真实端为事件驱动（`scan-progress` MFT 映射 `0–90%` / 目录无分母零假 `%`），并增加 `0.24s` 灰环溶解交接避免视觉硬切 |
| `preparing_evidence`（容量完等待同轮证据，锁切盘 + 底部停止可用） | `flow.js::isScanPreparingEvidence` + `realScan.update/applyOverridesBase` + `app.js::syncEvidencePolling` / `checkNonStartupEvidenceTimeout` | 锁切盘（`pipA=0.58`）、右上固定进度气泡（`正在整理扫描证据`）、不显示外圈标签与完成气泡、底部「停止」可用（`stopPreparing()`） | 真实端复用棒 2 `90→99%` 限速爬升（永不提前 `100%`，无分母零假 `%`）、600ms 只读回读轮询与 9s 超时；Demo 仅停 0.6s 演示弧停 100% |
| `settling`（0.38s 扇区变形 + 数字滚动 + 允许中途切盘保留缓存） | `driveSwitch.js::startCompleteSettle`（`phase === 'settling', settleKind === 'complete'`） | `settleDuration=0.38s`、`inOutCubic` 扇区变形与中心数字滚动、允许中途切盘且保留已完成缓存 | 真实端仅在 `isCapacityAndEvidenceReady` 成立且为切盘目标轮次（`awaitingDriveSettleRoot`）时触发，避免干扰独立手动 `startScan()`（如 `verify-ai-real.mjs`） |
| `stopped`（停止后停靠重扫、解锁切盘、废止旧 `scanId`） | `realScan.onCancelled` / `realScan.stopPreparing` + `app.js::triggerStopScan` | 停靠 `rescanStopped` 气泡、解锁切盘、旧盘迟到事件按 `scanId + root` 100% 丢弃 | 真实端同时支持在 `scanning` 与 `preparing` 两个阶段点击底部「停止」 |
| `evidence_failed`（证据失败终态、不假装就绪、解锁切盘） | `flow.js::applyOverridesBase`（`bubble.kind === 'evidenceFailed'`）+ `app.js::checkNonStartupEvidenceTimeout` / `triggerAutoRebuild` | 解锁切盘、不假装证据就绪、AI 不可触发 | 按棒 2 决策 5 修订版：`truncated` 零补扫直达只读容量终态（保留 5 类环+总量、锁死 AI、仅留「重新扫描」、禁止出现「补建索引」）；其余失败原因自动补扫恰好 1 次后再落只读终态，而非 Demo 的「补建索引」按钮 |
| *（Demo 无 AI 会话）* | `aiAnalysis.js::isSessionActive()` → `app.js::getDriveSwitchGate()` | 复用同一 `pipA=0.58` 锁定画法与点击零反应 | 落实决策 8：AI 运行中/暂停未取消前锁切盘，发布/取消/失效后解锁 |

---

## 5. 改动文件清单

- **后端（Rust / Tauri）**：
  - `tauri-ui/src-tauri/src/drives.rs`：`DriveInfo` 新增可选 `volume_serial`（`GetVolumeInformationW` 32 位卷序列号），新增 `format_volume_serial` 与 3 个单测。
  - `tauri-ui/src-tauri/src/ai_analysis.rs`：测试夹具 `DriveInfo` 补齐 `volume_serial: None`。
- **前端（JS，已通过 `npm run prepare:frontend` 同步至 `tauri-ui/dist/`）**：
  - `tauri-ui/js/bridge.js`：`normalizeDrive` 透传 `volumeSerial`。
  - `tauri-ui/js/flow.js`：导出 `isScanPreparingEvidence`、`resolveDriveVolumeIdentity`、`buildDriveCacheKey`、`evaluateDriveSwitchGate`、`formatPipChipLabel`；升级 `realScan` 缓存键/只读回显/换卷失效/`stopPreparing`/90–99% 尾段爬升/首页 `preparing` 视图/全事件 `scanId+root` 丢弃计数；统一 `handleClick` 与 `cursorStyleAt` 锁定零副作用门禁。
  - `tauri-ui/js/aiAnalysis.js`：新增只读 `isSessionActive()`（不改任何 AI 会话结束语义）。
  - `tauri-ui/js/driveSwitch.js`：改写为「落位后查缓存→未命中才扫新盘→双门槛 `isCapacityAndEvidenceReady` 才触发 0.38s `settling`」、飞行期全事件丢弃、缓存命中零 `start_scan`、中性灰未扫环、统一芯片文案与 `pipA = 0.58` 锁定态、修复同根旧 `scanId` 迟到 `scan-cancelled` 误清 `awaitingDriveSettleRoot` 的边界问题。
  - `tauri-ui/js/stage.js`：最小扩展 6 行——`S.pipLocked` 时同步按 `pipA` 淡化泊位小圆环 `S.specD`（纯 demo 模式零影响）。
  - `tauri-ui/js/app.js`：接入单一 `getDriveSwitchGate()`、落位发扫 `startDriveSwitchScan`、飞行期并发只读刷新盘卷身份 `refreshDrivesDuringSwitch`、支持 `preparing` 底部停止与 `scan-enhanced`/回读通知 `driveSwitch.onEvidenceResolved`、自动补扫保留 `awaitingDriveSettleRoot`、完善 `snapshot().topbar.pip` 与 `snapshot().driveSwitch` 遥测。
- **验证脚本**：
  - `tauri-ui/verify/verify-drive-switch.mjs`：升级覆盖全部 8 组必测场景 + 报错恢复 + 宽屏拉伸 + 金标对照 strip / 30fps MP4。
- **严守范围红线（零改动）**：
  - `tauri-ui/js/demo/**`（Demo 原型金标 diff = 0）、`tauri-ui/src-tauri/frozen-engine/**`（750_000/冻结引擎零改动）、不改 AI 会话语义/不改确认气泡/不删「重新识别」。

---

## 6. `verify-drive-switch.mjs` 新旧期望对照表

断言强度**零放宽**（保留零瞬移 `maxJumpPx < 1.5`、峰值 `|yaw|≈34°` / `s≈0.255`、数字滚动、旧事件屏蔽、最终状态收敛、零异常/零 console 错误，并新增缓存命中零 `start_scan`、芯片锁定零反应、尾段 90→99% 爬升、AI 门禁、自动补扫计数与零 AI 请求硬断言）。

| 场景 | 旧期望（棒 3 前旧语义） | 新期望（已拍板决策语义） | 变更原因 |
| --- | --- | --- | --- |
| 场景 A → **① 冷切未扫盘 + ③ 缓存切回** | 起飞即发 `start_scan` 并发暂存 `scan-complete`，落位直接 0.38s 落定且无 `scan-enhanced`；切回 C: 再次发 `start_scan` | 飞行期零 `start_scan`；落位无缓存才发 `start_scan` 进入 `scanning`（芯片 `pipA=0.58` 锁、点芯片零反应、MFT 50%→45%）；`scan-complete` 后先进 `preparing`（`90→99%` 爬升、芯片仍锁、错轮 `enhanced` 丢弃）；同轮 `enhanced(ready)` 后才 0.38s `settling` 落定；切回 C: 与再切回 D: **零 `start_scan`** 命中缓存并恢复 `evidenceReady` | 决策 1（落位才扫）+ 规则 C + 棒 1 双门槛 + 棒 2 尾段映射 + 决策 9（缓存切回） |
| 场景 B（慢扫落定） | 合并覆盖于 ① 与 ⑧b | 落位进实时 `scanning`（锁芯片）→ `scan-complete` 进 `preparing` → 同轮 `enhanced(ready)` 自动 0.38s `settling` 落定 | 统一并入双门槛状态机 |
| 场景 C → **② 扫描/整理中点停止解锁** | 扫描中允许直接点芯片切盘并吞掉旧 `scan-cancelled` | 扫描中与 `preparing` 中点芯片**零反应**（规则 C）；点击底部「停止」进入 `stopped` 解锁后才可切回系统盘 C:（零 `start_scan`），随后注入旧盘 5 类迟到事件（progress/complete/enhanced/cancelled/error）全部丢弃（`staleEventsDropped >= 4`） | 规则 C（决策 4）：扫描/整理锁切盘，底部停止作逃生口 |
| *新增* **④ 换卷后切回触发重扫** | 无 | `D:` 缓存于 `volumeSerial=2222BBBB` 后，mock `list_drives` 改 `volumeSerial=9999ZZZZ`；切回 `D:` 触发缓存失效并调用 `start_scan`（调用数 `+1`），落定新卷 `528.4 GB` | 决策 9（换卷检测） |
| *新增* **⑤ settling 中切盘保留缓存** | 无 | `D:` 进入 0.38s `settling(complete)` 中途点击芯片切回 `C:`，再切回 `D:` 命中保留缓存、**零 `start_scan`**、恢复 `412.6 GB` + `evidenceReady` | 规则 C（`settling` 放行并保留已完成缓存） |
| 场景 D/D2 → **⑥ 飞行中反点与三次快速连点** | 每次飞行中连点都立即发 `start_scan` 并校验零瞬移、旧事件丢弃 | 仍严校验 2 盘 `C→D→C→D` 与 3 盘 `C→D→E→C` 飞行中反点/连点零瞬移（`maxJumpPx < 1.5`，实测 `0`）与旧事件丢弃；因落位才扫，3 盘回到已缓存 `C:` 全程 `start_scan === 1`（零废扫描） | 决策 1 + 飞行反点无回归 |
| *新增* **⑦ AI 运行/暂停锁切盘** | 无 | AI `running` 与 `paused` 期间 `lockReason === 'ai_active'`、`pipA === 0.58`、点击芯片与 `switchDrive()` 零变化；`cancel` 后立即解锁并可切盘 | 决策 8（AI 锁门禁挂钩） |
| *新增* **⑧ 切盘新盘证据 failed 分流** | 无 | `truncated`：自动补扫 `0` 次、直达只读容量终态（5 类环+`412.6 GB`、`evidenceFailed` 气泡、点 AI 零 `ai_prepare`/零 `ai_start`）、解锁切盘且切走再切回零 `start_scan` 保持只读态；`missing_index`：自动补扫恰好 `1` 次、补扫期锁芯片、补扫 `ready` 后 0.38s `settling` 落定 | 棒 2 决策 5 修订版移植至切盘路径 |
| 场景 E（扫盘出错恢复） | 飞行中暂存 start_scan 报错，落位进 `scanError`，切回 C: 再扫 C: | 落位发 `start_scan` 报错进入 `scanError`（`--`、解锁切盘），切回 `C:` 走缓存命中（零 `start_scan`）恢复 `284.5 GB` | 决策 1 + 决策 9 |
| 场景 F（1360×620 宽屏贴边） | 贴边起飞 + 飞行中 complete | 贴边起飞（`pinnedPipLogicalX=-177.42`）+ 落位扫 D: + `complete` + `enhanced(ready)` 落定 `412.6 GB` | 棒 1 双门槛适配，几何断言零放宽 |

---

## 7. 实跑验证结果与存量失败对比（严格串行执行）

| 检查项 | 改动前基线 | 改动后结果 | 说明 |
| --- | --- | --- | --- |
| `npm run prepare:frontend` + `npm run check:js` | 通过（exit 0） | **通过（exit 0）** | `dist/` 已同步，全部前端 JS 模块语法零错 |
| `cargo test --lib`（`tauri-ui/src-tauri`） | 45 passed, 0 failed | **48 passed, 0 failed（exit 0）** | 新增 `drives::tests` 3 项卷序列号格式化/序列化/固定盘单测全部通过 |
| `node verify/verify-drive-switch.mjs`（更新） | 旧语义脚本 | **全部通过（exit 0）** | ①–⑧ + E + F + 30fps MP4（108 帧）全绿，0 异常/0 console 错误，报告见 `verify/driveanim-verify-report.json` |
| `node verify/verify-evidence-gate.mjs` | 7/7 PASS（exit 0） | **7/7 PASS（exit 0）** | 棒 1 双门槛与只读回读全绿 |
| `node verify/verify-evidence-tail.mjs` | 7/7 PASS（exit 0） | **7/7 PASS（exit 0）** | 棒 2 尾段映射/自动补扫/只读终态全绿 |
| `node verify/verify-startup-sync.mjs` | 6/6 PASS（exit 0） | **6/6 PASS（exit 0）** | 启动三档速率与首页停止/暂停条全绿 |
| `node verify/verify-ai-real.mjs` | PASS（exit 0） | **PASS（exit 0）** | P3 全量通过（AI 会话语义零改动） |
| `node verify/verify-ai-real.mjs --p4` | PASS（exit 0） | **PASS（exit 0）** | P4 全量通过 |
| `node verify/verify-drive-scan-demo.mjs` | 6/6 PASS（exit 0） | **6/6 PASS（exit 0）** | `js/demo/` 未触碰，金标 diff = 0 |
| `node verify/verify-browser.mjs`（存量失败） | exit 1：`keyLen should be 4 got 0` (L294)；5 帧金标 diff = 0 | **exit 1（完全一致）**；5 帧金标 diff 仍为 **0** | 原生 `<input>` 配置栏导致的存量失败，未触碰 |
| `node verify/verify-sync-adapter.mjs`（存量失败） | exit 1：`splash must be isolated` (L381)；7 帧金标 diff = 0 | **exit 1（完全一致）**；7 帧金标 diff 仍为 **0** | 存量失败位置与报错完全一致，classic 金标 diff 严格为 0 |
| `node verify/verify-startup-demo-match.mjs`（存量失败） | exit 1：`tick 25%` (L472)，`diffOutsideCaption=988377`, `diffLogoBox=86724` | **exit 1（逐像素完全一致）**，`diffOutsideCaption=988377`, `diffLogoBox=86724` | 与棒 2 基线数值逐字节一致，未触碰 |
