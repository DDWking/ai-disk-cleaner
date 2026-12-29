# 真实端修复棒 A：AI 分析全程环心锁位验收报告

- 基线提交：`91d2bee`（共享工作区未提交现场，不切分支、不 commit）
- 根因基线：[ai-running-demo-gap.md](ai-running-demo-gap.md) 第 1 节与第 5 节 A
- 范围边界：仅修复 AI 分析全流程中的圆环横移与默认信息层最小非遮挡边界；不改进度事件→角度直写（棒 B）、不做标签动态避让（棒 C）、不改运行卡视觉与文案层级（棒 D）、不动 `js/demo/`、不动后端、不改 `y=400` 基线与主环半径 `208`、不改 `flow.js` 证据尾段/morph 与 `driveSwitch` 控制权。

## 1. 三判定分类表（`aiAnalysis.js`）

将原先混为一谈的 `isDomPanelView` + 无条件 `lane` 拆分为三个显式判定：
- **判定 1 `takesAnalysisStage(s)`**：分析是否接管主画面（清除画布气泡与固定底条、置位 `S.analysisPanel=true` 供 `hover.js:165` 屏蔽停靠拨片点击、接管拨片角度/环心读数、`analysisDrill` 与 `orb.draw`）。
- **判定 2 `isDomPanelView(s)`**：是否显示 DOM 详情卡片/底条（`#ai-result` / `#ai-control`）。
- **判定 3 `needsSplitLane(s)`**：是否需要左右分栏（`lane`，允许左移 `S.poseC.cx` 腾出 268–382 px 独立阅读区）。

| 视图 / 子态 | 状态条件（`s.view` / `s.mode` / `s.question`） | 接管画面 `takesAnalysisStage` | 显示 DOM 详情/底条 `isDomPanelView` | 需要分栏 `needsSplitLane` | 布局模式与说明 |
|---|---|---|---|---|---|
| 首页待机 / 关闭摘要后 | `!s \|\| !s.view` | 否 | 否 | 否 | `none`；`realScan` 原位 `(640, 400)`，有 `receipt`/`recovery` 时就绪气泡按钮改「查看分析」/「查看断点」 |
| 首次准备中 | `view==='loading' && mode==='new'` | 否 | 否 | 否 | `none`；保持画布就绪气泡，按钮置「准备中…」禁用 |
| 首次确认气泡 | `view==='confirming'` | 否（画布冒泡气泡） | 否 | 否 | `none`；`decorate` 注入原位 `confirming` 画布气泡后返回，DOM 面板保持 `hidden` |
| 启动回执至首包前 | `view==='progress' && job.phase==='preparing'`（`!job.progress`） | **是** | **是**（卡片显示「正在准备」，首包前底条为空隐藏） | **否（锁位原位）** | `overlay` / `overlay-top`；继承 `realScan` pose 原位 |
| 运行 / 补证 / 暂停中 / 已暂停 | `view==='progress'`（`running` / `refining` / `pausing` / `paused`） | **是** | **是**（卡片 + 底部暂停/继续胶囊） | **否（锁位原位）** | `overlay` / `overlay-top`；环心锁位，`S.analysisPanel=true` 继续由 `hover.js:165` 锁拨片 |
| 不完整 / 自动补齐 / 保存中 / 保存失败 / 取消中 | `view==='progress'`（`incomplete` / 自动补齐两轮 / `saving` / `saveFailed` / `cancelling`） | **是** | **是**（卡片，按 phase 显示底条） | **否（锁位原位）** | `overlay` / `overlay-top`；全程不推环 |
| 取消丢稿二次确认 | `view==='progress' && question==='cancel'` | **是** | **是**（卡片，无底条） | **否（锁位原位）** | `overlay` / `overlay-top`；确认后取消并回到原位就绪态 |
| 发布摘要（含 1.5s 100% 闪现、闪现后、历史版本折叠列表、附带断点与清除确认） | `view==='summary'`（含 `question==='clear'`） | **是** | **是**（卡片，无底条） | **否（锁位原位）** | `overlay` / `overlay-top`；保持 `analysisDrill=true`、`orb.draw`、扇区点击分桶与历史版本切换 |
| **断点入口专页（单独判定）** | `view==='recovery'`（含 `question==='clear'`） | **是** | **是**（卡片，无底条） | **否（锁位原位）** | **单独判定为原位锁心**：重启/重扫后 `prepare('history')` 可能自动落入 `recovery`，锁位原位避免进入首页即推环，且文案简短在边界卡内完整可达 |
| **断点续跑准备 & 二级确认（单独判定）** | `view==='loading' && mode!=='new'`；`view==='confirm'` | **是** | **是**（卡片，无底条） | **否（锁位原位）** | **单独判定为原位锁心**：衔接 `recovery → loading → confirm → progress` 全链均保持 `(640, 400)`，消除确认→运行时的回中跳变 |
| **历史版本专页/切换（单独判定）** | `summary`/`recovery` 内 `versions` `<details>` 切换 | **是** | **是** | **否（摘要态锁心）→ 是（进入对象卡分栏）** | 历史版本无独立 `view` 枚举，在 `summary`/`recovery` 内以折叠列表展示并切换回 `summary`（原位锁心）；用户显式点击扇区或「查看全部」进入 `cards` 时切分栏 |
| 对象下钻阅读 | `view==='cards'` | **是** | **是**（独立阅读分栏卡） | **是（分栏 `lane`）** | `lane`；允许 35% 宽（268–382 px）并左移圆环，保持 `analysisDrill=true` 与 `orb` 顶栏吸附 |
| 核对清单 | `view==='plan'` | **是** | **是**（独立阅读分栏卡） | **是（分栏 `lane`）** | `lane`；允许分栏，`orb` 吸附顶栏；关闭回 `summary` 时立刻清除分栏并回中 |

