# 真实端展开棒 B：展开态外圈标签、图例与发布等级标记验收报告 · 2026-12-29

- **基线**：`HEAD 1c0886a` + 工作区既有棒 B2 / 启动 1–5 / 展开棒 A 未提交改动（不切分支、不 commit）
- **方案依据**：[ai-drill-expansion-gap.md](ai-drill-expansion-gap.md) 第 1.2、第 3、第 4 节 B，及棒 A 报告 [ai-drill-fixA-expand.md](ai-drill-fixA-expand.md)
- **范围红线核对**：
  - `tauri-ui/js/demo/*` **零改动**（Demo 五时刻逐像素 diff = `0`）；
  - `tauri-ui/js/aiDrill.js`（棒 A 展开状态机、几何常量与 §3 降级分段）**零改动**；
  - 棒 B2 巡航（180°/s 限速、1.5s 发布闪现、闪现期排队下钻）与环心锁位（`needsSplitLane` 仅限 `cards`/`plan`）全量保绿；
  - 本棒仅落地信息层（发布标记、展开外圈标签与等级弧、动态图例与标题、`shareBytes` 只读投影），不做拨片逐项领飞（棒 C），不做与 P4 详情卡/清单的联动同步（棒 D）。

---

## 1. 等级色对照表与计划数字角标视觉分区

颜色语义与 `js/demo/data.js` (`VERDICTS`) 及 `js/demo/ui.js` (`paintPublishDots` / `paintDiskC` / `paintItemLabel`) 逐项对齐，集中定义于新增纯模块 [aiDrillOverlay.js](../js/aiDrillOverlay.js) 的 `VERDICT_PALETTE`：

| 真实 `verdict` / 状态 | Demo 对应键 | 描边 / 圆点主色 (`rim`) | 标签文字色 (`color`) | 辅助底色 (`bg`) | 概览环形态（`summary`） | 展开态形态（`drill`） | 全局四数图例口径（P4） |
|---|---|---|---|---|---|---|---|
| `suggested` | `VERDICTS.clean` | `#f25408`（橙） | `#c2400a` | `#fdeee3` | `r=142` 实心圆点（白底 `6.2` + 橙芯 `4.2`） | `r1+6` 橙色**实线**描边（`lw=3`）+ 标签短语「建议清理」 | `建议整理` |
| `review` | `VERDICTS.verify` | `#d9952b`（黄） | `#9a6409` | `#fbefd6` | `r=142` 实心圆点（白底 `6.2` + 黄芯 `4.2`） | `r1+6` 黄色**虚线 `[5,5]`** 描边（`lw=3`）+ 标签短语「待核对」 | `待核对` |
| `protected` | `VERDICTS.protect` | `#d4546a`（粉红） | `#a83248` | `#fbe3e7` | 保护段着色（原色混 `25%` `#d4546a`）+ `r1+5.5` 粉红护边（`lw=3`） | 本桶 `r1+6` 粉红**实线**描边 + 短语「个人数据保护 / 已保护」；外桶保护保留于外细环作上下文标识（不可跨桶领飞） | `已保护` |
| `insufficient` | 无 | — | `#5b574f` | — | 概览环不点亮 | 无卡片、无描边、无标签 | `依据不足` |
| `mixed`（过密聚合点） | §3 新增中性语义 | `#7a7469`（中性灰） | `#5b574f` | `#f1ede4` | `r=142` 浅底 + 中性描边圆环（每桶 `≤5`、全盘 `≤20`，中心距 `≥max(15s,12)` CSS px，含跨 `0°`） | — | — |
| `group` / `tail`（聚合段） | §3 中性语义 | `#8d867a`（中性点） | `#5b574f` | `#f1ede4` | — | 不赋单一 `verdict` 描边与等级短语；展示「其余 N 项」或「第 a–b 批 · n 项」 | — |

### 计划数字角标（`.ai-sector-count`）与等级点的视觉分区

- **零选择时（`plan.items.length === 0`）**：`aiOrb.js` 严格隐藏所有 `.ai-sector-count`（可见数 = `0`），概览环仅显示建议等级点与保护段，无任何计划数字角标。
- **有已选项时（`plan.items.length > 0`，P4 核对清单路径）**：
  - **径向分区**：发布等级点固定在内缘轨道 `r = 142`（外缘 `148.2`），容量数值居环带中线 `r = 167`，计划已选数字角标置于外缘轨道 `r = r0 + 0.82 × (r1 - r0) ≈ 193.2`（距等级点径向净空 `> 30` 逻辑 px，距 `r = 165` 仅 `28.2 < 40` px，同时兼容 `--p4` 的 `badge on the selected sector` 校验）；
  - **形态与色相分区**：等级点为无数字实心色圆（橙/黄，白底光晕），计划角标为深墨底圆角矩形徽章（`#1f1e1d` 白字、`data-role="selected-plan-count"`、`aria-label="已选 N 项"`），且在 `drill` 展开态一律隐藏。
