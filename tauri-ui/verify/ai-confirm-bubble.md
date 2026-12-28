# 真实端确认冒泡气泡 + 删「重新识别」+ 不完整自动补齐/跳过发布（棒 4 实施报告）

## 1. 背景与已拍板决策落实

以棒 1–3b（`tauri-ui/verify/ai-evidence-gate.md`、`ai-evidence-tail.md`、`ai-drive-switch-wiring.md`、`ai-drive-cache-slots.md`）为基线，本棒在不触碰 `tauri-ui/js/demo/` 金标、不动冻结引擎与 `750_000 / 36MiB` 上限的前提下，完成 6 项落地：

1. **决策 3 = B（画布冒泡二次确认）**：首次分析点击「开始 AI 分析」后，由同一次 `ai_prepare(scanId)` 零网络预览签发唯一票据，同一个画布气泡原地变高（Demo 同款右侧口袋几何语言、底部锚定上浮与弹簧缩放），不再弹出 DOM 确认卡片、不挤压圆环。
2. **删首次分析 DOM 确认面板分支**：移除 `aiPanel.js` 中服务于首次分析（`new`）与全量重跑（`refresh`）的 DOM 确认面板渲染；保留断点续跑二级确认（`resume` / `retryFailed`）、运行进度/底部暂停条、发布摘要、对象下钻卡片与 P4 追问/清单面板。
3. **决策 9（删所有前端「重新识别」入口）**：移除真实产品 JS 与渲染界面中所有用户可见「重新识别」按钮/入口（不完整/暂停/摘要/断点面板与 `bridge.js` 调用分支）；后端 `ai_reidentify` 命令本棒不删，仅无前端入口（详见第 3 节报备）。
4. **不完整自动补（最多 2 轮 → 自动跳过发布）**：作业进入 `incomplete` 且存在失败项时，前端会话状态自动执行最多 2 轮 `ai_retry_failed`（仅补失败项、不重跑已完成项）；2 轮后仍有未决项自动调用 `ai_abandon_failed` 跳过剩余项标为「依据不足」并走既有发布路径，发布摘要如实呈现 `依据不足` 计数。暂停期冻结自动链、恢复后延续计数、取消丢弃草稿并终止自动链。
5. **后端放弃接口 `ai_abandon_failed`**：在 `evidence/analysis.rs` + `worker.rs` + `store.rs` 新增最小命令并完成 `lib.rs` / `build.rs` / `capabilities/default.json` 三处登记。
6. **缓存切回失效联动（棒 3b 发现 #2）**：静默 `prepare('history')` 收到后端失效类错误（`本次扫描已失效` / `扫描根或保护范围已变化` 等）时，前端联动淘汰该盘 `cacheByRoot` 缓存并切入 `evidenceFailed(reason = 'scan_invalidated')`，统一给出活人话短句「这个盘变过了，重新扫描一下」+「重新扫描」主按钮，消除静默与点击两次文案不一致。

---

## 2. 新老流程时序对照

### 2.1 首次 AI 分析确认链

| 阶段 | 旧流程（棒 4 前） | 新流程（棒 4 后） |
| --- | --- | --- |
| 1. 触发准备 | 点击 `scanComplete` 气泡「开始 AI 分析」→ `prepare('new')` → 立即显示 DOM `#ai-result`（`loading`）并收窄圆环 | 点击 `scanComplete` 气泡「开始 AI 分析」→ `prepare('new')`（`panel.hidden = true`，圆环居中不动，按钮短暂置「准备中…」防重复提交） |
| 2. 展示二次确认 | 弹出右侧 DOM 确认面板（`#ai-result`，`view = 'confirm'`），隐藏画布气泡、圆环左移收窄 | 同一画布气泡原地变高为 `kind = 'confirming'`（`r = 20`，右侧口袋，底部锚定上浮 + `spring` 弹入），DOM `#ai-result` 保持 `hidden = true`，圆环居中不挤压 |
| 3. 授权边界 | 点击 DOM 面板「确认分析」 | 仅明确按钮（`cancelConfirm` / `confirmOk`）及键盘显式焦点激活（`Tab`/`Arrow` 切焦点后 `Enter`/`Space`）算授权；气泡空白区点击、停靠橙色拨片泛化点击、未聚焦 `Enter` 均不得静默触发 `ai_start` |
| 4. 取消 / 收起 | 点 DOM「取消」/ `×` / `Esc` | 点画布「取消」、按 `Esc`、打开设置/配置栏、切盘均收回 `ready`（`scanComplete`），清空票据，零 `ai_start` |
| 5. 启动与防连点 | `launch()` 置 `launching = true` 后发 `ai_start` | 点击「确认分析整个磁盘」立即同步消费本地票据并置 `launching = true`（按钮切「启动中…」并禁用），连点仅发恰 1 次 `ai_start(ticket, 'new')`，成功后进入既有 `progress` 运行态 |
| 6. 票过期 / 切盘 / 配置变化 | 仅后端拒券或 `invalidate` | 前端同步追踪票据 TTL（`300s`）与切盘/配置变更事件；到期或变更立即作废 `confirming` 回 `ready` 并刷新文案，绝不自动补发 `ai_prepare` / `ai_start` |
| 7. 历史 / 断点模式 | 「查看断点」「查看分析」打开 `recovery` / `summary` 面板，续跑再确认 | 保持原语义不变：不借此改道自动付费；仅删除其中的「重新识别」按钮 |

