# 真实端按盘保留证据快照槽（棒 3b 实施报告）

## 1. 背景与目标

- **缺口定位**（棒 3 范围外发现 #1）：`ScanManager`（`tauri-ui/src-tauri/src/scan.rs`）原为单槽结构，仅通过 `guard.current_id`、`guard.snapshot`、`guard.evidence` 保留最近一次扫描的快照。棒 3 实现「切回已扫盘走前端缓存、零 `start_scan`」后，前端恢复旧盘 `scanId` 与 `evidenceReady = true`，但对该旧盘发起 `ai_prepare(oldScanId)` 时 `begin_preview` 因 `guard.current_id != scan_id` 直接报错「本次扫描已失效」，导致决策 9 只兑现了一半（看得到数字、无法分析）。
- **本棒目标**：将 `ScanManager` 升级为**按盘保留已登记快照槽**，同时严格维持「全局单活跃扫描（不做双盘并行）」与「全局单份前台 AI 上下文（票据/分析任务/预览修订）」不变，使缓存切回旧盘后调用 `ai_prepare(oldScanId)` 能完整核验卷身份、切换前台上下文并沿既有 `finish_preview` 路径成功发券。
- **前端核对结论**：经核查 `tauri-ui/js/flow.js`（`restoreFromCache`）、`tauri-ui/js/driveSwitch.js`（`finishFlight`）与 `tauri-ui/js/aiAnalysis.js`（`sync` / `start` / `prepare`），缓存切回时 `realScan.state.scanId` 与 `realScan.state.evidence.scanId` 已精确还原为旧盘 `scanId`，点击「开始 AI 分析」原生即向 `ai_prepare` 传入旧 `scanId` 并等待 `p.scope.scanId === s.scanId`。因此本棒**前端 JS 零改动**，无需重跑 `prepare:frontend`，`dist/` 与 UI 零扰动。

---

## 2. 槽结构与键设计

定义于 `tauri-ui/src-tauri/src/scan.rs`（配合 `tauri-ui/src-tauri/src/scan/snapshot.rs` 为 `Stamp` 补充 `Hash` 与仅测试态线程局部 mock 钩子）：

### 2.1 槽键（`SlotKey`）与规范化规则

```rust
fn slot_root_key(raw: &str) -> String {
    normalize_root_path(raw.trim()).to_string_lossy().to_ascii_lowercase()
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SlotKey {
    root_key: String,        // 规范化且小写化的扫描根（如 "c:\\"、"d:\\"）
    identity: Option<Stamp>, // Win32 volume serial + file index + creation time（根核对失败时为 None）
}
```