`sync(settingsVisible)` 通过独立内部状态 `stageHidden = settingsVisible || !!flow.state.startup || flow.state.stage === 'config' || isSwitching()` 驱动面板与底条显隐，`decorate` 依据 `!takesAnalysisStage(s) || stageHidden` 判断是否接管，而非仅依赖 `panel.hidden`。

## 2. `layoutKey` 规则

`decorate` 中由 `computePanelLayout(s, m, offset)` 统一计算布局参数，`layoutKey` 编码为：

```text
`${layout.mode}/${layout.compact ? 1 : 0}/${m.vpW}/${m.vpH}/${scale}/${m.stageX}/${m.stageY}/${m.headerTopY}/${layout.width}/${layout.panelTop}/${layout.panelRight}/${layout.maxHeight}`
```

- 包含布局模式 `layout.mode`（`'lane'` / `'overlay'` / `'overlay-top'`）与窄视口紧凑标志 `layout.compact`（`0` / `1`），以及完整视口/舞台/顶栏偏移与最终几何尺寸。
- 退出 DOM 视图（`update` 进入非 DOM 态）或会话作废（`invalidate`）时重置 `layoutKey = null`、`renderedCompactOverlay = false` 并移除 `data-layout` / `data-compact`。
- 同视口从 `cards` / `plan`（`lane`）切回 `summary`（`overlay` / `overlay-top`）时，`layoutKey` 必然变化，同帧恢复非分栏 `width`/`top`/`right`/`maxHeight`；且 `S.poseC.cx` 仅在 `layout.mode === 'lane'` 时写入，切回原位后无任何旧 `lane` 残留。

## 3. 默认信息层最小边界处理（不挡路，不提前做棒 D）

1. **右侧安全边界（`overlay`）**：基于居中圆环逻辑几何（`cx=640, cy=400, rOut=208`，拨片扫掠半径 `252`，外标签牵引点 `238 + 8 + 5 字中文 ~68` = `954`，取 `RING_LABEL_SAFE_RIGHT = 958`）计算右侧可用净宽 `availSideW = floor((vpW - inset) - ceil(stageX + 958 * scale))`，宽度收敛为 `min(316, max(156, availSideW))`；顶边 `vpTop = max(headerTopY + 34, round(72 * scale))` 避开 26 px 标题栏；`maxHeight = max(120, floor(barVpTop - vpTop - 10))` 保证下沿不侵入底部 `#ai-control` 胶囊带。
2. **窄高视口顶部口袋（`overlay-top`，如 `720×900`）**：当右侧净宽 `< 220` 且圆环/拨片/上标签上方空区高度 `availTopH = floor(stageY + (400 - 266) * scale) - vpTop - 10 >= 180` 时，卡片停靠于顶栏右侧（`TOPBAR_SAFE_RIGHT = 468`）与圆环上方之间的安全空区，宽度放宽至最高 `316`（实测 `302 px`），与顶栏、圆环、拨片及标签互不接触。
3. **盒模型精确化**：`#ai-result` 增加 `box-sizing: border-box`，消除原先 2 px 边框导致的实际外宽超算。
4. **窄视口长计数折叠（`compactOverlay`：`width <= 214`，命中 `720×450` 与 `854×533@1.5`）**：`aiPanel.js` 的 `progress()` 保留主行「已核对 X/Y 项」、阶段标题、异常/存储告警、自动补齐提示、失败原因折叠与全部操作按钮，将长计数明细（其中缓存、失败/未开始/核对中、请求/token、已保存未发布）收进可展开 `<details class="ai-compact-details" data-detail="compact">`，并按 `data-detail` 保留展开态；`style.css` 仅对 `#ai-result[data-compact="1"]` 做最小紧凑字号与内边距收紧，不改非窄视口卡片样式、不越界做棒 D。

