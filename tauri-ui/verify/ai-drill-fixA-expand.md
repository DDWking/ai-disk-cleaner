# 真实端展开棒 A：点扇区原位展开成子圆环与收回验收报告 · 2026-12-29

- **基线**：`HEAD 1c0886a` + 工作区既有棒 B2 / 启动 1–5 未提交改动（不切分支、不 commit）
- **方案依据**：[ai-drill-expansion-gap.md](ai-drill-expansion-gap.md) 第 1、3、4 节（棒 A）
- **范围红线核对**：
  - `tauri-ui/js/demo/*` 零改动；
  - `tauri-ui/src-tauri/*`（后端计数 / 发布口径）零改动；
  - 棒 A 环心锁位（`needsSplitLane` 仍仅允许 `cards` / `plan`，`drill` 原位 `Δcx=Δcy=ΔR=0`）与棒 B2 巡航（180°/s 巡航、1.5s 发布闪现、闪现期排队下钻）全量保绿；
  - 零预选、保护不可纳入、无真实删除、不改动核对清单 `s.plan`；不画外圈文字标签/图例/等级点（留棒 B），不做拨片逐项领飞（留棒 C），不做与 `cards`/`plan` 联动操作（留棒 D）。

## 1. `drill` 状态机与交互路由（`aiAnalysis.js` + `aiPanel.js`）

`openBucket` / `update` / `advance` / `decorate` / `close` 在 `summary` 与 `cards` 之间拆分独立原位视图 `s.view === 'drill'`，包含 `loading` / `entering` / `active` / `leaving` 四态；`all`（「查看全部」）维持直达 `cards` 分栏不变。

| 状态（`s.drill.phase`） | 触发进入条件 | 画面与 DOM 表现 | 允许操作 | 退出 / 转移 |
|---|---|---|---|---|
| `loading` | 正式发布回执下点击任意非零桶扇区（`bucket !== 'all'`）；若处于 100% 发布闪现中则继续走既有 `pendingIntent` 排队，播完交接后进入 | `takesAnalysisStage=true`、`isDomPanelView=false`（隐藏 `#ai-result`）、`needsSplitLane=false`（环心锁位）；`#ai-control` 显示 `<桶名> · 读取中…` 与「返回」；串行调用 `api.items(pubId, bucket, cursor)`，**数据未到齐绝不画部分环**（`m=0` 保留原概览环）；环心旧套前 120 ms 淡出、120–150 ms 留 30 ms 净隙、150–360 ms 新套淡入；概览外标签 0–200 ms 淡出 | 仅「返回」（Esc / 底部返回钮 / 点环外空白 `r > 245`） | 数据就绪且 `clickElapsed >= 120 ms` → `entering`；空桶 / 全零份额 / 失效回执 → 零伪段回退 `summary`；超额重叠（`Σw > T`）→ 保留原分类环入 `active(unattributed)`；按 Esc/返回 → 立即取消并保存已拉游标回 `summary` |
| `entering` | `dataReady && projection.status==='ok'` 且时间到达 `expandStart = max(点击+120ms, 数据就绪)` | `progress` 按 `rawDt / 0.68` 推进，`m = E.inOutCubic(progress)`，`popDrill = 14 * win01(progress*0.68+0.12, 0, 0.50, 0.09, 0.32)`；项目段从原始未扣缝桶域展开至最近 `SEAM`，其余桶退至外细环 `233–241` 并置 `ghost = m > 0.02`；悬停关闭 | 仅「返回」（中途 Esc / 点环外空白折返至 `leaving`，继承当帧 `progress` 与 `popDrill`） | `progress >= 1` → `active`；返回 → `leaving` |
| `active` | `entering` 走满 680 ms（或超额重叠回退态） | `m=1`、`popDrill=0`，内项目环 `126–208`、外细环 `233–241`（原桶位留空）、环心稳定单套；`hover.js` 仅在 `active` 开启严格弧段内命中与悬停外浮；拨片维持既有停靠角（319°），不自动领飞 | 点交互项目/组弧 = 选中聚焦（记录 `focusedKey/objectId/groupId`，不改 `plan`）；点缝隙/环心/ghost/余量 = 惰性无激活；点环外空白 / Esc / 底部返回钮 = 返回 | 返回 → `leaving`（超额回退态 `m=0` 直接回 `summary`） |
| `leaving` | `entering` 或 `active` 下触发返回 | 从当前 `progress` 反向按 `rawDt / 0.68` 递减至 `0`（满程 680 ms），`popDrill = leaveStartPop * (progress / leaveStartProgress)` 单调归零、**零闪回、零再次起跳**；悬停关闭 | 无新增操作（重复 Esc 为幂等空操作） | `progress <= 0` → `saveDrillMemory` 后回到 `summary`，同盘同版清单 `s.plan`、已选与分页游标/焦点完整保留 |

