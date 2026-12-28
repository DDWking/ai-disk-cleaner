# 证据双门槛落定 + 只读状态回读兜底（棒 1 实施报告）

## 1. 背景与目标

- **根因**：后端 `ScanManager::register` 仅在引擎 `Update::Done` 时写入 `snapshot`/`evidence` 并随后发送 `scan-enhanced`，而容量完成（`scan-complete`）更早到达；旧前端 `flow.js::syncStartup` 仅依据 `scan.status === 'complete'` + 补完动画 + `minAnimDuration` 即执行 `enterStartupMorph`，完全未等待同轮证据就绪，且证据状态私存于 `aiAnalysis.js` 闭包，事件丢失后无法自愈。
- **本棒落地范围**：
  1. 后端新增只读状态回读命令 `get_scan_evidence_status(scanId)`（含 `build.rs` + `capabilities/default.json` 最小权限登记）。
  2. 前端将本轮证据状态收敛到唯一数据源 `realScan.state.evidence`（`flow.js`），`scan-enhanced` 与只读回读共用同一套 `scanId + root + generation` 核对规则，错轮丢弃。
  3. 启动落定门禁：`flow.js::syncStartup` 在容量完成后进入 `preparing` 等待，未拿到同轮 `ready` 前绝不 `enterStartupMorph`；同轮 `failed` 或等待超时（`9.0s`）按既有 `stopped/error` 交接路径（`enterStartupMorph(s, true)`）退出动画进入首页，并保留 `failed` 标志及原因分类。
  4. 受控只读轮询：仅在「真实 Tauri 模式 && 容量已完成 && 证据 `pending` && 处于允许等待的交互阶段」时以 `600ms` 间隔调用 `get_scan_evidence_status`，一旦 `ready`/`failed`/超时/切阶段/回 demo 立即停止；轮询绝不触发任何扫描或网络请求。
  5. 保持 `stopped`/`error` 出口原样立即退出，不改 90/99/100 进度尾段映射（棒 2）、不改失败终态新 UI / 自动补扫（棒 2）、不改 `driveSwitch.js` 调度行为（棒 3）、不动冻结引擎与 750_000 / 36MiB 上限。

---

## 2. 状态机

### 2.1 本轮证据状态机（`realScan.state.evidence.status`）

```text
[idle]
  │ beginScan({ scanId, root })
  ▼
[pending] ──(同轮 scan-enhanced / readback: ready, generation 单调)──▶ [ready]
  │                                                                       │
  ├──(同轮 scan-enhanced / readback: failed + reason)─────────────────────┼──▶ [failed]
  ├──(等待耗时 >= EVIDENCE_WAIT.timeoutSec = 9.0s)────────────────────────┘      ▲
  └──(scan-cancelled / scan-error: cancelled_or_invalidated)─────────────────────┘
                                                                          │
               (高代 generation 失效通知可从 ready 迁移至 failed) ─────────┘
```

**守恒与防退化规则**：
- `scanId <= 0` 或 `payload.scanId !== scan.scanId`：直接丢弃（错轮丢弃）。
- 双方 `root` 均非空且 `normRoot(payload.root) !== normRoot(scan.root)`：直接丢弃（错盘/错根丢弃）。
- 同轮已有 `generation > 0` 时，更小 `generation` 或 `ready/failed` 后的 `generation = 0` 包一律丢弃。
- `pending` 回包绝不覆写已确定的 `ready` / `failed`（防止在途回读请求晚于 `scan-enhanced` 返回造成状态倒退）。
- 已 `timeout` 或同代已 `failed` 的轮次，不被旧/同代 `ready` 翻转，直到新一轮 `beginScan()` 重置为 `pending`。

### 2.2 启动落定双门槛状态机（`flow.state.startup.phase`）

