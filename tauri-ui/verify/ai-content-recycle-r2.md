# 真实端 R2 回收记录页只读预览验收报告

2026-12-30 · R2 棒（回收记录页只读预览列表 UI + R1 `recycle_preview` 数据接入 + F1 回收空态壳退场）· 基线 `1c0886a` + B2 / 启动 1–5 / 展开 A–E2 / F1–F4 / R1 未提交改动。本棒严格保持只读决策：**零写操作、零还原/删除/清空入口、不显示已还原历史、无批量操作按钮、不读应用日志充数、不改 R1 命令契约**；未改动 `rust-ui/**`、`tauri-ui/src-tauri/**`、`tauri-ui/js/bridge.js`、`tauri-ui/js/filesPage.js` 与 `tauri-ui/js/demo/**`；未 commit / 未切分支。

- 控制器实现：[tauri-ui/js/recyclePage.js](../js/recyclePage.js)
- 专项验收脚本：[verify-recycle-readonly.mjs](verify-recycle-readonly.mjs) · 实测 JSON：[measurements.json](recycle-readonly-r2/measurements.json)
- 专项截图：[1280×800 四行样本](recycle-readonly-r2/four-1280x800.png) · [720×450 四行样本](recycle-readonly-r2/four-720x450.png) · [720×450 超长原路径折行](recycle-readonly-r2/longpath-720x450.png) · [返回概览前](recycle-readonly-r2/02-overview-before-return.png) · [返回概览后（0 像素差）](recycle-readonly-r2/03-overview-after-return.png) · [Demo 48.60s 原图](demo-content-gap/gold-51-48.60.png)

---

## 1. 页面几何对齐（对照 Demo 回收页 Δ48.60s）

脚本读取 Demo `buildLayout` 与 `computeState(t0 + 48.60)`，对照四行只读样本的真实 DOM 矩形（扣减舞台平移 `stageX/stageY` 并除以 `viewScale`）。五视口 26 个核心锚点最大偏差均 ≤ 0.006 逻辑 px（远低于 ≤ 4 px 门槛）。

| 1280×800 锚点 | Demo (`PAGE`) | R2 实测 | 绝对偏差 (px) |
| --- | --- | --- | --- |
| 内容左 / 右 (`x0 / x1`) | 56 / 1224 | 56 / 1224 | 0 / 0 |
| 统计卡 (`card.x / y / w / h`) | 876 / 100 / 348 / 106 | 876 / 100 / 348 / 106 | 0 / 0 / 0 / 0 |
| 搜索框 (`search.x / y / w / h`) | 56 / 214 / 452 / 42 | 56 / 214 / 452 / 42 | 0 / 0 / 0 / 0 |
| 表头 (`listY / headH`) | 274 / 34 | 274 / 34 | 0 / 0 |
| 列锚点（图标中心 / 名称 / 大小右 / 归属 / 删除时间 / 状态右） | 124 / 152 / 716 / 746 / 930 / 1200 | 124 / 152 / 716 / 746 / 930 / 1200 | 0 / 0 / 0 / 0 / 0 / 0 |
| 四行顶边 (`row1..4.y`) | 308 / 392 / 476 / 560 | 308 / 392 / 476 / 560 | 0 / 0 / 0 / 0 |
| 四行高度 (`row1..4.h`) | 84 / 84 / 84 / 84 | 84 / 84 / 84 / 84 | 0 / 0 / 0 / 0 |

- **多视口最大偏差**：`1280×800` **0 px**、`960×600` **0 px**、`720×450` **0.006 px**、`720×900` **0 px**、`1360×620` **0 px**（每视口 26 锚点）。
- **小窗全路径可读性**：`720×450` 下测试 120+ 字符超长原路径（`C:\Users\Developer\Documents\Workspace\2025\ReleaseArchive\SubsystemAlpha\ModuleBeta\DeepNestedDirectory\BuildOutput\Cache`），`.recycle-cell-path` 采用 `white-space: normal; overflow-wrap: anywhere;` 自然折行，行高由 `84px` 自适应扩展至 `104` 逻辑 px，`scrollWidth=418 == clientWidth=418`、`scrollHeight=54 == clientHeight=54`，无 `ellipsis` 裁切且与下一行零重叠。
- **底部控制条避让**：跨页 AI 运行/暂停条或扫描停止条出现时（`data-bottom-bar="1"`），列表面板底边自动收束至 `bottom: 94px`，与 F3 一致。