- **零标记门禁**：发布前（未发布 / `confirming` / `running` / `finishing` 95→100 尾段）、撤销会话后（`cancel` / `invalidate` / 改配置 / 重扫）、切盘后（`switchDrive`）、切版到历史版本后（`!isLatestPublication`）以及无 `bucketOverview` 元数据的旧版回执，一律输出 `publishMarkers = null`（零标记）。

---

## 2. 时序实现与 60 Hz 实测断点

所有信息层时序集中在 [aiDrillOverlay.js](../js/aiDrillOverlay.js)（与 `aiAnalysis.js` 帧时钟 `publishAge` / `drill.clickElapsed` / `drill.expandStartAt` 同源，不新建第二个定时器），慢页按 `expandStartAt = max(120ms, dataReadyAt)` 顺延。以下为金样 `145 / 762 GB` 在 60 Hz（1 帧 = `16.67 ms`）下的实测数据（原始数据见 [ai-drill-fixB/measurements.json](ai-drill-fixB/measurements.json)）：

| 事件 / 断点 | 设计基准 | 实测首帧时刻 | 偏差 | 允许门槛 | 结论 |
|---|---:|---:|---:|---:|---|
| 概览等级点 0..4 错峰起跳 | `0 / 60 / 120 / 180 / 240 ms` | `16.67 / 66.67 / 133.33 / 183.33 / 250.00 ms` | `≤ +16.67 ms` | `±1 帧` | **PASS** |
| 概览保护段起显（`tagA`） | `+300 ms` | `316.67 ms` | `+16.67 ms` | `±1 帧` | **PASS** |
| 点击后原 5 类概览标签清空 | `+200 ms`（≤ +220 ms） | `200.00 ms` | `0.00 ms` | `±1 帧` | **PASS** |
| 点击后概览等级点清空（跨 120ms 分裂窗平滑淡出） | `+220 ms` | `233.33 ms` | `+13.33 ms` | `±1 帧` | **PASS** |
| 展开态首标签起显（`expandStart + 360ms`） | `+480 ms` | `483.33 ms`（`+460ms` 仍为 `0`） | `+3.33 ms` | `±1 帧` | **PASS** |
| 展开态右下图例起显（`expandStart + 580ms`） | `+700 ms` | `716.67 ms`（`+680ms` 仍为 `0`） | `+16.67 ms` | `±1 帧` | **PASS** |
| 展开态顶部待定标题起显（`expandStart + 700ms`） | `+820 ms` | `833.33 ms`（`+800ms` 仍为 `0`） | `+13.33 ms` | `±1 帧` | **PASS** |
| Esc 收回恢复概览标签与发布标记 | 满程 `680 ms` | 回到 `summary` 后 `ovLabelC=1`、`dots=5`、`prot=1`、`drillOverlay=null` | — | 原状恢复 | **PASS** |

---

## 3. 锚点精度、图例/标题数据口径与窄窗适配

### 3.1 基准锚点误差与悬停重排免疫

- **基准锚点误差**：1280×800 金样展开落定后（已扣 `DESKTOP_CY=400` 与 Demo `CY=408` 的 `8 px` 原点差），6 条标签（5 条缓存子项 + 1 条 `data` 外细环保护上下文）基准锚点最大误差 **`0.000 px`**（门槛 `≤ 4.0 px`），环侧系带起点 `p0` 最大误差 **`0.006 px`**。
- **hover 共享几何与重排免疫**：`hover.js` 与 `paintDrillOverlay` 严格共用 `S.drillOverlay.labels[].hitRect`，所有弧段查找均按 `drillKey` / `objectId` / `groupId` / `bucketId` 匹配，完全不依赖 `S.specC.arcs` 数组下标。实测悬停触发 `S.specC.arcs.sort` 重排后，5/5 条交互标签悬停均拉起对应弧段（`hover > 0.3`），且点击标签与点击对应弧段中点返回完全一致的 `objectId`。引线不作热区。

### 3.2 动态图例与顶部标题口径

