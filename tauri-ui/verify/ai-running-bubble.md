# 真实端修复棒 D：AI 运行气泡、底部固定条与详情入口验收报告

- 基线：棒 A 环心锁位（[ai-running-ring-lock.md](ai-running-ring-lock.md)）、棒 B 进度平滑（[ai-running-smooth.md](ai-running-smooth.md)）与差距基线（[ai-running-demo-gap.md](ai-running-demo-gap.md) 第 4–5 节 D）；棒 C 标签避让已由用户拍板跳过，本棒未触碰标签几何。
- 拍板落地：拍板 2=A（气泡内零按钮、底部固定条旁留独立「详情」入口、暂停后底条收起且静态气泡贴拨片给继续/取消），不改后端、不动 `js/demo/` 金标、不改计数/token/未发布/自动补两轮语义、不 commit/切分支。
- 原始数据与留存帧：[bubble-measurements.json](ai-running-gap/bubble/bubble-measurements.json) · [1280×800 运行气泡](ai-running-gap/bubble/1280x800-running-bubble.png) · [1280×800 详情展开](ai-running-gap/bubble/1280x800-details-open.png) · [1280×800 暂停静态气泡](ai-running-gap/bubble/1280x800-paused-static-bubble.png) · [1280×800 保存失败气泡](ai-running-gap/bubble/1280x800-save-failed.png) · [720×450 窄窗详情薄层](ai-running-gap/bubble/720x450-details-band.png) · [720×900 竖窗详情顶区](ai-running-gap/bubble/720x900-details-top.png)

## 1. 运行气泡与底部固定条：锚点公式与测宽策略

### 1.1 运行小气泡（Canvas `S.aiBubble`，`aiAnalysis.js`）
- **锚点与缩放公式**：直接复用舞台逻辑坐标系（`1280×800`，渲染时由 `stage` 按 `stageX + x * viewScale`、`stageY + y * viewScale` 等比投影，不写死 1280 CSS 像素）：
  - 锚点常量：`RUNNING_BUBBLE_ANCHOR = { x: 900, y: 176 }`，高度 `RUNNING_BUBBLE_H = 64`，圆角 `r = 16`，气泡内 `buttons = []`（严格零按钮）。
  - 水平定位：`x = Math.max(24, Math.min(900, 1256 - w))`；在 `w <= 356`（覆盖 3–6 位大计数）下恒定等于 `900`，与 Demo `FIXED_ANCHOR (900, 176)` 逐逻辑像素对齐。
  - 短刺尾巴：复用 `flow.js` 导出的 `fixedBubbleShortTail(x, y, w, h)`，从气泡边朝环心 `(640, 400)` 射出 18 逻辑 px 短刺，不穿环追拨片。
- **一次测宽定稳策略（`measureRunningBubbleWidth`）**：
  - 在作业开始后首次拥有真实 `L.measureText` 度量时，按 `digits = Math.max(3, String(Math.max(scope.total, progress?.total, 999)).length)` 构造最大可能占位文案：
    - 第一行占位：`已核对 ${'9'.repeat(digits)}/${'9'.repeat(digits)} · 其中缓存 ${'9'.repeat(digits)}`（`13px / 600`）
    - 第二行占位：`失败 ${'9'.repeat(digits)} · 未开始 ${'9'.repeat(digits)} · 核对中 ${'9'.repeat(digits)}`（`11.5px / 500`）
    - 阶段文案占位：`正在保存建议`、`等待首批进度…`、`正在统计范围进度…`
  - 算得 `w = clamp(ceil(34 + maxLineW + 20), 205, 356)` 并一次性缓存到 `job.bubbleW`；同作业后续任意进度包不再重新测宽。超长异常短句使用 `truncateToFit` 裁切保护，绝不撑宽或重排。
