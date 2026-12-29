# 真实端展开 E2：展开圆环稀疏桶呈现（微项实名、余量底纹、三段图例）验收报告 · 2026-12-30

- **基线**：`HEAD 1c0886a` + 工作区既有棒 B2 / 启动 1–5 / 展开 A–D / E1 未提交改动（不 commit、不切分支）
- **方案基线**：[demo-content-gap.md](demo-content-gap.md) 第 3 节末、第 5 节 E2 与决策 1（保留全桶分母 `T`、微项实名带可点标签、余量明确说明、不默认归一满圈），及 E1 报告 [ai-drill-fixE1-attribution.md](ai-drill-fixE1-attribution.md)
- **红线核对**：
  - 未改动 E1 份额可信度判定逻辑与 `tauri-ui/src-tauri/*` 后端代码；
  - 未新增或修改 Tauri IPC 命令与权限白名单；
  - 未改动 `tauri-ui/js/aiDrillTour.js` 领飞运动学、队列语义与锁位；
  - 未改动 `tauri-ui/js/demo/*`；
  - 保持零预选（`selected = 0`）、不新增 `add` 权限、不自动触发 `ai_plan` / `ai_ask`。

---

## 1. 呈现规则落点

| 模块 / 规则 | 实现落点 | 具体行为 |
|---|---|---|
| 唯一微项实名保留与不扩角 | [aiDrill.js](../js/aiDrill.js) `computeDrillProjection`、`buildDrillRenderArcs` | 仅当 `rest.length === 1` 时取消降级为「其余 1 项」，保留该唯一成员真实 `objectId`、`displayName`、`verdict`，标记 `isMicro: true` 并按 `origIndex` 稳定桶序排布；真实角度严格保持 `rawSpan = 360 × shareBytes / T`（例 `0.144083°`），`a1 = Math.max(a0 + 1e-6, rawA1 - effGap / 2)` 绝不越界重叠邻段；多成员（`rest.length >= 2`）继续聚合为「其余 N 项」 |
| 单段中性暗底细纹余量弧 | [aiDrill.js](../js/aiDrill.js) `DRILL_RESIDUAL_INK` / `DRILL_RESIDUAL_HATCH`；[aiDrillOverlay.js](../js/aiDrillOverlay.js) `computeDrillOverlay`、`paintDrillOverlay` | `trusted` 且 `R > 0.5` 时仅生成 1 段不可命中 `residual` 弧，中性暗石底色 `#7c7871` 叠加 45° 细纹底纹（严格裁切到余量扇区并用 `evenodd` 扣避拨片楔形，无等级色、不按 ghost 拆多段米灰面）；满覆盖 `R = 0` 时不生成余量段且 `residualTexture = null`；`unattributed` 桶维持 E1 原环 + 列表回退，零底纹伪装 |
| 微项固定像素标点与 Demo 等级样例 | [aiDrillOverlay.js](../js/aiDrillOverlay.js) `computeDrillOverlay`、`paintDrillOverlay` | `isMicro` 段跳过极短弧沿 `paintRim` 描边，改在真实 `midAng` 处绘制固定像素径向定位刻度与外缘标点（不参与字节/面积统计）；外置引线标签格式化为 `「{名称} · {份额} · {等级短语}」`，份额严格取 `shareBytes`，当原始 `bytes > shareBytes + 0.5` 时微项加标「本项份额」（标准非微项保留「自身占比」以维持 B6/E1-6 兼容）；微项标签左侧以 `VERDICT_PALETTE` 同源描边样例呈现等级（核对为 `#d9952b` 金色虚线、建议为 `#f25408` 实线、保护为 `#d4546a` 实线） |
| 多成员聚合与组内聚焦标注 | [aiDrillOverlay.js](../js/aiDrillOverlay.js) `computeDrillOverlay` | 多成员 `tail` / `group` 未聚焦时维持「其余 N 项」或「第 a–b 批 · n 项」（无单一等级短语）；当棒 C 领飞聚焦至组内成员 `objectId` 时，按领飞队列顺序计算 `i/N` 并动态改标为 `「当前 {名称} · 组内 i/N」` |
| 微项与微尾命中隔离及同步 | [hover.js](../js/hover.js)、[flow.js](../js/flow.js)、[aiAnalysis.js](../js/aiAnalysis.js) `selectDrillSegment` | 微项与多成员微尾的外置引线标签均为可点热区（`≥ 32×32 CSS px`），点击与底条/棒 C 焦点同 `objectId` 同步；圆环本体命中严格按精确角度界 `[a0, a1]` 判定（微尾弧本体 `interactive = false`），绝不抢邻段命中，点余量段保持 `drill:inert` |
| 环心主副行真实计数 | [aiDrillOverlay.js](../js/aiDrillOverlay.js) `computeBucketPendingCounts`；[aiAnalysis.js](../js/aiAnalysis.js) `buildDrillCenter` | 环心主值保持桶总量 `T`（不默认归一成 `W`）；副行按本桶真实未保护/未选/未保留计数动态生成：仅当全部待定项均为 `review` 时输出 `{待核对数} 项待核对 · 默认 0 项预选`（单项例即 `1 项待核对 · 默认 0 项预选`），混合或仅建议项输出 `{待定数} 项待定 · 默认 0 项预选`，全保护输出 `{已保护数} 项已保护 · 默认 0 项预选`，后批局部态维持 `本批占比` |
| 6/4/2 标签预算与后批返回恢复 | [aiDrillOverlay.js](../js/aiDrillOverlay.js)、[hover.js](../js/hover.js)、[flow.js](../js/flow.js)、[app.js](../js/app.js)、[aiAnalysis.js](../js/aiAnalysis.js) `popSource` / `openDrillList` | 三档视口执行 `6 / 4 / 2` 标签预算（焦点项 `tier 0` 最高优），超预算外圈标签汇总进图例 `overflowItems` 并提供 `另有 N 项折叠 · 查看列表` 可点入口（`≥ 32×32 CSS px`，复用 `openDrillList` 零额外 `ai_items` IPC）；后批（详情返回或退回首批）按 `objectId` 恢复焦点与标签态 |