- **迟包丢弃**：每次 `openBucket` 分配递增 `requestToken` 并绑定 `(session, scanId, publicationId, bucket, requestToken, phase==='loading')`，每页 `await api.items` 返回后均校验 `isCurrent()`；切桶、返回、切版、切盘或重扫后到达的旧包被直接丢弃，不污染当前环与 `drillMemory`。
- **同盘同版状态保留**：`session.drillMemory` 按 `${publicationId}:${bucket}` 记录已加载列表、分页游标（`nextCursor`/`lastCursor`/`pagesLoaded`）、`sort` 与 `focusedKey`/`focusedObjectId`/`focusedGroupId`；返回 `summary` 不删清单与缓存，仅在会话失效（切盘/重扫/改配置）、新发布或切换版本时清空。

## 2. §3 数据降级与只读份额口径落点（`aiDrill.js`）

`computeDrillProjection(rawItems, bucketBytes, { viewScale, poseScale })` 实现 §3 设计口径，零修改后端与 `s.plan`：

1. **三量独立与守恒校验**：桶总量 `T` 严格取自 `scan.complete.categories`；按 `objectId` 去重保序读取只读份额（优先可选后端字段 `shareBytes` / `attributableBytes`，缺省回退 `bytes`）；验 `0 <= Σw <= T`，超额返回 `status='unattributed'`（保留原分类环，绝不画虚假占比，不从路径前缀猜父子）；`residualBytes = T - Σw`（`> 0.5 B` 时生成 `kind='residual'`, `interactive=false`, 标签「其余空间」），满足 `weightSum + residualBytes === T`。
2. **可命中门槛与段数上限**：取中径 `rm = 167`，`θmin = 1.1° + 180×32 / (π×167×s)`，`K = min(12, floor(360 / θmin))`。
3. **头部初筛与稳定排布**：按 `w` 降序（同量按稳定 `objectId` 升序）选 `deg(w) >= θmin` 头部，有余项且占满槽时将最小头项退回尾部留槽；选中的头部按稳定输入桶序排布（确保金样 5 项严格按给定序 `[38.7, 24.6, 12.6, 27.3, 41.8]` 展开）。
4. **长尾与等大分批**：若独立头项 `< 2` 且余项 `>= 5`，按每批 `5` 项切批后用 `floor(j × 批数 / 组数)` 均分至 `min(可用槽数, 批数)` 组并合并仍不足 `θmin` 的相邻组；1 巨项 + 99 微项收敛为 1 主段 + 1 不可命中微尾段（`interactive=false`, `tailViaList=true`）。
5. **非首桶最近起点与独立模型**：`nearestSeamStart(origA0) = SEAM + 360 * Math.round((origA0 - SEAM) / 360)` 保证起点迁移 `<= 180°` 且全程保序；单段整圈无缝，多段缝宽夹至 `min(1.1° * min(1, 1.5m), rawSpan * 0.25)`；每段使用独立 `drillKey` / `objectId` / `groupId` / `memberIds` / `midAng` / `anchorR`（为棒 B 标签预留挂点），绝不借用 Demo 的 `arc.item` 字段。