- **两行文案与硬错误不隐藏**：
  - 总数已知（`p.total > 0`）：第一行 `已核对 ${checked}/${total} · 其中缓存 ${cached}`；正常态第二行 `失败 ${failed} · 未开始 ${notStarted} · 核对中 ${checking}`。
  - 总数未知（首包前 `preparing` 或 `total === 0`）：第一行仅报阶段文字（如 `正在准备` / `正在核对`），第二行报阶段辅助句（`等待首批进度…` / `正在统计范围进度…`），不显示假 `0/0` 或 `%`。
  - 硬错误（`storageWarning` / `error` / `syncError`）：气泡切换 `tone = 'warn'`、图标 `bang`，第二行改为告警色可见短句（如 `存储异常 · ${storageWarning}`），同时调用 `notify(...)` 在 `#ai-notice` 展示完整告警，绝不折叠进详情吞掉。
- **逐包实测（`verify-ai-real.mjs` 19A，1280×800）**：跨 `preparing-no-packet` → `unknown-total` → `0%` → `59-failed` → `3-digit-counts (333/999)` → `back-to-59-failed` 共 6 包，`x = 900`、`y = 176`、`w = 234`、`h = 64`、`buttons = 0` 全程完全不变，**锚点漂移 `(0, 0)`（≤ 1 逻辑 px）、宽度重排 `0 px`**。

### 1.2 底部固定条（原生 DOM `#ai-control`，`aiAnalysis.js` + `aiPanel.js`）
- **几何公式（对齐 Demo `fixedAction: cx=640, top=706, h=46`）**：
  - 缩放比例：`barScale = Math.max(0.78, Math.min(1.25, viewScale))`（经 `--ai-bar-scale` 同步到 CSS `transform: translateX(-50%) scale(var(--ai-bar-scale))`）。
  - 垂直定位：`barVpTop = Math.min(m.stageY + 706 * viewScale, m.vpH - 46 * barScale - 8)`，`bar.style.top = barVpTop - m.stageY`；水平 `left: 50%` 始终对齐舞台中心。
  - 基准 `1280×800` 实测：`left=521.56, top=706, width=236.88, height=46, cx=640`，与 Demo 误差 `0 px`。
- **文案与挂载时机**：
  - 运行态（`running` / `refining` / `saving` / 自动补齐进行中）显示状态点 + `分析中` + 原生按钮 `详情`（`data-action="details"`，含 `aria-expanded`）+ 橙色主按钮 `暂停`（`data-action="pause"`）；`pausing` 期文案 `暂停中` 且禁用暂停钮。
  - 同模式刷新时**原地更新** `#ai-control` 文本与属性，不重建 DOM 节点，保证悬停态与键盘焦点逐包不断裂。
  - **首包前 `preparing` 挂载时机说明**：本棒按范围约定保持首包前（`!j.progress`）底条不挂载（`#ai-control` 隐藏）的既有行为，首个进度包到达后立即挂载。
  - 进入 `paused` / 稳定 `incomplete` / `saveFailed` / `cancelling` 或打开 `丢弃本轮草稿？` 确认时，底条整体清空收起（`hidden = true`）。

## 2. 详情展开视图定位规则（各视口实测）

点击底条「详情」切换 `s.detailsOpen`：
- 展开时隐藏画布运行气泡、显示 `#ai-result`（含标题 `分析详情 · {阶段}`、`×` 关闭钮、计数摘要、请求与 token 用量含 `（部分上报）` / `token 未上报`、自动补齐轮次、已保存未发布/存储异常状态、可滚动失败原因列表 `.ai-gap-list` 与底部「取消本轮」→ 既有丢稿确认）；底条保持可见可用。
- 关闭（点 `×`、再点底条「详情」、或按 `Esc`）回到运行气泡态。
- `needsSplitLane(s)` 严格仅对 `cards` / `plan` 为真，详情展开不触发 `lane` 分栏，全视口环心 `Δcx = Δcy = ΔR = 0`。
- 逐包更新时 `renderAnalysis` 依据 `panel.dataset.view` 与 `panel.dataset.mode` 保留 `article.scrollTop`、`.ai-gap-list.scrollTop`（实测 `180 → 180 px`）及全部 `<details>` 的展开/手动收起态。