---

## 2. 阈值常量与依据

| 常量 | 定义位置 | 数值 | 依据 |
|---|---|---|---|
| `DRILL_MICRO_ARC_PX` / `DRILL_MIN_ARC_PX` | [aiDrill.js](../js/aiDrill.js) | `32` CSS px | 沿用 §3 独立段最小净弧长门槛；在半径 `rm = 167` 下对应 `θmin = 1.1° + 180×32/(π×167×s)`（1280×800 `s=1` 为 `12.0788°`，960×600 `s=0.75` 为 `15.7384°`，720×450 `s=0.5625` 为 `20.6179°`）。净弧低于此阈值的唯一成员判为微项（`isMicro = true`），不扩角改挂固定像素标点与外置可点引线 |
| `DRILL_BRACKET_MIN_SPAN_DEG` | [aiDrillOverlay.js](../js/aiDrillOverlay.js) | `4.0°` | 在外沿半径 `r = 214` 处 `4.0°` 弧长约 `14.9 px`，低于此跨度无法形成可读的 `[5, 5]` 虚线外沿描边，故微项不在极细弧上画被裁切描边，改由固定像素标点 + 标签样例表达等级 |
| `DRILL_MICRO_PIN_RADIUS_PX` | [aiDrillOverlay.js](../js/aiDrillOverlay.js) | `4.6` 逻辑 px | 固定像素外缘标点半径（白底光环 `+1.0 px`），与份额面积解耦，确保 `0.144°`（`0.315 px`）微弧仍可清晰定位且不参与字节/面积统计 |
| `DRILL_VERDICT_SWATCH_W` | [aiDrillOverlay.js](../js/aiDrillOverlay.js) | `18` 逻辑 px | 标签内 Demo 等级样例横线宽（`lineWidth = 2.6`，`review` 虚线 `[4.5, 3.5]` 可清晰呈现 2–3 段金色短划） |
| `DRILL_RESIDUAL_INK` / `DRILL_RESIDUAL_HATCH` | [aiDrill.js](../js/aiDrill.js) | 底色 `#7c7871`、45° 细纹 `rgba(255,254,249,0.17)`、间距 `6.5 px`、线宽 `1.2 px` | 零等级色相（R/G/B 均接近中性暖灰，饱和度 `<5%`），与深墨建议段（`#262523`）和浅色外细环（`#f1ede4` 混色）均有明确明度分离，并与图例小样共享同一套纹样参数 |
| `DRILL_LABEL_BUDGET` | [aiDrillOverlay.js](../js/aiDrillOverlay.js) | `wide: 6`（`effS ≥ 0.9`）、`medium: 4`（`0.7 ≤ effS < 0.9`）、`narrow: 2`（`effS < 0.7`） | 对齐报告第 5 节 E2 与既有 §3 视口档位（1280×800→6、960×600→4、720×450→2），超预算统一转入图例列表入口 |
| `hasResidual` 阈值 | [aiDrill.js](../js/aiDrill.js) | `residualBytes > 0.5` B | 守恒精确到字节；`R = 0`（满覆盖）不输出余量段与底纹，保留金标满圈扇区 |