## 4. 改动文件与函数清单

| 文件 | 改动函数 / 规则 | 变更摘要 |
|---|---|---|
| [aiAnalysis.js](../js/aiAnalysis.js) | `takesAnalysisStage`、`isDomPanelView`、`needsSplitLane`、`computePanelLayout`、`invalidate`、`sync`、`update`、`decorate`、`snapshot` | 拆分三判定；引入 `overlay` / `overlay-top` / `lane` 布局计算与带模式的 `layoutKey`；仅 `lane` 写 `S.poseC.cx`；`snapshot()` 新增只读 `layoutMode`；按 `layout.compact` 切换窄视口折叠重绘 |
| [aiPanel.js](../js/aiPanel.js) | `versions`、`progress`、`cards`、`renderAnalysis` | 支持 `options.compactOverlay`，窄视口 `progress` 长计数收进 `<details class="ai-compact-details">`；为各 `<details>` 标 `data-detail` 以在刷新时稳定保留展开状态 |
| [style.css](../style.css) | `#ai-result:not([hidden])`、`#ai-result[data-compact="1"]` | `#ai-result` 增 `box-sizing: border-box`；新增 `data-compact="1"` 窄视口最小边界紧凑规则 |
| [verify-ai-real.mjs](verify-ai-real.mjs) | `install`（`deferFirstPacket` / `releaseFirstPacket` / `screenPose` / `measureSceneBounds`）、`assertRingLocked`、测试 7/8/16/17 | 新增六态（`ready`/`confirming`/`首包前`/`running`/`paused`/`incomplete`/`saving`/`summary`/`关闭摘要后`）环心 Δcx=Δcy=ΔR=0（容差 0.01）断言、`cards`/`plan` 分栏与关闭回中断言、六视口实测非遮挡与窄视口展开不推环断言及截图落盘 |
| [verify-ai-review.mjs](verify-ai-review.mjs) | `verifyReview` | 新增 P4 下 `running`/`summary` 锁心、`cards`/`plan` 分栏、关闭回 `summary` 复原居中（容差 0.01）断言 |
| `tauri-ui/dist/*` | `npm run prepare:frontend` 同步产物 | 同步最新 `index.html`、`style.css`、`js/` 至 `dist/` |

> **既有断言变更记录**：未放宽任何既有阈值；既有 `verify-ai-real.mjs` 与 `verify-ai-review.mjs` 全部原有断言保持原样通过（含 `cards` 四视口 `clearance >= 0`），仅**新增**环心锁位、分栏切换/回中与六视口非遮挡断言。

## 5. 逐态环心锁位与分栏回中实测（`960×600` & `1280×800`）

原始数据：[measurements.json](ai-running-gap/ring-lock/measurements.json)

### 5.1 `960×600` 逐态投影（基准 `ready`: `cx=480, cy=300, R=156`）

| 状态 | 布局模式 | 投影 `(cx, cy)` | 半径 `R` | `Δcx` | `Δcy` | `ΔR` | 结论 |
|---|---|---:|---:|---:|---:|---:|---|
| `ready` | `none` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | 基准 |
| `confirming` | `none` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | PASS |
| 首包前 `preparing` | `overlay` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | PASS |
| `running` | `overlay` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | PASS |
| `paused` | `overlay` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | PASS |
| `incomplete` | `overlay` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | PASS |
| `saving` | `overlay` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | PASS |
| `summary`（有效回执后） | `overlay` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | PASS |
| 显式打开 `cards` | `lane` | `303.00, 300.00` | `156.00` | `−177.00` | `0` | `0` | 分栏生效 |
| 显式打开 `plan` | `lane` | `303.00, 300.00` | `156.00` | `−177.00` | `0` | `0` | 分栏生效 |
| 关闭 `plan → cards → summary` | `overlay` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | 回中无残留 |
| 关闭 `summary` 后 | `none` | `480.00, 300.00` | `156.00` | `0` | `0` | `0` | PASS |

### 5.2 `1280×800` 对照留存帧

- [ready (640,400)](ai-running-gap/ring-lock/1280x800-ready.png) · [confirming (640,400)](ai-running-gap/ring-lock/1280x800-confirming.png) · [首包前 preparing (640,400)](ai-running-gap/ring-lock/1280x800-pre-packet.png) · [running (640,400)](ai-running-gap/ring-lock/1280x800-running.png)
- [paused (640,400)](ai-running-gap/ring-lock/1280x800-paused.png) · [summary (640,400)](ai-running-gap/ring-lock/1280x800-summary.png) · [cards 分栏 (437,400)](ai-running-gap/ring-lock/1280x800-cards-lane.png) · [关闭 cards 回中 (640,400)](ai-running-gap/ring-lock/1280x800-after-close-cards.png)