---

## 3. `confirming` 冒泡气泡文案与数值来源

全部字段均取自**同一次 `ai_prepare(scanId)` 返回的同一张票据（`s.preview`）及当前锁定扫描快照（`scan.complete`）**，不存在展示与启动两份预览不一致的问题。

| 位置 | 实际文案模板（活人话短句） | Demo 原文依据（`js/demo/aiBubble.js`） | 真实数值来源 |
| --- | --- | --- | --- |
| 标题行（`14.5px / 700`） | `我想分析整个磁盘，可以吗？` | `我想分析整个磁盘，可以吗？` | 固定主询问短句（配橙晕星标圆图标） |
| 范围锁定行（`12px / 600`） | `范围锁定：{盘符 标签} {容量} · {类数} 类 · {目录数} 个目录` | `范围锁定：C: 当前文件夹 762 GB · 5 类` | `rootDisplayLabel(rec.root, bridgeState)`、`formatScanTotal(rec.totalBytes)`、`nonZeroCategories \|\| 5`、`s.preview.scope.total` |
| 模型与计费行（`12px / 500`） | `{服务商} · {模型} · 可能分多次请求计费` | （真实端补齐服务商/模型/计费口径） | `s.preview.provider`、`s.preview.model`（与票据摘要同源） |
| 脱敏与原则行（`12px / 400`） | `只发脱敏线索 · 默认 0 勾选 · 仅给建议` | `只发脱敏线索 · 不自动勾选 · 结果只是建议` | 固定安全口径短句 |
| 绿色锁图标行（`11.5px / 600`） | `确认前不发送任何请求，取消零计费` | `确认前不建索引，也不发送任何请求` | 固定零预扣费承诺（配绿色 `lockIcon`） |
| 左按钮（`outlineBtn`） | `取消`（`key = 'cancelConfirm'`） | `取消`（`key = 'cancelConfirm'`） | 取消收回 `ready`，零 `ai_start` |
| 右按钮（`primaryBtn`） | `确认分析整个磁盘` / 启动中显示 `启动中…`（`key = 'confirmOk'`） | `确认分析整个磁盘`（`key = 'confirmOk'`） | 触发单次 `ai_start(ticket, 'new')` |

---

## 4. 删除的按钮 / 面板分支清单与 Grep 证据

### 4.1 前端删除清单

| 文件 | 删除 / 改造内容 |
| --- | --- |
| `tauri-ui/js/aiPanel.js` | 移除首次分析（`new`）与全量重跑（`refresh`）的 `confirm()` DOM 面板分支，改名收缩为 `confirmRecovery()` 仅服务于断点续跑（`resume` / `retryFailed`）；删除 `progress()`（L114）、`renderAnalysis()` 已发布摘要（L267）与断点恢复（L271）三处「重新识别」按钮；将 `r.refresh` 提示语改为「续跑将跳过已有响应缓存。」（彻底清除 UI 侧「重新识别」字样） |
| `tauri-ui/js/bridge.js` | 移除 `analysisApi.start` 中 `mode === 'refresh'` 分流至 `ai_reidentify` 的调用分支，统一仅调用 `ai_start` |
| `tauri-ui/js/aiAnalysis.js` | `prepare(mode)` 与 `launch(s)` 显式拦截 `mode === 'refresh'`；`mode === 'new'` 不再进入 DOM `confirm` 面板，改走画布 `confirming` 冒泡 |

### 4.2 Grep 核对证据（实跑结果）