---

## 3. 图例三段口径与防舍入误读规则

在 `trusted` 非局部批次展开态下，右下图例（展开态）按三段清晰分隔：

1. **展开桶标题行**：`展开：{桶名} {T}`（配合 `收起` 按钮，`≥ 32×32 CSS px`）。
2. **第一段 · 本类已映射**：深墨方块小样 `#262523` + `本类已映射 {W}（{pct}）`（如 `本类已映射 32.5 MB（0.04%）`；满覆盖 `R = 0` 时为 `本类已映射 145 GB（100%）`）。
3. **第二段 · 本类其余（仅 `R > 0.5` 时显示）**：同底纹 45° 细纹小样 + `本类其余 {余量表示} · 未归入建议卡`：
   - **同舍入防误读**：当 `formatBytesShort(R) === formatBytesShort(T)` 或 `formatBytesLegendHeader(R) === formatBytesLegendHeader(T)`（如 `79.3 GB` 桶扣除 `32.5 MB` 后 `R` 仍舍入为 `79.3 GB`）时，余量段仅显示精确占比（`本类其余 99.96% · 未归入建议卡`），杜绝 `79.3 GB` 与同舍入余量并排误读；
   - **非同舍入场景**（如 `100 GB` 中 `R = 10.0 GB`）：同时展示字节与占比（`本类其余 10.0 GB（10.0%）· 未归入建议卡`）；
   - **极小占比精度保护**（`formatMappedResidualPercents`）：`0 < pct < 0.01%` 输出 `<0.01%` / `>99.99%`；`< 1%` 保留 2 位小数且两项之和恒为 `100.00%`；常规区间保留 1 位小数且之和恒为 `100.0%`。
4. **第三段 · 其他分类合计**：`其他分类合计 {其余非零桶字节和}` + 其余分类明细行（外桶有保护证据时圆点标 `#d4546a`）+ 分隔线 + 全局四数（`建议整理 / 待核对 / 已保护 / 依据不足`）。
5. **超预算入口（`overflowCount > 0` 时显示）**：`另有 {N} 项折叠 · 查看列表` 可点胶囊（`≥ 32×32 CSS px`），点击零额外 IPC 打开本桶列表，关闭即恢复原展开上下文。

---

## 4. 改动文件清单