## 6. 六视口环心同坐标与非遮挡量测（`running` 态）

| 视口 / DPR | 环心 `(cx, cy)` / `R` | `Δcx, Δcy, ΔR` | 布局模式 | 面板 `(left, top, w×h)` | 距圆环净空 | 距拨片区净空 | 压标签 / 压底条 / 压顶栏 / 横向溢出 | 截图 |
|---|---:|---:|---|---:|---:|---:|---|---|
| `1280×800 @1` | `640.0, 400.0` / `208.00` | `0, 0, 0` | `overlay` | `958, 72, 302×228.5` | `+125.2 px` | `+81.2 px` | `0 / false / false / 0` | [vp-1280x800.png](ai-running-gap/ring-lock/vp-1280x800.png) |
| `960×600 @1` | `480.0, 300.0` / `156.00` | `0, 0, 0` | `overlay` | `719, 54, 226×228.5` | `+83.6 px` | `+50.6 px` | `0 / false / false / 0` | [vp-960x600.png](ai-running-gap/ring-lock/vp-960x600.png) |
| `720×450 @1` | `360.0, 228.0` / `115.44` | `0, 0, 0` | `overlay`（`compact=1`） | `537, 40, 172×148.1` | `+66.0 px` | `+41.6 px` | `0 / false / false / 0`（展开明细仍 0 重叠） | [vp-720x450.png](ai-running-gap/ring-lock/vp-720x450.png) |
| `720×900 @1` | `360.0, 450.0` / `117.00` | `0, 0, 0` | `overlay-top` | `407, 41, 302×210.3` | `+87.2 px` | `+62.5 px` | `0 / false / false / 0` | [vp-720x900.png](ai-running-gap/ring-lock/vp-720x900.png) |
| `1360×620 @1` | `680.0, 310.0` / `161.20` | `0, 0, 0` | `overlay` | `1028, 56, 316×228.5` | `+187.7 px` | `+153.6 px` | `0 / false / false / 0` | [vp-1360x620.png](ai-running-gap/ring-lock/vp-1360x620.png) |
| `854×533 @1.5` | `427.0, 267.5` / `138.06` | `0, 0, 0` | `overlay`（`compact=1`） | `639, 48, 202×148.1` | `+85.6 px` | `+56.4 px` | `0 / false / false / 0`（展开明细仍 0 重叠） | [vp-854x533@1.5.png](ai-running-gap/ring-lock/vp-854x533@1.5.png) |

## 7. 串行回归结果与存量前后对比

所有脚本均串行实跑，改前基线与改后均无存量失败脚本：

| 检查项 | 改前基线 | 改后结果 | 耗时 | 备注 |
|---|---|---|---|---|
| `npm run prepare:frontend` | — | **PASS (exit 0)** | `0.72s` | 同步 `tauri-ui/dist/` |
| `npm run check:js`（含 `aiPanel.js`） | PASS (exit 0) | **PASS (exit 0)** | `1.32s` | 全部前端 JS 语法通过 |
| `node verify/verify-ai-real.mjs` | PASS (exit 0) | **PASS (exit 0)** | `15.10s` | 89 项断言全绿（含六态锁心、分栏回中、六视口非遮挡） |
| `node verify/verify-ai-real.mjs --p4` | PASS (exit 0) | **PASS (exit 0)** | `7.60s` | 27 项断言全绿（含 P4 锁心、下钻/清单分栏与关闭回中） |
| `node verify/verify-drive-switch.mjs` | PASS (exit 0) | **PASS (exit 0)** | `12.00s` | 切盘飞行/落定/缓存/AI 锁门禁全绿 |
| `node verify/verify-drive-cache-ai.mjs` | PASS (exit 0) | **PASS (exit 0)** | `2.95s` | 切盘缓存复用与票据校验全绿 |
| `node verify/verify-evidence-gate.mjs` | PASS (exit 0) | **PASS (exit 0)** | `9.36s` | 证据门禁与只读回读全绿 |
| `node verify/verify-evidence-tail.mjs` | PASS (exit 0) | **PASS (exit 0)** | `4.70s` | 证据尾段与自动补扫全绿 |
| `node verify/verify-startup-sync.mjs` | PASS (exit 0) | **PASS (exit 0)** | `5.38s` | 启动三速率同步与无停止条全绿 |
| `node verify/verify-drive-scan-demo.mjs` | PASS (exit 0) | **PASS (exit 0)** | `1.97s` | 切盘演示原型回归全绿 |