| 视口 / DPR | 详情布局模式 | 详情面板 `(left, top, w×h)` | 底部条 `(left, top, w×h)` | 环心 `Δcx, Δcy, ΔR` | 规则说明 |
|---|---|---:|---:|---:|---|
| `1280×800 @1` | `overlay` | `958, 72, 302×445.7` | `521.6, 706.0, 236.9×46.0` (`cx=640`) | `0, 0, 0` | 右侧覆盖层，避开圆环/拨片/标签/底条 |
| `960×600 @1` | `overlay` | `719, 54, 226×465.0` | `387.6, 529.5, 184.8×35.9` (`cx=480`) | `0, 0, 0` | 右侧覆盖层，底条与详情双命中通过 |
| `960×900 @1` | `overlay` | `719, 54, 226×486.8` | `387.6, 679.5, 184.8×35.9` (`cx=480`) | `0, 0, 0` | 右侧覆盖层，`verify-resize-layout` 通过 |
| `1360×620 @1` | `overlay` | `1028, 56, 316×445.7` | `587.6, 547.1, 184.8×35.9` (`cx=680`) | `0, 0, 0` | 宽屏右侧安全口袋（封顶 `316 px`） |
| `720×900 @1` | `overlay-top` | `407, 41, 302×249.0` | `267.6, 622.1, 184.8×35.9` (`cx=360`) | `0, 0, 0` | 窄高窗顶部口袋（顶栏右侧、圆环正上方） |
| `720×450 @1` | `overlay-band` | `11, 46, 698×113.0` | `267.6, 397.8, 184.8×35.9` (`cx=360`) | `0, 0, 0` | 窄矮窗顶栏下方全宽薄层；底沿 `159 <= discTop 163.6`，不挡环心与底条 |
| `854×533 @1.5` | `overlay-band` | `13, 50, 828×136.0` | `334.6, 470.6, 184.8×35.9` (`cx=427`) | `0, 0, 0` | 高 DPI 窄窗全宽薄层；底沿 `186 <= discTop 189.2`，不挡环心与底条 |

## 3. 暂停静态气泡路由表与键盘可达规则

暂停、稳定未完成（无自动补齐定时器）或本机保存失败时，底条收起并在拨片旁以 `solveStaticBubblePos` 避开圆环/拨片外圈（`r=260`）与左上顶栏绘制静态画布气泡（高 `98`、尾巴指向当前静止拨片尖端）。

`flow.js` 通过 `createFlow({ onBubbleAction })` 将真实模式下原先被 Demo 拦截的 `resume` / `retry` / `cancel` / `sync` 动作显式路由到 `analysis.handleBubbleAction(key)`（不再走 Demo 时间轴跳转），并在 `handleClick` 中对 `running` / `paused` / `incomplete` / `saveFailed` 气泡空白区域直接吞掉点击（零副作用）。

| 阶段（`kind`） | 气泡文案口径 | 动态按钮集合（按当前能力） | 按钮 `key` | 真实路由目标 |
|---|---|---|---|---|
| `paused` | 行 1：`已暂停 · {pct}% · 不会发布建议`<br>行 2：`已保存 {saved} 项 · 未发布`（有失败时附失败数；有硬错误时直接显告警） | `继续`（主墨色胶囊）、`重试失败项`（仅 `failed > 0`）、`取消` | `resume` / `retry` / `cancel` | `control(s,'resume')` → `ai_resume`<br>`control(s,'retry')` → `ai_retry_failed`<br>`askCancel(s)` → 丢稿确认 DOM → `ai_cancel` |
| `incomplete`（非自动补齐中） | 行 1：`{n} 项失败/未开始 · 补齐前不发布`<br>行 2：`已保存 {saved} 项 · 补齐缺口后才会发布建议` | `继续未开始`（仅 `notStarted+checking > 0`）、`重试失败项`（仅 `failed > 0` 且未满 2 轮）、`取消` | `resume` / `retry` / `cancel` | `control(s,'resume')` → `ai_resume`<br>`control(s,'retry')` → `ai_retry_failed`<br>`askCancel(s)` → 丢稿确认 DOM → `ai_cancel` |
| `saveFailed` | 行 1：`本机保存失败 · 建议未发布`<br>行 2：错误详情（且同步 `#ai-notice` 可见不折叠） | `仅重试本机保存`（橙色主胶囊）、`取消` | `resume` / `cancel` | `control(s,'resume')` → `ai_resume`（零模型目标仅重存）<br>`askCancel(s)` → 丢稿确认 DOM → `ai_cancel` |
| 任一静态态含 `syncError` | 行 2 直接展示同步异常 | 追加 `同步进度` | `sync` | `resync(s, j)` → `ai_snapshot` |