---

## 2. 状态口径、字段语义与截断/失败文案表

### 2.1 数据时机与会话隔离口径

- **零预取 / 零自动轮询**：启动期、概览页、文件页及概览态切盘期间均不调用 `recycle_preview`（实测 `preRecycleCalls = 0`、`recycleCallsBeforeEnterD = 0`）；仅进入 `recycle` 页且当前盘卷会话未加载时发一次 `recycle_preview(driveKey, volumeIdentity, requestId)`。
- **预览内搜索**：搜索框占位符与 `aria-label` 均为「在预览中搜索」，仅对已加载的 ≤80 条预览做纯前端 180 ms 防抖过滤（按 R1 大小写不敏感 NFC 归一匹配名称与原位置，IME 组合期不触发过滤，清空还原全量与原滚动位置），全程 0 后端调用；无「全部 / 可还原 / 已还原」假筛选芯片。
- **同盘往返保留 / 换盘清栈 / 离页迟包丢弃**：同盘同卷往返 `overview ↔ recycle` 复用已加载预览并保留搜索词与 `scrollTop`（0 重复 IPC）；在途请求期间离开 `recycle` 立即调用 `session.cancel('page_leave')` 中止，迟到响应丢弃并计入 `staleResponsesDropped`；切盘（C:→D:）或换卷立即清空旧会话搜索与滚动状态，进回收页后按新 `(driveKey, volumeIdentity)` 重新预览。
- **返回概览零副作用**：通过 Esc、顶栏或错误条回概览不触发 `start_scan` 或 AI 发布重放，概览容量读数、环心 `(640, 400)`、已发布 `publicationId/summary` 与页面像素均 0 变化（实测 `pixelDiff = 0`）。

### 2.2 列表行只读字段口径

| 字段 | 正常值展示 | 缺失 / 边界值口径 | 禁止项核验 |
| --- | --- | --- | --- |
| 名称 | 原始显示名 | — | 无勾选框、无操作按钮（行内 `<button>/<input>/<a>` 数为 0） |
| 原位置 | `原位置 <originalLocation>`（完整折行） | `originalLocation === null` → **「原位置未知」** | 禁止省略裁切误读路径；禁止推断可还原 |
| 大小 | 二进制单位（`B / KB / MB / GB / TB`） | `sizeBytes === null` → **「大小未知」**；真实 `0` → **「0 B」** | 绝不把 `null` 显示为 `0 B` |
| 归属徽标 | `original_volume` → **「本盘」** | `original_location_unknown` / `originalLocation === null` → **「归属未知」**（`data-unknown-origin="1"`） | 绝不标「可还原」 |
| 删除时间 | `YYYY-MM-DD HH:MM` | `deletedAt === null` → **「删除时间未知」** | 绝不编造 1970 时间 |
| 状态 | 固定 **「预览」** | 固定 **「预览」** | 绝不出现「可还原 / 已还原 / 还原 / 删除 / 清空」 |

### 2.3 六态与截断/失败文案表