| 文件 | 变更摘要 |
|---|---|
| [aiDrill.js](../js/aiDrill.js) | 新增 `DRILL_MICRO_ARC_PX` 与 `DRILL_RESIDUAL_HATCH`，更新 `DRILL_RESIDUAL_INK = '#7c7871'`；`computeDrillProjection` 取消 `rest.length === 1` 的「其余 1 项」降级并标记 `isMicro` / `labelInteractive`；`buildDrillRenderArcs` 收紧 `a1` 下界至 `a0 + 1e-6` 防邻段越界并输出 `rawSpanDeg` / `isMicro` / `labelInteractive` |
| [aiDrillOverlay.js](../js/aiDrillOverlay.js) | 新增 `DRILL_LABEL_BUDGET`、`DRILL_MICRO_PIN_RADIUS_PX`、`DRILL_VERDICT_SWATCH_W`、`DRILL_BRACKET_MIN_SPAN_DEG`、`formatMappedResidualPercents`、`computeBucketPendingCounts`；实现单段余量底纹绘制（含拨片 `evenodd` 扣避）、微项固定像素标点与 Demo 等级描边样例、多成员组内聚焦 `当前 {名称} · 组内 i/N` 标注、三段图例与防同舍入逻辑及超预算列表入口 |
| [aiAnalysis.js](../js/aiAnalysis.js) | 环心副行接入 `computeBucketPendingCounts`；`selectDrillSegment` 支持从外置标签点击聚焦微尾聚合段；`popSource` 按 `objectId` 复核恢复焦点段；暴露 `openDrillList` 与 `drillOverlay` 新只读量测字段 |
| [hover.js](../js/hover.js) | 展开 `active` 态命中图例 `overflowActionRect`（`drillUiAction = 'openDrillList'`） |
| [flow.js](../js/flow.js) | 点击路由与指针样式接入 `openDrillList` |
| [app.js](../js/app.js) | `interactionHooks` 挂载 `onDrillOpenList: analysis.openDrillList`；只读快照 `arcs[]` 增补 `rawSpanDeg`、`isMicro`、`labelInteractive` |
| [verify-ai-drill-expand.mjs](verify-ai-drill-expand.mjs) | 保留全部 A–E1 42 项断言零退化，新增 `E2-1` 至 `E2-8` 专项验收（输出 [ai-drill-fixE2/measurements.json](ai-drill-fixE2/measurements.json) 及 4 张留证截图） |
| `tauri-ui/dist/*` | `npm run prepare:frontend` 同步构建产物 |

留证截图：[稀疏 79.3GB/32.5MB](ai-drill-fixE2/e2-01-sparse-79.3g-32.5m.png) · [单项全覆盖 R=0](ai-drill-fixE2/e2-02-single-full-coverage-R0.png) · [单微项挂在大项后](ai-drill-fixE2/e2-03-micro-after-large.png) · [多微项聚合与组内聚焦](ai-drill-fixE2/e2-04-multi-micro-group-focus.png)。

---

## 5. E2 关键量测与逐脚本串行回归结果

### 5.1 E2 专项量测摘要（`ai-drill-fixE2/measurements.json`）