```text
[sweep] (首扫动画 / 容量完成后 catchup 补完)
  ├──(scan.status === 'stopped' | 'error')──────────────────────▶ [morph (partial=true)] ──▶ [home]
  ├──(complete && evidence === 'failed')────────────────────────▶ [morph (partial=true)] ──▶ [home (evidence.status='failed')]
  ├──(complete && animReady && age>=1.0s && evidence==='ready')─▶ [morph (partial=false)]──▶ [home (evidence.status='ready')]
  └──(complete && animReady && age>=1.0s && evidence==='pending')
        │
        ▼
[preparing] (字幕切至「正在整理扫描证据 / 核对索引完成后进入首页」，不改弧线/百分比口径)
  ├──(同轮 evidence === 'ready')────────────────────────────────▶ [morph (partial=false)]──▶ [home (evidence.status='ready')]
  ├──(同轮 evidence === 'failed')───────────────────────────────▶ [morph (partial=true)] ──▶ [home (evidence.status='failed')]
  ├──(等待耗时 >= 9.0s → 标记 evidence.reason='timeout')────────▶ [morph (partial=true)] ──▶ [home (evidence.reason='timeout')]
  └──(scan.status === 'stopped' | 'error')──────────────────────▶ [morph (partial=true)] ──▶ [home]
```

---

## 3. 后端只读回读命令契约

- **命令名**：`get_scan_evidence_status`（定义于 `tauri-ui/src-tauri/src/scan.rs`，注册于 `src/lib.rs`）
- **最小权限登记**：
  - `tauri-ui/src-tauri/build.rs`：`AppManifest::new().commands(&[..., "get_scan_evidence_status", ...])`
  - `tauri-ui/src-tauri/capabilities/default.json`：`permissions` 新增 `"allow-get-scan-evidence-status"`
- **请求参数**：`{ scanId: u64 }`（Rust 侧参数名 `scan_id: u64`）
- **只读承诺**：仅加锁读取 `ScanManager` 内存态（`current_id`、`generation`、`current_root`、`snapshot`、`snapshot_error_reason`、`cancel`）并检查 `snapshot.ready()`；**不触发扫描、不建索引、不访问磁盘、不发网络请求**。
- **返回结构（`ScanEvidenceStatusPayload`，camelCase JSON）**：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `scanId` | `number` | 回显请求的 `scanId` |
| `generation` | `number` | 当前轮代号；非当前/无效 `scanId` 时为 `0`（不泄露其他轮代号） |
| `root` | `string` | 与 `scan-enhanced` 同口径的扫描根标识；非当前/无效 `scanId` 时为 `""`（不新增子路径导出面） |
| `status` | `"pending" \| "ready" \| "failed"` | 机器可判定的证据登记状态 |
| `evidenceReady` | `boolean` | 与 `status === "ready"` 严格一致 |
| `reason` | `string \| null` | `failed` 时的原因分类；`pending`/`ready` 为 `null` |

- **失败原因分类枚举（`EvidenceFailureReason`，`snake_case`）**：
  - `truncated`：索引触发上限被截断（`snapshot.truncated == true`）
  - `missing_index`：缺少完整目录索引（`snapshot.index` 缺失或 `bridge::complete` 为 `false`）
  - `root_identity_mismatch`：扫描根身份无法核对或已变化（`stamp(root)` 不匹配）
  - `protection_read_failed`：保护/白名单/纠正记录读取失败（`Protections::read()` 返回 `Err`）
  - `cancelled_or_invalidated`：已被停止/取消、扫描出错失效、被新扫描抢占或 `scanId` 无效/错轮
- **同步增强**：`ScanEnhancedPayload` 新增可选字段 `reason`（`skip_serializing_if = "Option::is_none"`），当 `evidenceReady: false` 时与回读命令输出同一套原因分类。

---

## 4. 轮询与超时命名常量

定义并导出于 `tauri-ui/js/flow.js`：

```js
export const EVIDENCE_WAIT = Object.freeze({
  pollIntervalMs: 600, // 只读回读轮询间隔（落在 500ms–1s 约定区间，串行 setTimeout 防并发堆叠）
  timeoutSec: 9.0,     // 落定等待总超时（落在 8–10s 约定区间，便于棒2/后续调优）
});
```

- **启动条件**：`tauriDesktop && flow.state.mode === 'interactive' && !driveSwitch.isFlying() && isEvidencePollEligible(realScan.state)`，且启动期仅 `startup.phase !== 'morph'`、首页仅 `stage === 'home'`。
- **停止条件**：`ready` / `failed` / `timeout` / 进入 `morph` / 切换阶段（如 `config`、`replay`/`hold` demo 模式） / 新扫描 `beginScan` / `stopped` / `error`。
- **绝不触发扫描**：轮询仅调用 `bridge.js::fetchScanEvidenceStatus(scanId)` → `invoke('get_scan_evidence_status', { scanId })`。

---