| 状态 | 触发条件 | 顶部统计卡文案 | 截断提示 / 列表区文案 | 操作入口 |
| --- | --- | --- | --- | --- |
| **正常预览（可能截断，`checkedCount = null`）** | `statistics.ok && preview.ok && entries.length > 0 && mayBeTruncated` | `系统回收站 · 此盘预览` · `{总量} · {项数} 项` · `已保留 N 条（保留上限 80 · 检查上限 2,048）`（**不编造已检查数**） | 工具条胶囊：`仅显示前 80 条预览 · 检查上限 2,048 条` | 预览内搜索（纯前端） |
| **触达 80 / 2,048 截断上限** | `hitRetainedLimit \|\| hitCheckedLimit` 且 `checkedCount !== null` | `{总量} · {项数} 项` · `已保留 80 / 80 条 · 已检查 2,048 / 2,048 条` | 工具条胶囊：`仅显示前 80 条预览 · 已检查 2,048 / 2,048 条（触达上限）` | 预览内搜索（纯前端） |
| **可靠空态 (`empty`)** | `isReliablyEmpty === true`（可靠零统计且空明细且未触达上限） | `0 B · 0 项` · `此盘系统回收站当前为空` | 无截断胶囊；空态面板：`此盘系统回收站为空` | — |
| **0 条但总量非零 (`entries_unavailable`)** | `preview.ok && entries.length === 0 && !isReliablyEmpty` | 正常显示 `{总量} · {项数} 项`（或 `总量未知`） | **不渲染空态**；面板：`明细暂不可用` + 统计与上限说明 | `重试读取预览`（仅重发 `recycle_preview` 三元组） |
| **统计失败 (`stats_failed`)** | `statistics.status === 'error'` | 主值：**「总量未知」**；副行：`仅报预览口径 · 已保留 N 条（保留上限 80 · 检查上限 2,048）`（或 `已检查 X / 2,048`） | 若明细成功则正常渲染预览列表，不被全页错误遮挡 | 统计卡独立按钮 **`重试统计`**（仅重发 `recycle_preview` 三元组） |
| **明细失败 (`preview_failed`)** | `preview.status === 'error'`（`entries === null`） | 若统计成功仍独立显示 `{总量} · {项数} 项` + `统计已获取 · 预览明细读取失败` | **不渲染空态**；面板：`预览明细读取失败` + 独立错误原因 | 明细区独立按钮 **`重试读取明细`**（仅重发 `recycle_preview` 三元组）+ `返回空间概览` |
| **非固定盘 (`unsupported_drive`)** | `drive.kind` 非固定盘或后端返 `unsupported_drive` | `非固定盘暂不支持` | 页内错误条：`{盘符} 不是本地固定盘，暂不支持系统回收站预览` | `返回空间概览` |
| **离线 / 换卷 stale (`drive_offline` / `volume_changed` / `stale`)** | 后端返 `drive_offline` / `volume_changed` / `stale` | `磁盘已离线` / `磁盘卷已变化` | 页内错误条：`已离线或暂不可访问` / `卷身份已变化，当前预览已失效` | `返回空间概览` + `重试读取` / `重新预览` |

---

## 3. 改动文件清单

- **新增**：
  - [tauri-ui/js/recyclePage.js](../js/recyclePage.js)（经 `npm run prepare:frontend` 同步至 `tauri-ui/dist/js/recyclePage.js`）：R2 只读回收记录页控制器、`RECYCLE_GEOMETRY`、严格 `null/0B` 与时间格式化、R1 大小写不敏感预览内搜索与会话状态管理。
  - [tauri-ui/verify/verify-recycle-readonly.mjs](verify-recycle-readonly.mjs)：R2 专项验收脚本（18 项断言，含五视口 26 锚点几何、六态 + 0 条非零/离线/换卷、预览内搜索、切页迟包丢弃、换盘清栈、返回概览零像素差与全链路 IPC 审计）。
  - [tauri-ui/verify/recycle-readonly-r2/](recycle-readonly-r2/)：实测 `measurements.json` 与截图证据。
  - [tauri-ui/verify/ai-content-recycle-r2.md](ai-content-recycle-r2.md)：本验收报告。
- **修改**：
  - [tauri-ui/index.html](../index.html)：在 `#stage-box` 内 `#files-page` 后新增 `#recycle-page`。
  - [tauri-ui/style.css](../style.css)：新增 `.recycle-page` 样式（对齐 Demo `PAGE` 几何、卡片/表格/徽标/错误条/小窗长路径折行/底部控制条避让）。
  - [tauri-ui/js/app.js](../js/app.js)：实例化并同步 `recyclePage`、接入 `onDriveSwitch` / `onVolumeChange`、接入全局 Esc 优先级、`getState().recycle` 快照，退场 `nav.shellCopy`。
  - [tauri-ui/js/stage.js](../js/stage.js) & [tauri-ui/js/flow.js](../js/flow.js)：退场 F1 回收页画布空态壳（`paintContentPageShell` 与 `CONTENT_PAGE_SHELLS.recycle`）。
  - [tauri-ui/package.json](../package.json)：`check:js` 追加 `node --check js/recyclePage.js`（共 16 模块）。
  - [tauri-ui/verify/verify-content-nav.mjs](verify-content-nav.mjs) & [tauri-ui/verify/verify-recycle-preview-r1.mjs](verify-recycle-preview-r1.mjs)：对齐 F3 调整 F1/F2 旧壳预期的同口径，将原断言「回收页保留 F1 空态壳」更新为断言「F1 回收空态壳退场且 R2 回收页真实接通可靠空站」，原有零写入、隔离、焦点、三元组与迟包断言完整保留。