## 3. 几何常量与金标形态对照表

### 3.1 几何常量（`aiDrill.js`）

| 常量 | 数值 | 说明 |
|---|---|---|
| `DRILL_DELAY_SEC` / `DRILL_EXPAND_DUR_SEC` / `DRILL_LEAVE_DUR_SEC` | `0.12 s` / `0.68 s` / `0.68 s` | 前 120 ms 点击反馈，680 ms `inOutCubic` 展开/收回（数据 ≤120 ms 就绪总长 800 ms） |
| `DRILL_CENTER_OUT_END_SEC` / `IN_START` / `IN_END` | `0.12 s` / `0.15 s` / `0.36 s` | 环心旧套前 120 ms 退、留 30 ms 净隙、最迟 +360 ms 单套落定 |
| `DRILL_RING`（`in` / `out` / `disc` / `ghostIn` / `ghostOut`） | `126` / `208` / `116` / `233` / `241` | 沿用 `demo/layout.js` `RING` 比例；外细环占据最终半径 `233–241` |
| `DRILL_POP_PEAK_PX` / `DUR` / `FIN` / `FOUT` | `14 px` / `0.50 s` / `0.09 s` / `0.32 s` | 对齐 Demo `14 × win01(t, 0, .50, .09, .32)`；收回单调衰减不重跳 |
| `DRILL_GAP_DEG` / `DRILL_MAX_SEGMENTS` / `DRILL_BATCH_SIZE` / `DRILL_MIN_ARC_PX` | `1.1°` / `12` / `5` / `32 px` | 段缝、最大段数、批次大小与净弧长下限 |

### 3.2 同构 145 / 762 金样形态对照（`1280×800 @1`，扣呼吸/hover 后基准坐标）

原始数据：[measurements.json](ai-drill-fixA/measurements.json)；截图留证：[发布摘要](ai-drill-fixA/01-published-summary.png) · [+290ms](ai-drill-fixA/02-drill-290ms.png) · [+460ms](ai-drill-fixA/03-drill-460ms.png) · [+800ms](ai-drill-fixA/04-drill-800ms.png) · [+1200ms](ai-drill-fixA/05-drill-1200ms.png) · [100 项偏斜降级](ai-drill-fixA/06-degradation-100-skew.png)。

| 点击后 | 金标 `τ` | 实测 `m` / 金标 `m` | 项目 0 `baseR0–R1`（金标去 hover） | `app` 外环 `r0–r1`（金标） | 环心大字 / 副行 | 最大径向误差 | 最大边界角误差 |
|---:|---:|---:|---:|---:|---|---:|---:|
| `+120 ms` | `24.32 s` | `0` / `0` | `126.00–208.00` (`126–208`) | `126.00–208.00` (`126–208`) | 空（30 ms 净隙起） | `0.0000 px` | `0.00000°` |
| `+130 ms` | `24.33 s` | `0.000013` / `0.000013` | `140.00–222.00` (`140–222`) | `126.0014–208.0004` (`126.0014–208.0004`) | 空（30 ms 净隙中） | `0.0000 px` | `0.00000°` |
| `+290 ms` | `24.49 s` | `0.0625` / `0.0625` | `135.1875–217.1875` (`135.1875–217.1875`) | `132.6875–210.0625` (`132.6875–210.0625`) | `723 GB` / `5 项 · 默认 0 项预选` | `0.0000 px` | `0.00000°` |
| `+460 ms` | `24.66 s` | `0.5000` / `0.5000` | `127.75–209.75` (`127.75–209.75`) | `179.50–224.50` (`179.5–224.5`) | `454 GB` / `5 项 · 默认 0 项预选` | `0.0000 px` | `0.00000°` |
| `+630 ms` | `24.83 s` | `0.9375` / `0.9375` | `126.00–208.00` (`126–208`) | `226.3125–238.9375` (`226.3125–238.9375`) | `184 GB` / `5 项 · 默认 0 项预选` | `0.0000 px` | `0.00000°` |
| `+800 ms` | `25.00 s` | `1.0000` / `1.0000` | `126.00–208.00` (`126–208`) | `233.00–241.00` (`233–241`) | `145 GB` / `5 项 · 默认 0 项预选` | `0.0000 px` | `0.00000°` |
| `+1200 ms` | `25.40 s` | `1.0000` / `1.0000` | `126.00–208.00` (`126–208`) | `233.00–241.00` (`233–241`) | `145 GB` / `5 项 · 默认 0 项预选` | `0.0000 px` | `0.00000°` |