- **键盘显式激活（与棒 4 `confirming` 同模式）**：
  - 底条「详情」「暂停」为原生 `<button>`，支持 `focus` + `Enter`/`Space` 激活（已用 CDP `Input.dispatchKeyEvent` 实测通过）。
  - 静态画布气泡支持 `Tab` / `Shift+Tab` / `ArrowLeft` / `ArrowRight` 循环切换 `bubbleFocusKey`（联动 `hover.js` 焦点高亮），仅在存在显式焦点时按 `Enter` / `Space` 激活对应按钮；未聚焦 `Enter`/`Space` 及点击气泡空白区均零触发。

## 4. 样式修复说明（棒 A 发现 #1 及连带呈现）

1. **底部橙色「暂停」hover 变米色修复（`style.css`）**：
   - 原因：旧规则 `#ai-result button:enabled:hover, #ai-control button:enabled:hover`（特异性 `1,2,1`）覆盖了 `.scan-stop-btn:hover`（特异性 `0,2,0`），导致悬停橙色「暂停」按钮时背景被覆盖为 `#f4ebdc` 米色、白字不可读。
   - 修复：将米色 hover 限定在 `#ai-result button:enabled:hover`，为 `#ai-control .scan-stop-btn:enabled:hover` 显式保留 `#f56218` 橙底 + `#fffdf9` 白字，为 `#ai-control .ai-bar-detail-btn:enabled:hover` 与 `[aria-expanded="true"]` 独立配置对比态。
   - 实测（CDP `mouseMoved` 悬停暂停钮）：`matchesHover = true`、`backgroundColor = rgb(243, 90, 15)`、`color = rgb(255, 253, 249)`，橙底白字清晰可读。
2. **`#ai-notice` 顶中浮层防遮挡（`style.css`）**：将 `#ai-notice` 从 `bottom: 11%` 迁至 `top: 30px` 居中并合并重复声明，避免与底部固定条及下象限停靠的暂停/保存失败静态气泡重叠。
3. **`check:js` 遗漏补齐（`package.json`）**：按棒 B 遗漏记录补入 `js/aiPanel.js` 与 `js/aiOrb.js`，`npm run check:js` 一次性通过。

## 5. 改动文件清单