- **红线零改动核验**：`rust-ui/**`、`tauri-ui/src-tauri/**`、`tauri-ui/js/bridge.js`、`tauri-ui/js/filesPage.js`、`tauri-ui/js/demo/**` 零改动；`dist` 与源文件 SHA-256 逐字节一致。

---

## 4. 串行实跑逐脚本结果与存量对比

环境：Windows x64 10.0.26300，AMD Ryzen 7 H 260 w/ Radeon 780M Graphics（16 逻辑处理器），Node v24.16.0，Chrome Headless 159.0.8154.113，DPR 1，离线合成 Tauri IPC（零外网、零页面异常、零 console 错误）。

| 检查命令（`tauri-ui` 下串行执行） | 改动前基线（R1 后） | 改动后实测（R2） | 关键实测数字 |
| --- | --- | --- | --- |
| `npm run check:js` | PASS（15 模块） | **PASS（exit 0，16 模块）** | 新增 `js/recyclePage.js` 与全部脚本语法全绿 |
| `npm run prepare:frontend` | PASS | **PASS（exit 0）** | `dist/{index.html,style.css,js/app.js,js/recyclePage.js}` 与源码 SHA-256 逐字节一致 |
| `node verify/verify-recycle-readonly.mjs`（新增） | — | **PASS 18/18（exit 0）** | 26 锚点 4 视口 0 px / 720×450 最大偏差 0.006 px；四行行高均 84 px；小窗超长路径完整折行（row0=104 px，`scrollWidth=clientWidth=418`，0 裁切）；六态 + 0 条非零/离线/换卷全通过；预览内搜索 0 后端 IPC；切页迟包 `staleResponsesDropped=+1`；换盘 C→D 零预取且清栈重拉；回概览容量/发布状态 0 变更且截图 `pixelDiff=0`；全程 0 写/还原/删除/日志 IPC |
| `node verify/verify-recycle-preview-r1.mjs` | PASS（12 次调用，旧壳保留） | **PASS（exit 0，13 次调用）** | R1 桥接全部契约不变 + R2 回收页真实接通（`r2RecyclePageConnected=true`），0 非回收预览 IPC，`staleResponsesDropped=3`、`cancelledRequests=3` |
| `node verify/verify-content-nav.mjs` | PASS 10/10（旧壳 diffFilesRec） | **PASS 10/10（exit 0）** | `diffOvFiles=202,873`、`diffFilesRec=70,886`、`writeIPC=0`、就绪态仅 `['browse_directory','recycle_preview']` 各首读一次、`focusDiffPx=2,110`、展开恢复 `bladeAngDelta=0°`、环心 `(640,400)` 锁定 |
| `node verify/verify-files-readonly.mjs` | PASS 22/22 | **PASS 22/22（exit 0）** | F3/F4 零回退：五视口最大偏差 0.006 px、10 万行 500 页滚动 5,012 ms / 567 帧 / 峰值 32 行 / 长任务 0、详情抽屉 503.02 ms、0 禁用 IPC |
| `node verify/verify-ai-drill-expand.mjs` | PASS 50/50 | **PASS 50/50（exit 0）** | 展开 A–E2 全 50 项通过，`maxEdgeErr=0.0000px`、`maxAngErr=0.00000°` |
| `node verify/verify-ai-real.mjs` | PASS 147 项 | **PASS 147 项（exit 0）** | 默认主流程、6 视口锁位、180°/s 巡航、发布队列与 1.5s 闪现全绿 |
| `node verify/verify-startup-sync.mjs` | PASS 6 组 | **PASS 6 组（exit 0）** | 快/中/无总量三种速率、`maxAbsDelta=0`、splash 无停止按钮、首页停止条与错误出口全绿 |
| `node verify/verify-drive-switch.mjs` | ALL PASSED | **ALL PASSED（exit 0）** | 8 组必测场景 + E/F + 30fps MP4 全通过，`staleEventsDropped=7`，换卷失效触发重扫，0 异常 |