- 裸盘符（`c:`、`C:\`、`c:/`）经 `normalize_root_path` 统一为 `C:\`，再小写化为 `"c:\\"`；目录路径去掉多余尾部斜杠并绝对化。
- 每个规范化 `root_key` 在槽表中**至多存在 1 个槽**：同一盘发起新一轮扫描时，旧槽在新登记完成前即被作废并移除；跨盘扫描不会触碰其他 `root_key` 的槽。

### 2.2 槽结构（`ScanSlot`）与全局三层分离

`ScanActive` 将原混在一起的单槽状态拆为职责清晰的三层：

| 层级 | 核心字段 | 语义 |
| --- | --- | --- |
| **全局单活跃扫描** | `active_scan_id`、`active_scan_generation`、`active_scan_root`、`active_scan_root_key`、`active_scan_cancel`、`active_scan_invalidated`、`active_scan_error_reason` | 维护全局单份在途扫描（`begin_task` / `begin_task_for_root` 抢占旧运行任务，不做双盘并行），供发送侧 `is_current(scan_id)` 过滤与入槽前的 `pending`/取消回读 |
| **按盘已登记快照槽** | `slots: Vec<ScanSlot>`（每槽独立持有 `key`、`root_path`、`root_display`、`scan_id`、`generation`、`stop: Arc<AtomicBool>`、`snapshot: Option<Arc<ScanSnapshot>>`、`evidence: Option<ScanEvidence>`、`snapshot_error`、`snapshot_error_reason`、`last_used`） | 仅在 `Update::Done` 时由 `register_with_protections` 入槽；每个槽的 `stop` 与对应 `ScanSnapshot::stop` 共享独立 `Arc<AtomicBool>`，互不连坐 |
| **全局单份前台上下文** | `foreground_scan_id`、`generation`、`preview_revision`、`prepared`、`analyzing`、`jobs: AnalysisManager` | 维持前台单任务/单票据/单评审会话不变；仅当前前台槽的 `Arc<ScanSnapshot>` 可承接 `finish_preview`、`begin_job`、`active_snapshot`、`review_session` |

### 2.3 同盘重扫与启动失败隔离

- `spawn_scan` 改为调用原子化的 `begin_task_for_root(&root_path)`：在单次加锁内取消在途扫描、清空全局前台票据/分析任务，并仅驱逐同 `root_key` 的旧槽（置 `slot.stop = true` 并移出 `slots`）。同盘新一轮扫描在 `Update::Done` 完成前，旧 `scanId` 的 `ai_prepare` 与 `get_scan_evidence_status` 均被立即拒绝，而其他盘槽保持 `ready`。
- 若 `resolve_scan_root(path)` 失败（如切到不可访问盘符），`spawn_scan` 调用 `abort_failed_spawn(path)` 仅停止在途扫描、清理前台票据/分析并驱逐目标 `path` 自身旧槽，不再像原 `manager.stop()` 那样连带清空已缓存的其他盘槽。

---

## 3. 淘汰策略与内存口径

- **显式上限**：`pub const MAX_EVIDENCE_SLOTS: usize = 4`（常规桌面固定盘数量多为 1–3 块，4 槽可无淘汰覆盖常见全盘集合）。
- **淘汰算法（LRU 非前台优先）**：
  - 每次 `register_with_protections` 入槽以及 `begin_preview` / `begin_analysis` 命中槽时，递增单调计数器 `use_clock` 并更新该槽的 `last_used`；只读回读 `get_scan_evidence_status` 不修改 `last_used`。
  - 当 `slots.len() > MAX_EVIDENCE_SLOTS` 时，在 `slot.scan_id != foreground_scan_id` 的槽中选择 `(last_used, scan_id)` 最小者淘汰：移出 `slots` 并对其置 `stop.store(true, Ordering::Release)`。
  - 槽被淘汰后，其 `scanId` 后续 `ai_prepare` 返回 `Err("本次扫描已失效")`，`get_scan_evidence_status` 返回 `failed(cancelled_or_invalidated)`（`generation = 0, root = ""`）。
- **内存口径（按冻结引擎 `Index` 上限核算）**：
  - 每槽通过 `Arc<ScanSnapshot>` 共享 `Arc<Index>`（预览 `Prepared`、评审会话、发布校验均按 `Arc` 零拷贝复用同一份索引本体，不做深拷贝）。
  - 冻结引擎 `Index`（`rust-ui/src/index.rs`）硬上限为 `MAX_TOTALS = 750_000` 目录、`MAX_NAMES = 36 MiB` 目录名池：
    - **典型磁盘**（约 5 万–15 万目录）：单槽约 **10–30 MiB**；2–3 块常驻盘合计约 **20–90 MiB**。
    - **极端满上限盘**（逼近 750_000 目录 + 36 MiB 名称池 + `BTreeMap` / `Vec<Total>` 节点开销）：单槽约 **110–150 MiB**；4 槽硬上限将最坏常驻内存封顶在约 **450–600 MiB**，超出即由 LRU 释放 `Arc` 计数回收。

---

## 4. 前台切换时的 `generation` 与票据/任务失效语义

当 `ai_prepare(scan_id)`（入口 `tauri-ui/src-tauri/src/evidence.rs::prepare`）收到缓存切回的旧 `scanId` 时，完整路径如下：

1. **槽定位与状态检查**（`ScanManager::begin_preview` 第一次短锁）：按 `scan_id` 在 `slots` 中定位槽；若未命中（已淘汰/未登记/非活跃）返回 `Err("本次扫描已失效")`；若仍在途未入槽返回 `Err("扫描证据尚未就绪或已取消")`；若槽已 `stop` 则立即驱逐并返回失效错误；若槽仅有失败信息（如 `ProtectionReadFailed`）则返回原错误文案。
2. **锁外卷身份核验**：释放锁后调用 `stamp(&root_path)` 与槽内 `key.identity` 精确比对（含卷序列号、文件索引与创建时间），避免持锁做系统调用。若不符或已 `stop`，调用 `invalidate_scan(scan_id)` 仅淘汰该盘槽并返回 `Err("扫描根或保护范围已变化，请重新扫描")`，**不污染其他盘槽**。
3. **前台切换与修订推进**（第二次短锁，二次确认 `Arc::ptr_eq` 与 `!stop`）：
   - 更新该槽 `last_used`；
   - 若 `foreground_scan_id != scan_id`（发生跨盘切前台）：
     - 调用 `jobs.invalidate()`（作废旧盘运行中/暂停中分析任务与评审会话）；
     - 清空 `prepared = None`、`analyzing = false`（作废旧盘未消费票据）；
     - 递增全局 `generation`（保证后续新扫描与状态转移代号严格单调递增）；
     - 将 `foreground_scan_id` 设为该 `scan_id`。
   - 若 `foreground_scan_id == scan_id`（同盘重复 `prepare`）：沿用既有语义，不打断同盘既有 `Incomplete/Paused` 任务的评审/刷新查询，仅清空旧 `prepared`。
   - 无论是否切前台，均递增全局 `preview_revision` 并返回 `(snapshot, preview_revision)`。
4. **既有保卫与统一发券**：`evidence::prepare` 照常执行 `scan.current()`（复核卷 `stamp` + `Protections::unchanged()`）、读取并二次比对 AI 配置、构建脱敏候选集，最后走原 `manager.finish_preview(&scan, revision, prepared)` 校验 `foreground_snapshot()` 的 `Arc::ptr_eq`、`preview_revision == revision` 及 `!snapshot.stop`，成功后写入全局单份 `guard.prepared` 并签发一次性票据。
5. **后续命令无缝对齐**：`ai_start`（`begin_job`）、`ai_items`（`active_snapshot`）、`ai_ask` / `ai_plan`（`review_session`）均读取 `foreground_snapshot()`，自动绑定到已切入前台的旧盘快照；旧盘 `ai_analyze`（`begin_analysis`）也同步支持按槽定位、验 `stamp` 与切前台。

---

## 5. `get_scan_evidence_status` 多槽回读口径

保持棒 1 契约字段（`scanId` / `generation` / `root` / `status` / `evidenceReady` / `reason`）与失败原因枚举（`EvidenceFailureReason`）完全不变：

| 场景 | 命中位置 | `status` | `evidenceReady` | `reason` | `generation` / `root` |
| --- | --- | --- | --- | --- | --- |
| 在途扫描未入槽（运行中 / 容量刚完成） | `active_scan_id == scan_id` 且未失效/未取消 | `pending` | `false` | `null` | `active_scan_generation` / `active_scan_root` |
| 已登记就绪盘（当前前台盘**或非前台缓存盘**） | `slots` 命中且 `stamp` 一致、`snapshot.ready()` | `ready` | `true` | `null` | `snapshot.generation` / `slot.root_display` |
| 已登记但证据未就绪（截断/缺索引/保护读失败/注册期根不符） | `slots` 命中 | `failed` | `false` | `truncated` / `missing_index` / `protection_read_failed` / `root_identity_mismatch` | `slot.generation` / `slot.root_display` |
| **换卷**（槽内快照卷 `stamp` 与当前 `stamp(root)` 不符） | `slots` 命中后锁外复核失配并驱逐该槽 | `failed` | `false` | `cancelled_or_invalidated` | 首次发现返回该槽原 `generation` / `root_display`（使前端已有 `ready` 轮次不因 `generation=0` 被防退化丢弃）；驱逐后再次查询按「已淘汰」返回 `0` / `""` |
| **被停止 / 取消 / 扫描报错** | `active_scan_id == scan_id` 已失效或槽已 `stop` | `failed` | `false` | `cancelled_or_invalidated` | 对应轮 `generation` / `root` |
| **查不到 / 已淘汰 / `scanId == 0` / 同盘被新一轮替换** | `slots` 与 `active_scan_id` 均未命中 | `failed` | `false` | `cancelled_or_invalidated` | `0` / `""`（不泄露其他轮次信息） |

---

## 6. `stop_scan` / `invalidate_scan` 隔离与迟到事件盲区说明

- **精准作废隔离**：
  - `invalidate_scan(scan_id)` 仅驱逐 `slot.scan_id == scan_id` 的单个槽、标记匹配的 `active_scan_id` 为失效，且仅在 `foreground_scan_id == scan_id` 时清理前台票据/分析；绝不连带影响其他盘槽。
  - `stop()`（`stop_scan` 命令入口）优先作废正在运行的 `active_scan_id`（有运行任务时返回 `true`），空闲态下仅作废当前 `foreground_scan_id`（返回 `false`），其余已登记盘槽完整保留。
- **迟到 `scan-cancelled` / `scan-error` 事件分析与现有 `is_current` 过滤盲区**：
  1. **后端槽状态侧（无污染）**：`run_engine_scan` 在 `Update::Error` 与取消补发 `ScanEvent::Cancelled` 时均传入自身 `scan_id` 调用 `manager.invalidate_scan(scan_id)`，该调用按 `scan_id` 精确匹配，即使事件迟到也绝不会污染其他盘槽或新前台上下文。
  2. **事件发送侧（存在极窄 TOCTOU 窗口，未扩散调度重构）**：`spawn_scan` 的事件回调先检查 `if !mgr_for_thread.is_current(scan_id) { return; }` 再调用 `app.emit(...)`；该检查与 IPC 入队并非原子操作。若在释放 `ScanManager` 锁后、进入 `app.emit` 前发生新盘 `start_scan` 或用户缓存切回旧盘，迟到的 `scan-cancelled` / `scan-error` 仍可能到达前端；此外，取消扫描后 `active_scan_id` 刻意保留以允许旧线程补发 `scan-cancelled`，若用户在旧线程发完前通过缓存切回旧盘（零 `start_scan`），`active_scan_id` 仍为被停扫描，旧线程仍会发出带旧 `scanId` 与旧 `root` 的 `scan-cancelled`。
  3. **当前端到端兜底**：前端 `flow.js`（`acceptTerminal` / `rootMismatchesActive`）与 `driveSwitch.js`（`interceptScanEvent`）已按 `scanId + normRoot + status` 对迟到事件做全量丢弃，上述窗口不会造成前端状态污染；按本棒范围红线，不对事件调度管线做重构。

---

## 7. 改动文件清单

- **后端（Rust）**：
  - `tauri-ui/src-tauri/src/scan/snapshot.rs`：`Stamp` 增加 `Hash` 派生；新增仅测试态（`#[cfg(test)]`）线程局部 `override_stamp_for_test` 与 `Stamp::with_volume` 辅助（生产构建零开销）。
  - `tauri-ui/src-tauri/src/scan.rs`：`ScanManager` 升级为按盘多槽（`MAX_EVIDENCE_SLOTS = 4`、`SlotKey`、`ScanSlot`、`begin_task_for_root`、`abort_failed_spawn`、LRU 淘汰、跨槽 `evidence_status`、`begin_preview`/`begin_analysis` 按槽定位+锁外验 `stamp`+切前台上下文、`stop`/`invalidate_scan` 单槽精准作废）；新增 5 个专项单测覆盖要求 ①–⑤，并将既有单测 `only_done_registers_shared_evidence_and_switch_or_stop_revokes_it` 的同盘重扫调用对齐为 `begin_task_for_root(&root)`。