| 文件 | 改动摘要 |
|---|---|
| [aiAnalysis.js](../js/aiAnalysis.js) | 新增运行小气泡一次测宽/固定锚点 `(900,176)` 构建、静态暂停/未完成/保存失败气泡构建与避障、Demo 对齐底条几何（`y=706, h=46`）、详情 `detailsOpen` 开关与 `overlay-band` 窄窗薄层、硬错误气泡/notice 可见同步、`handleBubbleAction` 路由及静态气泡键盘导航 |
| [aiPanel.js](../js/aiPanel.js) | 退役 `progress` 大卡，拆分为原地复用的 `renderProgressBar`（`分析中` + `详情` + `暂停`）与详情渲染 `progressDetails`（保留 `.ai-gap-list` 滚动位置与 `<details>` 开关态）；`summary`/`cards`/`plan`/P4 追问与清单未动 |
| [flow.js](../js/flow.js) | 导出 `fixedBubbleShortTail`；`createFlow` 增 `onBubbleAction` 显式路由 `resume`/`retry`/`cancel`/`sync`；吞掉 `running`/`paused`/`incomplete`/`saveFailed` 气泡空白点击 |
| [app.js](../js/app.js) | `createFlow` 接入 `onBubbleAction: (key) => analysis.handleBubbleAction(key)` |
| [style.css](../style.css) | 修复 `#ai-control` 橙色暂停 hover 特异性覆盖；新增 `.ai-bar-detail-btn`、`.ai-pause-icon`、`.ai-gap-list`、`overlay-band` 紧凑规则；合并并上移 `#ai-notice` 至 `top: 30px` |
| [package.json](../package.json) | `check:js` 补上 `js/aiPanel.js` 与 `js/aiOrb.js` |
| [verify-ai-real.mjs](verify-ai-real.mjs) | 适配新运行气泡/静态气泡交互契约并新增 19A–19E 棒 D 全项验收（共 119 项断言）与截图/量测落盘 |
| [verify-resize-layout.mjs](verify-resize-layout.mjs) | 补齐既有 mock 缺失的 `scan-enhanced` 握手并新增第 4 阶段 6 视口运行气泡/底条/详情覆盖层断言 |
| [verify-drive-cache-ai.mjs](verify-drive-cache-ai.mjs)、[verify-drive-switch.mjs](verify-drive-switch.mjs) | 按新交互契约调整取消入口点击（运行态经「详情→取消本轮」，暂停态经静态气泡「取消→确认取消」），未放宽任何断言 |
| [verify-hover-motion.mjs](verify-hover-motion.mjs) | 补齐既有 mock 缺失的 `scan-enhanced` 握手（2 处），完整跑通悬停/光标/命中回归 |
| `tauri-ui/dist/*` | `npm run prepare:frontend` 同步产物 |

## 6. 串行回归结果与存量前后对比

全部 12 步严格串行实跑，全部 `exit=0`：

| 检查项 | 改前基线说明 | 改后结果 | 耗时 | 备注 |
|---|---|---|---|---|
| `npm run prepare:frontend` | PASS | **PASS (exit 0)** | `0.68s` | 同步 `tauri-ui/dist/` |
| `npm run check:js`（含 `aiPanel.js`、`aiOrb.js`） | PASS（此前遗漏 2 文件） | **PASS (exit 0)** | `1.59s` | 全部 11 个前端 JS 语法通过 |
| `node verify/verify-ai-real.mjs` | PASS（棒 B：101 项） | **PASS (exit 0, 119 项)** | `26.96s` | 棒 A 锁心 + 棒 B 平滑 + 棒 D 气泡/底条/详情/路由/键盘/hover 全绿 |
| `node verify/verify-ai-real.mjs --p4` | PASS（27 项） | **PASS (exit 0, 27 项)** | `9.98s` | P4 下钻/追问/灵核/清单/锁心全绿 |
| `node verify/verify-resize-layout.mjs --phase=after` | 存量失败（旧 mock 缺 `scan-enhanced` 致 Stage 3a `cursor=default`） | **PASS (exit 0)** | `6.96s` | 补 `scan-enhanced` 并新增 6 视口运行气泡/底条/详情断言全绿 |
| `node verify/verify-drive-cache-ai.mjs` | PASS | **PASS (exit 0)** | `3.11s` | 切盘缓存复用与票据绑定全绿 |
| `node verify/verify-drive-switch.mjs` | PASS | **PASS (exit 0)** | `14.93s` | 切盘飞行/缓存/AI 锁门禁与暂停取消解锁全绿 |
| `node verify/verify-evidence-gate.mjs` | PASS | **PASS (exit 0)** | `9.73s` | 证据门禁与只读回读全绿 |
| `node verify/verify-evidence-tail.mjs` | PASS | **PASS (exit 0)** | `5.64s` | 证据尾段与自动补扫全绿 |
| `node verify/verify-startup-sync.mjs` | PASS | **PASS (exit 0)** | `6.54s` | 启动三速率同步与无停止条全绿 |
| `node verify/verify-drive-scan-demo.mjs` | PASS | **PASS (exit 0)** | `2.53s` | 切盘演示原型全绿 |
| `node verify/verify-hover-motion.mjs` | 存量失败（旧 mock 缺 `scan-enhanced` 致 `cursor=default`） | **PASS (exit 0)** | `26.28s` | 补 `scan-enhanced` 后悬停动效、双向命中与帧率全绿 |