- **`E2-1-sparse-79.3GB-32.5MB`**：`T = 85,147,726,643 B`，`w = 34,078,720 B`，`R = 85,113,647,923 B`；微项原角 **`0.144083°`**（零扩角）、0 个「其余 1 项」、1 条实名可点引线 `workshop · 32.5 MB · 待核对`（金色虚线样例 `#d9952b [5,5]`，热区 **`202 × 32 CSS px`**）；环心 `应用与游戏 / 79.3 GB / 1 项待核对 · 默认 0 项预选`；图例三段 `本类已映射 32.5 MB（0.04%）` / `本类其余 99.96% · 未归入建议卡`（同底纹 `#7c7871` 小样，零 `79.3 GB` 重复）/ `其他分类合计 508 GB`；点击标签同步聚焦 `workshop`（底条/标签/焦点同 ID），零预选，0 次 `ai_plan` / `ai_ask`。
- **`E2-2-single-full-coverage-R0`**：`T = w = 145 GB`，`R = 0`；1 段 360° 独立深墨扇区、0 余量段、`residualTexture = null`、`legend.hasResidual = false`、环心副行按真实 `suggested=1` 输出 `1 项待定 · 默认 0 项预选`。
- **`E2-3-single-micro-after-large`**：大项 `90 GB` + 微项 `50 MB`（原始 `120 MB > shareBytes`，标「本项份额」+ 金色虚线样例）+ 余量 `10.0 GB`；微项原角 `0.175781°`，临近微弧的邻段边缘（`big.a1 - 0.3°` / `-0.1°`）均精确命中 `big_dir`，点微项标签聚焦 `tiny_sub`。
- **`E2-4-multi-micro-aggregation-and-focus`**：3 微项聚合未聚焦显示 `其余 3 项`（弧本体不可命中、外置标签可点），点标签及步进依次标注 `当前 着陆缓存C · 组内 1/3` → `当前 着陆缓存A · 组内 2/3` → `当前 着陆缓存B · 组内 3/3`。
- **`E2-5-degradation-100-flat-and-skew`**：等大 100 项 + 余量（`12` 段含余量底纹、`6` 预算标签 + `5` 折叠列表可达、组内聚焦 `当前 等大项0 · 组内 1/5`）；偏斜 100 项 + 余量（`6` 段含余量底纹、0 余量标签、三段图例完整）。
- **`E2-6-protection-toggle-and-neutral-residual`**：外桶保护开（2 条粉红护边 + 1 外保护上下文标签）与关（0 护边 + 0 外标签）及桶内受保护微项（`#d4546a` 实线样例、`1 项已保护 · 默认 0 项预选`）三态下，余量底纹始终保持中性 `#7c7871` 零等级色。
- **`E2-7-label-budget-6-4-2-tiers`**：8 项桶在三档视口严格生效——`1280×800`：`6` 标签 + `2` 折叠（按钮 `220×32 px`）；`960×600`：`4` 标签 + `4` 折叠（`165×32.3 px`）；`720×450`：`2` 标签 + `6` 折叠（窄窗自动折叠图例、展开后按钮 `122.1×32.2 px`），零交集裁切且点列表按钮零额外 IPC 打开/返回。
- **`E2-8-post-batch-return-focus-and-unattributed-guard`**：后批打开详情返回恢复 `pb_m5` 与拨片角，后批退回首批恢复全桶 `T`、余量底纹、`pb_m4` 焦点与 `当前 小项4 · 组内 5/11` 标签态；`unattributed` 桶 `residualTexture === null` 且 `0` 展开段。

### 5.2 逐脚本串行实跑结果与存量对比

全部脚本均串行执行、退出码 `0`（零运行异常、零外网请求）：

| 序号 | 命令 / 脚本 | 存量基线（E1） | 本次实跑结果 | 耗时 |
|---:|---|---|---|---:|
| 1 | `npm run prepare:frontend` | PASS | **PASS**（`dist/` 已同步） | `0.78 s` |
| 2 | `npm run check:js` | PASS（14 模块） | **PASS**（14 模块语法全过） | `1.81 s` |
| 3 | `node verify/verify-ai-drill-expand.mjs` | `42/42 checks` | **PASS · 50/50 checks**（A 9 + B 7 + C 13 + D 7 + E1 6 + **E2 8**；金样边缘误差 `0.0000 px`，锚点误差 `0.000 px`） | `39.75 s` |
| 4 | `node verify/verify-ai-real.mjs` | `147/147 checks` | **PASS · 147/147 checks**（95% 门、巡航、排队下钻、运行气泡全绿） | `37.67 s` |
| 5 | `node verify/verify-ai-real.mjs --p4` | `47/47 checks` | **PASS · 47/47 checks**（含 `verify-ai-review.mjs`） | `15.37 s` |
| 6 | `node verify/verify-drive-switch.mjs` | `allPassed: true` | **PASS · `allPassed: true`**（`exceptions: []`, `consoleErrors: []`） | `13.11 s` |
| 7 | `node verify/verify-evidence-gate.mjs` | `7/7 checks` | **PASS · 7/7 checks** | `9.64 s` |
| 8 | `node verify/verify-evidence-tail.mjs` | `7/7 checks` | **PASS · 7/7 checks** | `5.56 s` |
| 9 | `node verify/verify-startup-sync.mjs` | `6/6 checks` | **PASS · 6/6 checks** | `6.44 s` |