```text
Select-String -Path tauri-ui/js/*.js -Pattern "重新识别"      -> Count: 0
Select-String -Path tauri-ui/js/*.js -Pattern "ai_reidentify" -> Count: 0
Select-String -Path tauri-ui/dist/js/*.js -Pattern "重新识别"  -> Count: 0
Select-String -Path tauri-ui/dist/js/*.js -Pattern "ai_reidentify" -> Count: 0
```

### 4.3 后端未删项报备（按范围红线仅报备、不顺手删）

以下后端实现仅服务于旧「重新识别」入口，本棒严格按红线保留未删，前端已无任何可达调用入口：
- `tauri-ui/src-tauri/src/evidence/analysis.rs`：`ai_reidentify` 命令、`Mode::Refresh`、`AnalysisManager::available(refresh: bool)` 的 refresh 覆写分支；
- `tauri-ui/src-tauri/src/evidence.rs`：`Preview.refresh_billing_notice`；
- `tauri-ui/src-tauri/src/evidence/analysis/{store.rs, worker.rs, published.rs}`：`Draft.refresh` / `Recovery.refresh` 跳过响应缓存标记；
- `tauri-ui/src-tauri/src/lib.rs`、`build.rs`、`capabilities/default.json`：`ai_reidentify` 命令与 `allow-ai-reidentify` 权限项。

---

## 5. 不完整自动补轮次状态机与棒 3 切盘门禁对齐

### 5.1 前端自动补状态机（`session.autoRetry`）

会话字段：`{ roundsUsed: 0..2, maxRounds: 2, state: 'idle' | 'scheduled' | 'retrying' | 'abandoning' | 'paused' | 'stopped', timer, abandoned }`。每次新 `prepare()` 或新 `launch()` 清零。

```text
[idle] (新作业启动，roundsUsed = 0)
  │ 收到 incomplete 且 failed > 0
  ▼
[scheduled] ──(tick 0ms，确认非暂停/非取消弹窗/无在途命令)──▶ roundsUsed=1, [retrying] ──▶ ai_retry_failed
  │                                                                                       │
  │   (暂停点击) ───────────────────────▶ [paused] (冻结计时与触发，保留 roundsUsed)      │
  │                                          ├──(继续)──▶ [idle] (延续原 roundsUsed)      │
  │                                          └──(取消)──▶ [stopped] + 丢弃草稿            │
  │                                                                                       ▼
  │                                               (仍 incomplete 且 failed > 0) ──▶ roundsUsed=2, [retrying] ──▶ ai_retry_failed
  │                                                                                       │
  │                                               (2 轮后仍 incomplete 且存在未决项) ─────▶ abandoned=true, [abandoning] ──▶ ai_abandon_failed
  │                                                                                       │
  │                                                                                       ▼
  └─────────────────────────────────────────────────────────────────────────────▶ [published] (summary.insufficient 如实含跳过项)
```

- **仅剩未开始项的特例**：若第 1 轮自动补失败项后 `failed === 0` 且仍有 `notStarted > 0`（如首波网络中断），状态归回 `idle`，界面呈现既有「继续 X 项」操作且不提前放弃；若 2 轮已耗尽仍存在任何未决项（`failed + notStarted + checking > 0`），自动调用 `ai_abandon_failed` 跳过剩余项并发布。
- **与棒 3 `isSessionActive()` 谓词对齐**：`isSessionActive()` 保持 `Boolean(session && (session.launching || (session.job && !terminal(session.job.phase))))` 不变——`confirming` 阶段 `launching = false, job = null`，故允许切盘并自动作废 `confirming`；一旦点「确认分析整个磁盘」置 `launching = true` 及后续整个自动补齐/跳过/发布期间，`isSessionActive()` 恒为 `true`（切盘锁定），直至 `published` / `cancelled` / `invalidated` 自动解锁。

---

## 6. 后端放弃接口契约（`ai_abandon_failed`）

- **命令名与入口**：`tauri-ui/src-tauri/src/evidence/analysis.rs::ai_abandon_failed(manager, job_id)` → `manager.job(&job_id)?.control(Action::AbandonFailed)`。
- **权限与注册（沿用棒 1 最小权限规范）**：
  - `tauri-ui/src-tauri/src/lib.rs`：`tauri::generate_handler![..., analysis::ai_abandon_failed, ...]`
  - `tauri-ui/src-tauri/build.rs`：`AppManifest::new().commands(&[..., "ai_abandon_failed", ...])`
  - `tauri-ui/src-tauri/capabilities/default.json`：`"allow-ai-abandon-failed"`