- **右下图例**：
  - 标题行：`当前夹 · 其余 {其余非零桶字节和}`；
  - 展开桶行：`展开：{当前桶名} {当前桶字节}`；
  - 其余非零桶明细行：动态读取 `scan.complete.categories`（外桶若有真实保护证据则圆点标 `#d4546a`）；
  - 全局四数行：严格读取 `receipt.summary`，输出 `建议整理 {suggested} · 待核对 {review}` 与 `已保护 {protected} · 依据不足 {insufficient}`，绝不复用 Demo 固定 `5/1`（已用 `11/7/4/2` 自定义发布样本验证）。
- **顶部标题**：点击后先展示 `下钻 · {桶名} {桶总量}`，于 `+820 ms` 切换为 `{pendingCount} 项待定 · 默认 0 项预选`（按本桶非保护且未纳入/未保留的真实正式项计数；若本桶已有已选项则显示 `已选 {k} 项`）。
- **100 项降级口径**：`skew100`（100 项偏斜 + 100 MB 残差）仅标注 5 个首批独立段 + 1 个尾部聚合段（「其余 95 项」，无单一 verdict 短语），绝不标 `residual`（「其余空间」）；所有可见段 `memberIds` 并集恰 100 个唯一 ID（零漏项、零重复），`weightSum + residualBytes === T`（`2,512,923,000 B`）。

### 3.3 六视口零交集裁切与窄窗折叠 / 长名展开

截图留证：[概览发布标记](ai-drill-fixB/b01-overview-publish-markers.png) · [展开态金样标签与图例](ai-drill-fixB/b02-drill-active-gold-labels-legend.png) · [100 项偏斜降级标签](ai-drill-fixB/b03-degradation-100-skew-labels.png) · [720×450 窄窗折叠图例](ai-drill-fixB/b04-narrow-720x450-collapsed.png) · [960×600 视口](ai-drill-fixB/b05-vp-960x600.png) · [720×450 超长名称展开](ai-drill-fixB/b06-narrow-720x450-longname-expanded.png)。

| 视口 / DPR | 可见标签数（§3 上限） | 图例默认态 | 最小可点标签 CSS 尺寸 | 图例切换钮 CSS 尺寸 | 交集 / 裁切异常数 |
|---|---:|---|---:|---:|---:|
| `1280×800 @1` | `6` (`≤6`) | 展开 | `160.00 × 32.00 px` | `41.00 × 32.00 px` | `0` |
| `960×600 @1` | `4` (`≤4`) | 展开 | `140.25 × 32.25 px` | `32.25 × 32.25 px` | `0` |
| `720×450 @1` | `2` (`≤2`) | **折叠** | `137.64 × 32.19 px` | `75.48 × 32.19 px` | `0` |
| `720×900 @1` | `2` (`≤2`) | **折叠** | `139.50 × 32.06 px` | `76.50 × 32.06 px` | `0` |
| `1360×620 @1` | `4` (`≤4`) | 展开 | `144.93 × 32.55 px` | `32.55 × 32.55 px` | `0` |
| `854×533 @1.5` | `2` (`≤2`) | **折叠** | `164.61 × 32.52 px` | `90.27 × 32.52 px` | `0` |

- **窄窗图例折叠**：`viewScale < 0.72` 或右下安全宽 `< 248` 时自动折叠为底部胶囊 `图例 · 其余 {GB} ▾`，点击切换展开/收起，展开后仍与环、拨片、底条及视口边缘零交集裁切。
- **长名称展开**：常态标签在有限列宽下截断目录名并保留容量与等级短语；点击被截断标签时同时聚焦同 `objectId` 并弹出多行完整全名展开卡（`55` 字实测完整呈现、零省略号、零重叠裁切，点 `×` 或再次点击收起），底条同步对过长名称做省略号限宽以防挤占图例。

---

## 4. `shareBytes`（棒 A 范围外发现 #1）决策与实现

- **评估决策：需要实现（已落地后端只读投影 + 前端消费）**。
  - **代码证据**：`tauri-ui/src-tauri/src/evidence/policy.rs` (`Walk::visit`) 在满足分组/深度条件时会同时收录父目录与子目录进入同一桶（`evidence.rs` 亦显式记录 `Candidate::parent_id`）。不扣减祖先重叠时，同桶卡片的原始 `bytes` 求和天然可能大于桶总量 `T`（例如 P4 夹具 `T=104,857,600 B` 而 4 卡求和 `155,000,000 B`），导致前端触发 `unattributed` 回退而无法展开子环。
