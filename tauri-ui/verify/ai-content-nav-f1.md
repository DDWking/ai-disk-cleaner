# 真实端 F1 三页导航路由验收报告

2026-12-30 · F1 棒（三页导航路由：`overview | files | recycle`）· 基线 `1c0886a` + 棒 B2 / 启动 1–5 / 展开 A–D / E1 / E2 未提交改动。未接目录数据（F2/F3/F4）、未接回收站数据（R1/R2）、未改后端命令表（`src-tauri/` 零改动）、未改 `js/demo/*`。

- 专项验收脚本：[verify-content-nav.mjs](verify-content-nav.mjs)
- 实测数据：[content-nav-f1/measurements.json](content-nav-f1/measurements.json)
- 截图证据：[01-overview.png](content-nav-f1/01-overview.png) · [02-files-empty-shell.png](content-nav-f1/02-files-empty-shell.png) · [03-recycle-empty-shell.png](content-nav-f1/03-recycle-empty-shell.png) · [04-files-with-ai-running-bar.png](content-nav-f1/04-files-with-ai-running-bar.png) · [05-keyboard-focus-ring.png](content-nav-f1/05-keyboard-focus-ring.png) · [06-return-overview-drill-restored.png](content-nav-f1/06-return-overview-drill-restored.png)

## 1. `activePage` 单一状态机与过渡常量

### 状态定义（`tauri-ui/js/flow.js`）

- 唯一页面状态源：`flow.state.activePage ∈ {'overview', 'files', 'recycle'}`（`CONTENT_PAGES` / `CONTENT_PAGE_INDEX`），同时驱动顶部页签下划线 `S.navW`、页面层透明度 `S.contentNav.alphas`、命中隔离门禁与键盘语义 `tablist`。
- 路由入口：`flow.navigateToPage(targetPage, { source, settingsOpen, isDriveSwitching, returnFocus })` 与 `app.js` 封装的 `navigateToContentPage(...)`。
- 拒绝门禁：
  - `state.startup` 非空（`splash` / `morph`）→ 返回 `{ changed: false, reason: 'startup' }`，保持 `activePage === 'overview'` 且隐藏 `#nav-tablist`。
  - `settingsOpen === true` → 返回 `{ changed: false, reason: 'settings' }`，设置浮层打开期间任何点击/API 切页均不改 `activePage`，关闭后留在原页。
  - `isDriveSwitching === true` → 返回 `{ changed: false, reason: 'drive_switching' }`，切盘飞行期不打断双环交换。
  - 非 `interactive` 模式（纯浏览器 demo `replay` / `hold`）→ 保持 `js/demo/*` 原始路径零改动。

### 过渡常量与可取消直达语义

```js
export const PAGE_TRANSITION = Object.freeze({
  durationMs: 180,
  durationSec: 0.18, // ≤ 200ms
  outPortion: 0.45,  // 前 45%（81ms）退场、后 55%（99ms）入场
  minLayerAlpha: 0.01,
  ease: 'outCubic',
});
```

- **单下划线与单活层不变量**：
  - `navPos ∈ [0, 2]` 按 `E.outCubic` 连续平滑过渡并通过 `navWeightsFromPos` 映射为 `S.navW`（避开恰好 `0.5` 边界），任意时刻满足 `activeUnderlineCount === 1`。
  - 退场段（`elapsed < outDur`）仅旧可见层透明度 `fromStartAlpha → 0.01`，入场段（`elapsed >= outDur`）仅新目标层透明度 `0.01 → 1.0`，任意时刻 `liveLayerCount === 1`，绝不出现两页重影叠加或零层空闪。
- **中途可取消直达**：过渡期间再次点击或按键切页时，立即取消当前过渡（`cancelledTransitions += 1`），以当前屏幕唯一可见层及其实时透明度为起点，按剩余透明度比例计算 `outDur` 与 `inDur` 直达最后目标（不排队播完中间页）；若反向折回当前正在退场的页，则直接平滑回升至 `1.0`。实测连续快点与 50ms 中途改向：`cancelled=+4`，中途改向直达时长 `103.54 ms ≤ 180 ms`，中间页 `0` 帧显现。

## 2. 焦点落点与返回栈规则