## 5. 前端单一数据源落点说明

- **落点选择**：落在 `realScan.state.evidence`（由 `flow.js::createRealScanController()` 持有，由 `app.js` 实例化为 `realScan` 并透出到 `window.__dashao.getState().scan.evidence`），而非私存于 `aiAnalysis.js`。
- **选择理由**：
  1. 证据登记是扫描轮次（`scanId + root + generation`）的生命周期属性，独立于 AI 配置或 AI 分析会话是否存在。
  2. `flow.syncStartup(realScan.state)`、`aiAnalysis`（入参 `scan: realScan.state`）和 `driveSwitch`（入参 `{ realScan }`）已经天然共享 `realScan`，落点在此可彻底消除 `realScan` 与 `aiAnalysis` 之间的状态分叉。
  3. 棒 2（失败终态 UI 与补扫）和棒 3（切盘双门槛落定）均直接消费 `realScan`，无需反向耦合 `aiAnalysis`。
- `aiAnalysis.js` 已移除内部私有 `evidence` 闭包变量，统一改读 `isEvidenceReadyForScan(scan)` / `isEvidenceFailedForScan(scan)`。

---

## 6. 棒 2 / 棒 3 复用点清单

### 供棒 2（尾段映射 / 自动补扫一次 / 只读容量终态 UI）复用

1. `tauri-ui/js/flow.js`：`EVIDENCE_WAIT.timeoutSec` / `EVIDENCE_WAIT.pollIntervalMs`（命名常量，可直接调优或复用超时窗口）。
2. `tauri-ui/js/flow.js`：`realScan.state.evidence`（`{ status, scanId, generation, root, evidenceReady, reason, source, diagnostics, updatedAt }`）与 `realScan.getSnapshot()` 暴露的 `evidence` / `evidenceReady` / `evidenceFailed`。
3. `tauri-ui/js/flow.js`：`isEvidenceFailedForScan(scan)` 与 `scan.evidence.reason`（区分 `truncated` / `missing_index` / `root_identity_mismatch` / `protection_read_failed` / `cancelled_or_invalidated` / `timeout`，供棒 2 决定是否自动补扫一次以及渲染只读容量终态提示）。
4. `tauri-ui/js/flow.js`：`flow.state.startup.phase === 'preparing'` 与 `evidenceGate` / `evidenceReason` / `evidenceTimedOut`（供棒 2 衔接 90/99/100 尾段进度映射）。

### 供棒 3（切盘扫描接线 / 规则 C 锁 / 缓存切回）复用

1. `tauri-ui/js/flow.js` 导出的纯谓词与 `realScan` 实例方法：
   - `evidenceMatchesScan(evidence, scanId, root)`
   - `isEvidenceReadyForScan(scan, scanId, root)` / `realScan.isEvidenceReady(scanId, root)`
   - `isEvidenceFailedForScan(scan, scanId, root)` / `realScan.isEvidenceFailed(scanId, root)`
   - `isEvidencePendingForScan(scan, scanId, root)` / `realScan.isEvidencePending(scanId, root)`
   - `isCapacityAndEvidenceReady(scan, scanId, root)` / `realScan.isCapacityAndEvidenceReady(scanId, root)`
   - `isEvidencePollEligible(scan)`
2. `driveSwitch.js` 在 `interceptScanEvent`（约 L616-L654）与 `finishFlight`（约 L683-L716）已持有 `realScan` 引用：棒 3 可直接在切盘落定门禁处检查 `realScan.isCapacityAndEvidenceReady(scanId, root)` / `realScan.isEvidenceFailed(scanId, root)`，并复用 `app.js` 同一套只读回读轮询与 `scan.evidence` 单一数据源。
3. 后端 `get_scan_evidence_status(scanId)` 与 `ScanEnhancedPayload.reason` 对任意盘符切换触发的新 `scanId` 原生适用，无需后端重复造接口。

---

## 7. 改动文件清单

- 后端（Rust / Tauri）：
  - `tauri-ui/src-tauri/src/scan.rs`：新增 `EvidenceStatus`、`EvidenceFailureReason`、`ScanEvidenceStatusPayload`、`ScanManager::evidence_status`、`ScanManager::set_root`、`get_scan_evidence_status` 命令、`ScanEnhancedPayload.reason` 及完整单测 `evidence_status_readback_covers_pending_ready_failed_and_stale_rounds`。
  - `tauri-ui/src-tauri/src/lib.rs`：注册 `scan::get_scan_evidence_status`。
  - `tauri-ui/src-tauri/build.rs`：`AppManifest.commands` 登记 `"get_scan_evidence_status"`。
  - `tauri-ui/src-tauri/capabilities/default.json`：登记 `"allow-get-scan-evidence-status"`。