- **实现口径（[published.rs](../src-tauri/src/evidence/analysis/published.rs)）**：
  - 新增只读函数 `share_bytes(d, p, verdicts) -> Vec<Option<u64>>`：仅统计正式 `Decision` 入卡项（排除 `Insufficient` 弃判），基于 `Path::ancestors().skip(1)` 精确路径组件匹配同桶**最近入卡祖先**（绝不从字符串前缀猜父子，如 `Cache` 与 `Cache2` 严格隔离），对每个祖先扣减其直接入卡子树的字节和；
  - 守恒校验：若任意祖先 `child_sum > own_size`、同桶存在重复 ID/路径、或同桶 `Σshare_bytes > bucket_direct_total`，整桶安全降级为 `None`（序列化省略 `shareBytes` 字段），前端自动回退原环 `unattributed`，绝不画虚假占比；
  - 同步在 `Receipt` 新增只读脱敏摘要 `bucket_overview`（仅含每桶四数、`protectedBytes` 与最多 5 个 `{ verdict, shareBytes, count }` 点位，**零目录名、零路径、零凭据**），使概览环零额外 `ai_items` IPC 即可渲染真实等级点与保护段；
  - 不修改模型请求体（`wire.rs`）、发布屏障、缓存键或 `Summary` 计数。
- **前后端兼容性验证**：
  - Rust 单测（[tests.rs](../src-tauri/src/evidence/analysis/tests.rs) `share_projection` 模块 2 项新增）：验证父/弃判中层/孙/直子/前缀相似兄弟 `Cache2` 场景下 `shares == [35, None, 40, 25, 20, 10]`、`sum = 130 <= bucket_total`、超额构造返回 `None`、`Receipt.bucketOverview` 零隐私泄露且单桶点位 `≤5`；
  - 前端验测（`verify-ai-drill-expand.mjs` B6）：父 `80 MB (shareBytes=20 MB)` + 子 `60 MB (shareBytes=60 MB)` 在 `T=100 MB` 下正常展开且父卡标签标明「自身占比」；省略 `shareBytes` 的旧缓存数据保持 `status='unattributed'`、零伪段、零展开标签不变。

---

## 5. 改动文件清单

| 文件 | 变更摘要 |
|---|---|
| [published.rs](../src-tauri/src/evidence/analysis/published.rs) | 新增 `share_bytes` 祖先去重只读投影与 `SuggestionView.share_bytes` 可选字段；新增脱敏 `Receipt.bucket_overview`（每桶计数、保护字节与 `≤5` 有限点位，零名称/路径/凭据） |
| [tests.rs](../src-tauri/src/evidence/analysis/tests.rs) | 新增 `share_projection` 2 项 Rust 单测（父子/跨弃判/前缀兄弟去重、守恒上界、异常回退 `None`、`bucketOverview` 隐私与上限） |
| [aiDrillOverlay.js](../js/aiDrillOverlay.js)（新增） | 棒 B 纯模块：`VERDICT_PALETTE`、发布态概览等级点与保护段计算/绘制、展开态等级描边/外圈引线标签/长名展开卡/动态折叠图例/顶部标题布局与绘制 |
| [aiAnalysis.js](../js/aiAnalysis.js) | 接入 `publishAge` 时钟、`isLatestPublication` 零标记门禁、`computePublishMarkers` / `computeDrillOverlay` 装饰、`toggleDrillLegend` / `collapseExpandedLabel` / 长名点击展开、清陈旧 toast 与只读快照暴露 |
| [aiOrb.js](../js/aiOrb.js) | `.ai-sector-count` 严格按 `plan.items.length > 0` 显示并视觉分区至外缘带 `r≈193`（远离 `r=142` 等级点），补充 `data-role="selected-plan-count"` 与 `aria-label` |
| [style.css](../style.css) | `.ai-sector-count` 改为深墨圆角矩形徽章强化视觉分区；`#ai-control[data-bar-mode="drill"] .scan-stop-status` 增加 `max-width: 240px` 省略号保护 |
| [hover.js](../js/hover.js) | 展开 `active` 态接入标签 `hitRect`、图例 `toggleRect`/`rect` 与长名展开卡关闭钮命中，与弧段返回同一 `drillKey`（按 ID 匹配、重排免疫） |
| [flow.js](../js/flow.js) | `handleClick` / `cursorStyleAt` 接入 `drillUiAction`（图例折叠/长名关闭/图例区拦截）与 `fromLabel` 透传 |
| [stage.js](../js/stage.js) | 稳态 `prepareFrame` 挂载 `paintPublishMarkers`、`paintDrillOverlay`、`paintDrillTitle`（纯 Demo 模式 `null` 零开销零像素改动） |
| [app.js](../js/app.js) | `interactionHooks` 接入 `onDrillToggleLegend` / `onDrillCloseExpanded`；`snapshot()` 暴露 `ovLabelC` |
| [package.json](../package.json) | `check:js` 追加 `node --check js/aiDrillOverlay.js` |
| `tauri-ui/dist/*` | `npm run prepare:frontend` 同步产物 |
| [verify-ai-drill-expand.mjs](verify-ai-drill-expand.mjs) | 保留全部 9 项棒 A 断言并扩展 B1–B8（共 16 项检查）及 6 张棒 B 截图/量测输出 |