- **前端（JS / `dist/`）**：**零改动**（确认棒 3 缓存切回已原样透传旧 `scanId` 至 `ai_prepare`）。
- **验证脚本**：
  - `tauri-ui/verify/verify-drive-cache-ai.mjs`（新增）：按多槽契约实现 mock 后端，离线 CDP 端到端验收「切 C→D 扫完→缓存切回 C（零 `start_scan`）→点开始 AI→`ai_prepare` 收到旧 `scanId=1` 拿票据进入 `confirm`→可启动并取消→再缓存切回 D 同样进 `confirm`」及「后端卷 `stamp` 不符拒券并单槽淘汰」。

---

## 8. 实跑验证结果与存量失败对比（严格串行执行）

Rust 测试按本机环境在 PowerShell 中先导入 `D:\Visual Studio\IDE\VC\Auxiliary\Build\vcvars64.bat` 并补充 Windows SDK `D:\Windows Kits\10` (`10.0.26100.0`) 的 `INCLUDE`/`LIB`/`PATH` 后执行。

| 检查项 | 改动前基线 | 改动后结果 | 说明 |
| --- | --- | --- | --- |
| `cargo test --lib`（`tauri-ui/src-tauri`） | 48 passed, 0 failed（exit 0） | **53 passed, 0 failed（exit 0）** | 新增 5 项多槽单测全绿：①C/D 雙槽保留且 `prepare(C)` 发券+旧 D 票据作废、②同盘重扫登记前后均拒旧 `scanId`、③mock 卷 `stamp` 不符拒券并仅淘汰该槽（含回读检测）、④`stop`/`invalidate_scan`/`abort_failed_spawn` 不影响其他盘槽、⑤超 4 槽淘汰最久未用非前台槽 |
| `npm run check:js` + `node --check verify/verify-drive-cache-ai.mjs` | 通过（exit 0） | **通过（exit 0）** | 全部 JS 模块与新增脚本语法零错 |
| `node verify/verify-drive-cache-ai.mjs`（新增） | — | **2/2 PASS（exit 0）** | 场景①：C(`scanId=1`)→D(`scanId=2`)→缓存切回 C（总 `start_scan=2`）→点 AI→`ai_prepare(1)` 发券进 `confirm`→`ai_start` 绑定 `scanId=1`→取消→再缓存切回 D 进 `confirm`；场景②：后端 C 换卷 `stamp` 不符拒券并仅淘汰 C 槽、不进 `confirm`、D 槽完好；0 异常/0 console 错误，报告见 `verify/drive-cache-ai-verify-report.json` |
| `node verify/verify-evidence-gate.mjs` | 7/7 PASS（exit 0） | **7/7 PASS（exit 0）** | 棒 1 双门槛与只读回读全绿 |
| `node verify/verify-evidence-tail.mjs` | 7/7 PASS（exit 0） | **7/7 PASS（exit 0）** | 棒 2 尾段映射/自动补扫/只读终态全绿 |
| `node verify/verify-drive-switch.mjs` | PASS（exit 0） | **PASS（exit 0）** | 棒 3 ①–⑧ + E + F + 30fps MP4 全绿 |
| `node verify/verify-ai-real.mjs` | PASS（exit 0） | **PASS（exit 0）** | P3 全流程通过 |
| `node verify/verify-ai-real.mjs --p4` | PASS（exit 0） | **PASS（exit 0）** | P4 全流程通过 |
| `node verify/verify-browser.mjs`（存量失败） | exit 1：`keyLen should be 4 got 0` (L294)；5 帧 diff = 0 | **exit 1（完全一致）**；5 帧 diff 仍为 **0** | 存量配置栏原生 `<input>` 失败，未触碰 |
| `node verify/verify-sync-adapter.mjs`（存量失败） | exit 1：`splash must be isolated` (L381)；7 帧 diff = 0 | **exit 1（完全一致）**；7 帧 diff 仍为 **0** | 存量失败位置与报错完全一致，未触碰 |
| `node verify/verify-startup-demo-match.mjs`（存量失败） | exit 1：`tick 25%` (L472)，`diffOutsideCaption=988377`, `diffLogoBox=86724` | **exit 1（逐像素完全一致）**，`diffOutsideCaption=988377`, `diffLogoBox=86724` | 与棒 3 基线数值逐字节一致，未触碰 |