- **新页可见焦点落点（二选一明确方案）**：采用 **激活页签作为新页可见键盘焦点落点**。
  - 在 `index.html` `#stage-box` 内放置 `<nav id="nav-tablist" role="tablist">` 及 3 个 `<button role="tab" class="nav-tab-proxy">`（`#nav-tab-overview` / `#nav-tab-files` / `#nav-tab-recycle`），CSS 设为 `pointer-events: none` 透传鼠标悬停/点击至画布，避免干扰既有画布 hover/cursor 验收；几何位置逐帧同步 `L.nav[i]` 与贴边偏移 `headerLeftDx / headerTopDy`。
  - 使用 roving `tabindex`（当前页签 `tabindex="0"` + `aria-selected="true"`，其余 `-1` + `false`）；聚焦时由 `stage.js` `paintNavFocusRing` 在对应页签绘制 2px 橙色可见焦点环（实测像素差 `2110 px`）。
  - 键盘切换：`Tab` 进入激活页签后，`ArrowRight` / `ArrowLeft` 循环切页、`Home` 直达概览、`End` 直达回收记录、`Enter/Space` 确认当前页签。
- **Esc 返回与进入前焦点恢复**：
  - 离开 `overview` 进入 `files/recycle` 时，将进入前的 DOM 焦点描述符（元素引用 + `id` + 所属容器 `containerId` + `data-action`/`data-value`）压入 `returnStack`；在 `files ↔ recycle` 间互切保留该概览返回项。
  - `Escape` 优先级：设置浮层关闭 > 进度详情/取消确认弹窗关闭（停留在当前页）> 从 `files/recycle` 返回 `overview` 并恢复进入前焦点（若原概览按钮需等待退场 81ms 后随概览 DOM 显隐恢复，先由 `#nav-tab-overview` 兜底承接，概览层一显现即由 `flushPendingFocusRestore` 移交回原按钮；若原按钮在当前概览态不可见则稳妥落回 `#nav-tab-overview`）。

## 3. 跨页会话保活与轮询策略

- **AI 运行 / 暂停会话跨页继续**：
  - 切页不调用 `analysis.invalidate()`，不发任何 `start_scan / stop_scan / ai_*` 写命令（实测切页写命令计数 `0`）。
  - `aiAnalysis.js` 将隐藏条件拆分为 `globalHidden`（设置/启动/配置栏/切盘飞行）与 `offOverview`（`activePage !== 'overview'`）。
  - 在 `files/recycle` 页：
    - `advanceDisplay(dt)` 持续推进 AI 运行/收尾进度；`ai-analysis-event` 监听持续接收同代合法事件，错 `scanId` / 错 `generation` / 旧 `seq` 迟包按既有 `matches()` 门禁丢弃（新增 `staleEventsDropped` 计数，实测 2 条迟包全部丢弃、命中 `0`）。
    - `#ai-control` 在 AI 运行/暂停/未完成/保存失败期间保持可见：运行态保留「分析中 / 详情 / 暂停」，暂停与异常态提供「已暂停 · XX% / 详情 / 继续 / 重试失败项 / 取消」，点击「详情」可展开 `#ai-result` 查看取消本轮入口；`#ai-notice` 全局提示（含证据失败提示）跨页不被吞；若在非概览页落定为最终证据失败，也会通过 `#ai-notice` 给出全局提示。
    - `flashActive`（100% 发布闪现 1.5s）在 `offOverview` 期间按 `stageHidden` 语义暂停倒计时，回到概览再完整展现。
- **已发布展开态（`drill`）跨页保留**：
  - 切离概览时不关闭 `drill`、不清空 `sources`/`tourBlade`/`plan`；`offOverview` 期间暂停 `advanceDrill` 与 `publishAge`，冻结当前批次、聚焦对象与领飞角。
  - 返回 `overview` 后同代完整恢复当前盘（`C:`）、`scanId`、展开桶（`cache`）、批次（`batchIndex=1`）、当前项（`cache_obj_6`）、领飞角（`159.5° → 159.5°`，`Δ=0°`）与环心锁位（`(640, 400)`，`Δ≤0.01 CSS px`）。
- **只读证据回读轮询策略（明确选择并实测）**：
  - 选择 **按棒 1 现行条件继续**（`shouldPollEvidenceNow` 保持仅在 `tauriDesktop && interactive && home && !driveSwitch.isFlying() && isEvidencePollEligible(scan)` 时发只读 `get_scan_evidence_status`）。
  - 原因：纯只读、零写命令；避免用户在扫描刚结束的证据登记尾段切到 `files/recycle` 时误触发 9s 超时。实测：`ready` 态切页 IPC 总数 `0`；`pending` 态切到 `files` 后仅发 `1` 次只读 `get_scan_evidence_status` 并正常转 `evidenceReady=true`，写命令数 `0`。