- **状态门禁与重复调用语义（明确拒绝）**：
  - `Live::control(Action::AbandonFailed)` **仅当 `e.phase == Phase::Incomplete`** 时允许，并在同一互斥锁内原子迁移 `e.phase = Phase::Saving` 后唤醒 coordinator；
  - 无活跃作业、运行中（`Preparing`/`Running`/`Refining`/`Saving`）、暂停中（`Pausing`/`Paused`）、`SaveFailed`、以及终态（`Published`/`Cancelled`/`Invalidated`）一律返回 `Err` 拒绝；
  - **重复调用明确拒绝**：第一次成功调用即离开 `Incomplete` 进入 `Saving` → `Published`，第二次调用必被 `Err` 拒绝。
- **转换与发布语义（`worker.rs::abandon_unresolved`）**：
  - 零网络请求；保留所有已完成（`Status::Done`）项原样不动；
  - 将所有未决项（`Status::New` / `Status::Failed(_)` / `Status::InFlight` / `Status::Weak(_)` / `Status::PendingDeep`）置 `row.deep = None`，记录 `row.abandon_reason`（网络/超时/限流/繁忙/中断记 `"transport_failed"`，其余记 `"retry_exhausted"`，字段位于 `store.rs::Row` 且 `#[serde(default)]`，不放宽 `wire.rs` 协议白名单），状态转为 `Status::Done { answer: Answer::Insufficient { id: item.card.id, status: Abstention::Insufficient }, cached: false }`；
  - **不写入 `answers.bin` 响应缓存**，避免把放弃项误缓存污染后续运行；
  - 随后走既有 `task.persist()` → `task.validate_scope()` → `task.publish()`：由 `published::levels` 对 `Answer::Insufficient` 返回 `None`（并保守保护祖先目录）、`published::receipt` 将其如实计入 `summary.insufficient`，`published::items` 不为其生成清理建议卡，最终推送 `Phase::Published`（`percent = 100`）。

---

## 7. 缓存切回失效联动（棒 3b 发现 #2）

- **触发路径**：`aiAnalysis.js::prepare(mode)`（无论开场静默 `mode === 'history'` 还是用户主动触发）及 `launch(s)` 捕获后端失效类错误（`本次扫描已失效` / `扫描已失效` / `扫描快照已失效` / `扫描根或保护范围已变化`）时，统一调用 `handleScanInvalidated(s, err)`：
  1. 回调 `realScan.invalidateDriveOnBackendEvict(scanId, root)`：立即删除前端 `cacheByRoot` 中对应盘的缓存（与后端单槽淘汰同步，绝不连带影响其他盘缓存），并将当前盘 `evidence` 标为 `failed(reason = 'scan_invalidated')`、`autoRebuild.attempted = true`（不自动补扫，且 `checkNonStartupEvidenceTimeout` 不将其重新写入缓存）；
  2. 统一提示短句 `这个盘变过了，重新扫描一下`（同时体现在 `#ai-notice` 与 `evidenceFailed` 气泡标题），气泡给出可点的「重新扫描」主按钮出口并锁死「开始 AI 分析」；
  3. 后续即使再次点击锁死的「开始 AI 分析」，也直接返回同一短句、不再发第二次无意义的 `ai_prepare`；切去其他已缓存盘再切回该盘时，因前端缓存已同步失效而自动发起新一轮 `start_scan`。

---

## 8. 验证脚本旧→新期望对照