- **60 Hz 总时长**：数据 ≤120 ms 就绪时第 8 帧起展、第 48 帧落定，总长 **800.00 ms**（门槛 `800ms ± 16.67ms`）；慢页（350 ms 就绪）起点 `350.00 ms`，第 41 帧落定，展开用时 **683.33 ms**（门槛 `680ms ± 16.67ms`），未到齐前 0 帧绘出部分环。
- **收回与半路折返**：满程收回 41 帧 **683.33 ms**（`maxPop = 0`）；`+333 ms`（`m=0.123512, popDrill=7.291667`）按 Esc 即时转 `leaving`，`Δm=0`、`Δpop=0` 无闪回，13 帧单调归零回 `summary`，清单已选与焦点记忆完整保留。
- **数据降级实测**：
  - 100 项偏斜 + 100 MB 残差（3 页串行拉取 `lastCursor='custom-pub-13:cache:80'`）：渲染 **7 段**（`<=12`），前 5 项独立成段、尾项聚合段存在、残差段不可交互，`sumRenderedBytes === weightSum + residualBytes === T` (`2,512,923,000 B`)；
  - 100 项等大：**12 组**（20 批，每批 5 项），总和严格等于 `T`；
  - 100 项一巨项 + 99 微项：**2 段**（1 主段 + 1 不可命中微尾段），总和严格等于 `T`。
- **六视口锁位与几何误差**：

| 视口 / DPR | `Δcx` / `Δcy` / `ΔR` | 最大局部边缘误差 | 最大边界角误差 | 底条距外细环净空 |
|---|---:|---:|---:|---:|
| `1280×800 @1` | `0 / 0 / 0` | `0.0000 px` | `0.00000°` | `+65.00 px` |
| `960×600 @1` | `0 / 0 / 0` | `0.0000 px` | `0.00000°` | `+48.75 px` |
| `720×450 @1` | `0 / 0 / 0` | `0.0000 px` | `0.00000°` | `+36.07 px` |
| `720×900 @1` | `0 / 0 / 0` | `0.0000 px` | `0.00000°` | `+36.56 px` |
| `1360×620 @1` | `0 / 0 / 0` | `0.0000 px` | `0.00000°` | `+50.37 px` |
| `854×533 @1.5` | `0 / 0 / 0` | `0.0000 px` | `0.00000°` | `+43.13 px` |

## 4. 改动文件清单与旧断言更新记录