## 4. 浮层与命中隔离清单

| 浮层 / 命中元素 | 概览页 (`overview`) | 文件浏览 / 回收记录 (`files` / `recycle`) | 隔离实现位置 |
|---|---|---|---|
| 顶栏品牌 / 三页签 / 设置齿轮 / 标题栏 | 可见且可交互 | 可见且可交互（单下划线由 `activePage` 驱动） | `stage.js`, `flow.js`, `hover.js` |
| 主圆环 / 扇区 / 环心 / 外标签 / 停靠拨片 | 全量绘制与命中不变 | 隐藏（`ovA=0`）且零命中（`cursor=default`） | `flow.js`, `hover.js`, `stage.js` |
| 盘芯片（PIP 切盘入口） | 按切盘门禁可见/可点 | 隐藏且零命中 | `flow.js`, `hover.js` |
| 统计不完整警告行 & 警告详情展开卡 | 可见/可展开/Esc 收起 | 离开概览自动关闭，隐藏且零命中 | `flow.js`, `hover.js` |
| 画布 AI 气泡（完成/确认/运行/暂停/失败） | 正常绘制与命中 | 隐藏且零命中 | `flow.js`, `hover.js`, `stage.js`, `aiAnalysis.js` |
| 展开层（子环/外引线/标题/图例/`drill` 环外返回） | 正常交互与命中互斥 | 隐藏且零命中（绝不误触 `drill:back`） | `flow.js`, `hover.js`, `stage.js`, `aiAnalysis.js` |
| 灵核与扇区已选角标（`.ai-orb` / `.ai-sector-count`） | 概览摘要/展开/清单显示 | 强制 `orb.hide()` 隐藏 | `aiAnalysis.js` |
| 快速配置栏（画布 + `#ai-config-overlay` 输入框） | 概览 `stage='config'` 显示 | 切离概览即失焦收起并隐藏 | `flow.js`, `app.js` |
| `files` / `recycle` 页层壳 | 隐藏（`alpha=0`） | 诚实加载/空态壳（标题+状态文案+抽象无字骨架，零假行/零假按钮） | `stage.js` (`paintContentPageShell`) |
| 底部 AI 控制条 `#ai-control` | 运行态与 `drill` 态显示 | 仅活跃 AI 任务（运行/暂停/未完成/保存失败）保留可见并可点；`drill` 条隐藏 | `aiAnalysis.js`, `aiPanel.js` |
| `#ai-result` DOM 面板 | 摘要/对象卡/清单/恢复/详情 | 仅活跃 AI 任务的进度详情或取消确认弹窗可见；其余概览面板隐藏 | `aiAnalysis.js` |
| 底部扫描停止条 `#scan-stop-bar` | 首页扫描/整理中显示 | 扫描/整理中继续保留可见（不吞停止入口） | `app.js` |
| 全局提示 `#ai-notice` | 正常显示 | 跨页保留不被吞；非概览页证据终态失败主动触发 | `aiAnalysis.js`, `app.js` |
| 设置/关于浮层 | 独立浮层 | 独立浮层，开关不改变 `activePage` | `settingsPage.js`, `app.js`, `flow.js` |

## 5. 改动文件清单