---

## 6. 串行实跑回归结果与存量对比

全部必须验收命令均串行执行且 **100% 退出码 `0`**（改前基线均绿，改后全绿无新增失败）：

| 序号 | 命令 / 检查项 | 结果 | 耗时 | 备注 |
|---:|---|---|---:|---|
| 1 | `cargo test --lib` (`tauri-ui/src-tauri`) | **PASS (exit 0)** | `1.14 s` | **58 passed; 0 failed**（含新增 2 项 `share_projection` 单测） |
| 2 | `npm run prepare:frontend` | **PASS (exit 0)** | `0.61 s` | 同步 `tauri-ui/dist/` |
| 3 | `npm run check:js` | **PASS (exit 0)** | `1.70 s` | 13 个前端模块语法检查全过 |
| 4 | `node verify/verify-ai-drill-expand.mjs` | **PASS (exit 0)** | `16.05 s` | **16/16 checks**（棒 A 9 项 + 棒 B B1–B8 全绿；基准锚点误差 `0.000 px`） |
| 5 | `node verify/verify-ai-real.mjs` | **PASS (exit 0)** | `41.64 s` | 全部锁位、巡航、运行气泡、展开返回与 `cards(all)` 断言全绿 |
| 6 | `node verify/verify-ai-real.mjs --p4` | **PASS (exit 0)** | `10.09 s` | 全部 29 项 P4 详情/追问/清单/角标/切版断言全绿 |
| 7 | `node verify/verify-drive-switch.mjs` | **PASS (exit 0)** | `15.07 s` | 切盘飞行/缓存/AI 门禁全绿 |
| 8 | `node verify/verify-drive-cache-ai.mjs` | **PASS (exit 0)** | `3.02 s` | 切盘缓存与换卷拒券全绿 |
| 9 | `node verify/verify-evidence-gate.mjs` | **PASS (exit 0)** | `9.64 s` | 证据门禁与只读回读全绿 |
| 10 | `node verify/verify-evidence-tail.mjs` | **PASS (exit 0)** | `5.56 s` | 证据尾段与自动补扫全绿 |
| 11 | `node verify/verify-startup-sync.mjs` | **PASS (exit 0)** | `6.65 s` | 启动三速率同步与无停止条全绿 |
| 12 | `node verify/verify-drive-scan-demo.mjs` | **PASS (exit 0)** | `2.59 s` | 切盘演示原型回归全绿 |
| 附 | `node verify/verify-browser.mjs`（前段逐像素校验） | 五时刻 **diff = 0** | `3.72 s` | `t=1.2/3.51/5.6/8.9/25.91` 全部 `diffPixels=0, maxDelta=0`；脚本后段第 294 行因历史遗留（原生 `<input>` 替代画布 `window.dispatchEvent(keydown)` 桩）报存量失败（非本棒改动范围） |

---

## 7. 范围外发现（≤ 3 条）

1. **老脚本 `verify-browser.mjs:294` 存量不匹配**：其五时刻 Demo 逐像素 diff 均为 `0`，但后段仍通过 `window.dispatchEvent(new KeyboardEvent('keydown'))` 测试已改为原生 HTML `<input>` 的快速配置栏密钥输入（该链路已由 `verify-four-fixes.mjs` 覆盖）。本棒未改动配置栏输入机制。
2. **展开态 `active` 下拨片仍停靠 `319°` 偶近右上段弧外沿**：本棒按红线不做领飞（留棒 C），已将拨片包围盒纳入标签避障列表保证零交集；棒 C 落地逐项领飞时需复用 `S.drillOverlay.bladeRect` 与当前领飞角动态重算避障。
3. **点击外圈标签后尚不打开 P4 卡片/快捷纳入**：本棒按红线仅聚焦该 `objectId`/`groupId` 并在长名截断时原地展开全名，与 P4 详情卡/追问/清单的联动同步留待棒 D 承接。