| 文件 | 变更摘要 |
|---|---|
| [aiDrill.js](../js/aiDrill.js)（新增） | §3 只读份额投影与降级分段、原始桶角域提取、最近 `SEAM` 展开角、外弹与外细环几何插值纯模块 |
| [aiAnalysis.js](../js/aiAnalysis.js) | `openBucket`/`update`/`advance`/`decorate`/`close`/`keydown`/`snapshot` 接入 `drill` 四态、`drillMemory`、迟包令牌校验、环心单套净隙过渡与原位展开渲染 |
| [aiPanel.js](../js/aiPanel.js) | 新增 `renderDrillBar` 在 `#ai-control` 承载展开态状态与「返回」钮（无纳入/详情耦合） |
| [hover.js](../js/hover.js) | `targets.drillSegKey` 与 `targets.sectorId` 严格互斥；展开 `active` 态按精确 `[baseR0, baseR1]` × `[a0, a1]` 命中（缝隙/环心/ghost/空白零激活），进退动画零悬停；弹簧键与概览桶键隔离 |
| [flow.js](../js/flow.js) | `handleClick` / `cursorStyleAt` 接入 `S.analysisDrillMode` 互斥路由（`active` 点项目弧选中、点环外返回、缝隙/环心/ghost 惰性；`loading`/`entering` 仅允许返回） |
| [app.js](../js/app.js) | `interactionHooks` 接入 `onDrillSegment` / `onDrillBack`；`snapshot().arcs` 补充只读几何与 `drillKey`/`objectId`/`groupId` 字段 |
| [package.json](../package.json) | `check:js` 追加 `node --check js/aiDrill.js` |
| `tauri-ui/dist/*` | `npm run prepare:frontend` 同步产物 |
| [verify-ai-drill-expand.mjs](verify-ai-drill-expand.mjs)（新增） | 棒 A 9 项专项验收（金样形态、60Hz/慢页时序、非首桶、空/失效/重叠、六视口、命中互斥与半路折返、100 项三分布降级、迟包丢弃） |
| [verify-ai-real.mjs](verify-ai-real.mjs) | 2 处旧断言按新契约更新：① 四视口测试中扇区点击改为验原位 `drill` 锁心 + Esc 回 `summary`，保留原有全部 `cards(all)` 分栏/净空/路径折叠/键盘切换/排序/清单断言；② 18G-1 发布闪现后执行排队 `cache` 扇区意图改为验原位 `drill` 激活（`layoutMode !== 'lane'`） |
| [verify-ai-review.mjs](verify-ai-review.mjs) | 1 处旧断言按新契约更新：`reopen via sector` 点击 `cache` 扇区改为验原位 `drill` 锁心并保留已选 `selected=1, bytes=54000000`，再点「返回」验证 `summary` 仍保留「已选 1」 |

## 5. 串行实跑回归结果

全部 11 项脚本串行执行，均退出码 `0`（改前基线无存量失败脚本，改后全绿）：

| 序号 | 命令 / 检查项 | 结果 | 耗时 | 备注 |
|---:|---|---|---:|---|
| 1 | `npm run prepare:frontend` | **PASS (exit 0)** | `0.62 s` | 同步 `tauri-ui/dist/` |
| 2 | `npm run check:js` | **PASS (exit 0)** | `1.65 s` | 12 个前端模块语法检查全过 |
| 3 | `node verify/verify-ai-drill-expand.mjs` | **PASS (exit 0)** | `9.35 s` | 9 项棒 A 专项验收全绿，误差 `0.0000 px / 0.00000°` |
| 4 | `node verify/verify-ai-real.mjs` | **PASS (exit 0)** | `45.57 s` | 135 项断言全绿（含锁位、巡航、运行小气泡、新扇区展开契约与 `cards(all)`） |
| 5 | `node verify/verify-ai-real.mjs --p4` | **PASS (exit 0)** | `10.85 s` | 29 项断言全绿（含 P4 详情/追问/清单与扇区展开保留选择） |
| 6 | `node verify/verify-drive-switch.mjs` | **PASS (exit 0)** | `14.58 s` | 切盘飞行/缓存/AI 锁门禁全绿 |
| 7 | `node verify/verify-drive-cache-ai.mjs` | **PASS (exit 0)** | `3.17 s` | 切盘缓存复用与换卷拒券全绿 |
| 8 | `node verify/verify-evidence-gate.mjs` | **PASS (exit 0)** | `9.57 s` | 证据门禁与只读回读全绿 |
| 9 | `node verify/verify-evidence-tail.mjs` | **PASS (exit 0)** | `5.57 s` | 证据尾段与自动补扫全绿 |
| 10 | `node verify/verify-startup-sync.mjs` | **PASS (exit 0)** | `6.76 s` | 启动三速率同步与无停止条全绿 |
| 11 | `node verify/verify-drive-scan-demo.mjs` | **PASS (exit 0)** | `2.55 s` | 切盘演示原型回归全绿 |