- [tauri-ui/index.html](../index.html)：新增 `#nav-tablist` 语义三页签 DOM 代理（默认 `hidden`）。
- [tauri-ui/style.css](../style.css)：新增 `.nav-tablist` / `.nav-tab-proxy` 透传样式。
- [tauri-ui/js/flow.js](../js/flow.js)：导出 `CONTENT_PAGES`、`CONTENT_PAGE_INDEX`、`PAGE_TRANSITION`、`CONTENT_PAGE_SHELLS`；实现 `activePage` 状态机、可取消短淡入淡出过渡、单下划线插值、返回栈、顶栏路由优先命中与非概览命中/光标隔离门禁。
- [tauri-ui/js/hover.js](../js/hover.js)：按 `activePage` 隔离非概览页的概览悬停目标与物理状态。
- [tauri-ui/js/stage.js](../js/stage.js)：新增 `paintNavFocusRing` 与 `paintContentPageShell`（诚实空态/骨架壳），互动态隔离 Demo 假页绘制，将概览附属画布浮层统一按 `S.ovA` 门禁与淡出。
- [tauri-ui/js/aiPanel.js](../js/aiPanel.js)：支持 `offOverview` 模式下隐藏 `drill` 控制条、保留运行/暂停/未完成/保存失败的 `#ai-control` 控制入口。
- [tauri-ui/js/aiAnalysis.js](../js/aiAnalysis.js)：拆分 `globalHidden` 与 `offOverview`，跨页保活运行/暂停/展开状态与事件接收、冻结 `drill` 推进、隔离概览 DOM/画布与键盘劫持、统计 `staleEventsDropped`。
- [tauri-ui/js/app.js](../js/app.js)：接入 `#nav-tablist` 键盘/焦点/返回栈恢复、非概览页证据失败全局提示、`snapshot().activePage` / `snapshot().nav` 与 `window.__dashao.navigatePage`。
- [tauri-ui/verify/verify-content-nav.mjs](verify-content-nav.mjs)：新增 F1 全项专项验收脚本。
- 已执行 `npm run check:js` 与 `npm run prepare:frontend` 同步 `tauri-ui/dist/`；`tauri-ui/src-tauri/` 零改动。

## 6. 串行实跑结果

| 脚本 / 检查 | 结果 | 关键实测数字与说明 |
|---|---|---|
| `npm run check:js` | PASS | 14 个前端 ES 模块语法全过 |
| `npm run prepare:frontend` | PASS | 同步至 `tauri-ui/dist` |
| `node verify/verify-content-nav.mjs` | **PASS (10/10)** | 过渡常量 `180 ms ≤ 200 ms`；中途改向直达 `103.54 ms`（`cancelled=+4`）；`overview→files` 像素差 `473,211 px`（原为 `0`），`files→recycle` 像素差 `16,004 px`；键盘焦点环像素差 `2,110 px`；切页写命令 `0`、`ready` 态总 IPC `0`、`pending` 态只读回读 `1` 次；AI 运行跨页推进 `25%→60%`、AI 迟包丢弃 `2`、扫描迟包丢弃 `1`；展开跨页返回精确恢复 `drive=C:`, `scanId=2`, `bucket=cache`, `batchIndex=1`, `focusedObjectId=cache_obj_6`, `bladeAng=159.5° (Δ=0°)`, 环心 `(640, 400)`, 焦点恢复 `tour-details`；5 视口环心零漂移；概览拨片悬停与警告详情回归通过 |
| `node verify/verify-hover-motion.mjs` | **PASS** | 全部悬停/光标/拉伸/快照/帧间隔断言通过，零异常 |
| `node verify/verify-resize-layout.mjs` | **PASS** | `ALL AFTER ASSERTIONS PASSED!`，5 尺寸贴边/拖拽/配置输入/AI 运行布局全通过 |
| `node verify/verify-startup-sync.mjs` | **PASS** | 快/中/无总量三速率、splash 零停止钮、错误出口、首页停止/暂停条全通过 |
| `node verify/verify-ai-real.mjs` | **PASS** | 确认气泡、环心锁位、180°/s 巡航、自动重试、断点恢复、1.5s 发布闪现、多视口下钻全通过 |
| `node verify/verify-ai-real.mjs --p4` | **PASS** | P4 追问、灵核、父子互斥、清单与来源栈、40/41/100 项分页全通过 |
| `node verify/verify-drive-switch.mjs` | **PASS** | `allPassed: true`，冷切双门槛、缓存零重扫、换卷失效、中途反点零跳变、AI 锁切盘、证据失败分流全通过 |
| `node verify/verify-evidence-gate.mjs` | **PASS (7/7)** | 棒 1 证据等待、只读回读、错轮丢弃、截断/超时失败分流全通过 |
| `node verify/verify-ai-drill-expand.mjs` | **PASS (50/50)** | 展开棒 A/B/C/D + E1 份额有效性 + E2 稀疏展开全 50 项全绿 |
| `node verify/verify-tab-warn.mjs` | **存量基线失败（非 F1 回退）** | 该旧脚本（提交 `91d2bee`）仅发 `scan-complete` 未补 `scan-enhanced`，在棒 1/棒 2 证据等待门下停留在 `preparingEvidence`（拨片在 `671.86°→674.72°` 爬升且禁用悬停），并非 F1 改动引起；概览停靠拨片悬停与警告详情展开/Esc 收起已在 `verify-content-nav.mjs` Check 10（含 `scan-enhanced`）实测全绿 |