| 脚本 | 旧期望（DOM 确认面板 / 手动重识） | 新期望（画布冒泡 / 自动补齐与放弃 / 失效联动） |
| --- | --- | --- |
| `verify-ai-real.mjs` | 点 `start` 后断言 `#ai-result` 显示 `100 个目录`/`过滤后目录名` 并点击 DOM `launch`；点 `close` 关闭确认面板 | 断言画布 `bubble.kind === 'confirming'`、`panel().hidden === true`、圆环 `ringPose.cx` 不位移、两按钮 `cancelConfirm:取消` & `confirmOk:确认分析整个磁盘`、文案含 `C:`/`0.6 GB`/`5 类`/`100 个目录`/`离线服务`/`offline-model`/`脱敏`/`默认 0 勾选`/`仅给建议`/`可能分多次请求计费`；新增空白区/拨片/未聚焦回车零启动、取消/Esc 零启动、TTL 到期/配置变化作废不自动补发、连点 `confirmOk` 恰发 1 次 `ai_start`、键盘 `Tab+Tab+Enter` 授权 |
| `verify-ai-real.mjs` | `incomplete` 需手动点击 `retry` 才发 `ai_retry_failed`；存在 `prepare('refresh')` → `ai_reidentify` 检查 | 新增无用户点击自动链：2 项失败 → 自动第 1 轮 `ai_retry_failed` → 再失败自动第 2 轮 → 仍失败自动 `ai_abandon_failed` → 发布含 `依据不足 3`；新增暂停/恢复延续计数与暂停/取消终止自动链各 1 例；全程断言 `ai_reidentify === 0` 且无「重新识别」 |
| `verify-ai-review.mjs` | `mock.click('start')` 后 `press('launch')` | `mock.click('start')` 后断言 `bubble.kind === 'confirming' && panel().hidden`，再 `mock.click('confirmOk')` 启动 P4 评审 |
| `verify-drive-cache-ai.mjs` | 缓存切回 C/D 点开始 AI 后断言 `analysis.phase === 'confirm' && analysis.visible === true` 及 DOM `launch` 按钮；场景②静默失败后再点一次报错 | 场景①断言画布 `confirming`（含盘符/容量/目录数/模型/脱敏/计费）且 `panel.hidden === true`，点 `confirmOk` 启动，并在 D `confirming` 期间切盘验证作废零 `ai_start`；场景②验证静默 `history prepare` 即联动淘汰前端 C 缓存、统一给出「这个盘变过了，重新扫描一下」+「重新扫描」出口、仅 1 次 `ai_prepare`、D 缓存完好、再切回 C 触发新 `start_scan` |
| `verify-drive-switch.mjs` | 场景⑦点 `start` 后点 DOM `button[data-action="launch"]` 启动 AI | 场景⑦点 `start` 后点画布确认气泡 `confirmOk` 启动 AI，其余门禁断言保持不变 |

---

## 9. 改动文件清单

- **后端（Rust）**：
  - `tauri-ui/src-tauri/src/evidence/analysis/store.rs`：`Row` 新增 `#[serde(default, skip_serializing_if = "Option::is_none")] pub abandon_reason: Option<String>`。
  - `tauri-ui/src-tauri/src/evidence/analysis.rs`：`Action::AbandonFailed`、仅 `Phase::Incomplete` 可调的状态门禁与 `ai_abandon_failed` Tauri 命令。
  - `tauri-ui/src-tauri/src/evidence/analysis/worker.rs`：`abandon_unresolved()` 转换剩余未决项为 `Answer::Insufficient`（不入响应缓存）并走既有发布路径。
  - `tauri-ui/src-tauri/src/lib.rs`、`build.rs`、`capabilities/default.json`：注册 `ai_abandon_failed` 与最小权限 `allow-ai-abandon-failed`，并新增命令注册/权限单测。
  - `tauri-ui/src-tauri/src/evidence/analysis/tests.rs`：新增 2 组 `ai_abandon_failed` 专项单测（运行/暂停/已发布/无作业/重复调用拒绝、失败项+未开始项转 `Insufficient` 发布计数与不污染缓存）。
- **前端（JS，已运行 `npm run prepare:frontend` 同步至 `tauri-ui/dist/`）**：
  - `tauri-ui/js/bridge.js`：新增 `analysisApi.abandonFailed`，移除前端 `ai_reidentify` 调用路径。
  - `tauri-ui/js/aiPanel.js`：移除首次分析 DOM 确认面板分支与全部「重新识别」按钮/文案，补充自动补齐/跳过状态行。
  - `tauri-ui/js/aiAnalysis.js`：实现 Demo 风格画布 `confirming` 冒泡气泡（含键盘焦点授权、防连点、TTL 过期/配置/切盘作废）、最多 2 轮自动补失败项 + 自动 `ai_abandon_failed` 跳过发布（含暂停/恢复/取消打断）、以及后端失效类错误前端缓存联动淘汰。
  - `tauri-ui/js/flow.js`：导出 `tailAttach` / `tailBasePts`，新增 `scan_invalidated` 短句与 `invalidateDriveOnBackendEvict`，接线 `onConfirmOk` / `onCancelConfirm`，拦截 `confirming` 期间拨片泛化点击与气泡空白区点击。
  - `tauri-ui/js/hover.js`：气泡按钮悬停态兼容确认气泡键盘焦点态 `b.keyboardFocus`。
  - `tauri-ui/js/app.js`：接线 `onConfirmOk` / `onCancelConfirm` / `bridgeState` / `onScanInvalidated`、透传 `L` 给 `analysis.decorate`、阻止 `scan_invalidated` 回写前端缓存。