- 前端（JS，已同步至 `tauri-ui/dist/`）：
  - `tauri-ui/js/bridge.js`：新增 `fetchScanEvidenceStatus`、`normalizeScanEnhanced`、`normalizeScanEvidenceStatus`。
  - `tauri-ui/js/flow.js`：新增 `EVIDENCE_WAIT`、纯证据状态谓词、`realScan.state.evidence` 单一数据源及核对/防退化逻辑、`syncStartup` 双门槛门禁与 `preparing` 等待/超时失败退出。
  - `tauri-ui/js/aiAnalysis.js`：移除重复私有 `evidence`，改读单一数据源谓词。
  - `tauri-ui/js/app.js`：`scan-enhanced` 写入 `realScan.onEnhanced` 并重绘；新增受控只读回读轮询器 `syncEvidencePolling` 与 `snapshot().evidencePolling` 遥测。
- 验证：
  - `tauri-ui/verify/verify-evidence-gate.mjs`（新增）：7 组离线 CDP 场景覆盖 ①–⑥ 全部必测项 + demo/切阶段停轮询边界。
  - `tauri-ui/verify/verify-startup-sync.mjs`：在 3 处模拟扫描完成的 mock 中补发同轮 `scan-enhanced`（未放宽任何既有断言）。

---

## 8. 实跑验证结果与存量失败对比

所有命令均按仓库规范**串行执行**（无并发 build/test）。

| 检查项 | 改动前基线 | 改动后结果 | 说明 |
| --- | --- | --- | --- |
| `npm run check:js` + `node --check verify/verify-evidence-gate.mjs` | 通过（exit 0） | **通过（exit 0）** | 全部前端模块与新增验收脚本语法零错 |
| `cargo test --lib scan::tests` | 8 passed, 0 failed | **9 passed, 0 failed** | 新增 `evidence_status_readback_covers_pending_ready_failed_and_stale_rounds` |
| `cargo test --lib`（`src-tauri` 全量） | — | **45 passed, 0 failed** | `scan` / `evidence` / `analysis` / `ai_config` / `lib` 全过 |
| `node verify/verify-evidence-gate.mjs`（新增） | — | **7/7 PASS（exit 0）** | 覆盖 ①容量完无 enhanced 不落定、②丢通知靠回读恢复、③错轮 scanId/root 不解锁、④回读 failed(truncated) 失败退出、⑤9s 超时失败退出、⑥stopped/error 立即退出且零轮询、⑦切回 demo/浏览器模式零轮询；报告见 `verify/evidence-gate-verify-report.json` |
| `node verify/verify-startup-sync.mjs` | 6/6 PASS（exit 0） | **6/6 PASS（exit 0）** | 未放宽任何断言，仅在 3 处 mock 补发同轮 `scan-enhanced` 以匹配真实协议 |
| `node verify/verify-ai-real.mjs` | PASS（exit 0） | **PASS（exit 0）** | P3 全流程通过（已改读单一数据源 `realScan.state.evidence`） |
| `node verify/verify-ai-real.mjs --p4` | PASS（exit 0） | **PASS（exit 0）** | P4 全流程通过 |
| `node verify/verify-browser.mjs`（存量） | exit 1：`keyLen should be 4 got 0` (L294) | **exit 1（完全一致）** | 5 帧逐像素 diff 仍为 0；配置栏已切原生 `<input>` 导致的旧脚本存量失败，未触碰 |
| `node verify/verify-startup-demo-match.mjs`（存量） | exit 1：`tick 25%` 透明窗像素对比失败 (L472, `diffOutsideCaption=984010`) | **exit 1（完全一致）** | 透明启动窗与有底色金标帧对比的存量失败，数值逐像素一致，未触碰 |
| `node verify/verify-sync-adapter.mjs`（存量） | exit 1：`splash must be isolated` (L381) | **exit 1（完全一致）** | 7 帧逐像素 diff 仍为 0；存量失败位置与报错完全一致，未触碰 |