- **验证脚本**：
  - `tauri-ui/verify/verify-ai-real.mjs`、`verify-ai-review.mjs`、`verify-drive-cache-ai.mjs`、`verify-drive-switch.mjs`。
- **范围红线零改动**：`tauri-ui/js/demo/**`、`tauri-ui/src-tauri/frozen-engine/**` 均未触碰。

---

## 10. 实跑验证结果与存量失败对比（严格串行执行）

| 检查项 | 改动前基线（棒 3b） | 改动后实跑结果 | 说明 |
| --- | --- | --- | --- |
| `cargo test --lib`（`tauri-ui/src-tauri`） | 53 passed, 0 failed（exit 0） | **56 passed, 0 failed（exit 0）** | 新增 3 项单测全绿：`ai_abandon_failed_command_is_registered_in_manifest_and_capabilities`、`abandon_failed_only_allowed_in_incomplete_converts_unresolved_to_insufficient_and_publishes`、`abandon_failed_marks_network_failures_and_unstarted_items_as_insufficient` |
| `npm run prepare:frontend` + `npm run check:js` | 通过（exit 0） | **通过（exit 0）** | `dist/` 已同步，全前端模块零语法错；真实 JS 及 `dist/js` grep `重新识别` / `ai_reidentify` 均为 0 |
| `node verify/verify-ai-real.mjs`（P3） | PASS（exit 0） | **60/60 PASS（exit 0）** | 画布 confirming 契约、空白区/拨片/未聚焦回车拒启动、取消/Esc、TTL 过期、配置变更、连点防重、键盘授权、2 轮自动补 + 自动放弃发布含 `依据不足 3`、暂停/恢复/取消打断自动链、全程零 `ai_reidentify` 全绿 |
| `node verify/verify-ai-real.mjs --p4` | PASS（exit 0） | **24/24 PASS（exit 0）** | 画布 confirming 切入 P4 评审/追问/清单/切版全绿 |
| `node verify/verify-drive-cache-ai.mjs` | 2/2 PASS（exit 0） | **2/2 PASS（exit 0）** | 缓存切回 C/D 进画布 confirming + confirming 中切盘作废零 `ai_start`；后端换卷静默 `history prepare` 联动淘汰 C 缓存与统一短句提示全绿 |
| `node verify/verify-evidence-gate.mjs` | 7/7 PASS（exit 0） | **7/7 PASS（exit 0）** | 棒 1 双门槛与只读回读全绿 |
| `node verify/verify-evidence-tail.mjs` | 7/7 PASS（exit 0） | **7/7 PASS（exit 0）** | 棒 2 尾段映射/自动补扫/只读终态全绿 |
| `node verify/verify-drive-switch.mjs` | PASS（exit 0） | **PASS（exit 0）** | 棒 3 ①–⑧ + E + F + 30fps MP4（108 帧）全绿 |
| `node verify/verify-drive-scan-demo.mjs` | 6/6 PASS（exit 0） | **6/6 PASS（exit 0）** | `js/demo/` 金标零改动全绿 |
| `node verify/verify-ai-p0-contract.mjs` | PASS（exit 0） | **PASS（exit 0）** | P0 脱敏/线协议契约全绿 |
| `node verify/verify-browser.mjs`（存量失败） | exit 1：`keyLen should be 4 got 0` (L294)；5 帧 diff = 0 | **exit 1（完全一致）**；5 帧 diff 仍为 **0** | 存量配置栏原生 `<input>` 失败，未触碰 |
| `node verify/verify-sync-adapter.mjs`（存量失败） | exit 1：`splash must be isolated` (L381)；7 帧 diff = 0 | **exit 1（完全一致）**；7 帧 diff 仍为 **0** | 存量失败位置与报错完全一致，未触碰 |
| `node verify/verify-startup-demo-match.mjs`（存量失败） | exit 1：`tick 25%` (L472)，`diffOutsideCaption=988377`, `diffLogoBox=86724` | **exit 1（逐像素完全一致）**，`diffOutsideCaption=988377`, `diffLogoBox=86724` | 与棒 3b 基线逐字节一致，未触碰 |
