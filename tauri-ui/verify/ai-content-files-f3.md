# F3 文件浏览：只读列表、目录导航与搜索验收

2026-12-30 · [专项脚本](verify-files-readonly.mjs) **15/15 通过**。基准窗 29 个锚点最大偏差 **0 px**，五视口最大偏差 **0.006 逻辑 px**。10 万项合成目录连续滚动 **5,018 ms**，峰值 **32 个挂载行**，主线程 **>50 ms 长任务 0 个**。指定回归全部通过。

证据：[逐项量测 JSON](files-readonly-f3/measurements.json) · [1280×800 六行](files-readonly-f3/six-1280x800.png) · [720×450 六行](files-readonly-f3/six-720x450.png) · [Demo 39.12 秒原图](demo-content-gap/gold-45-39.12.png)

## 半成品审计与文件范围

| 处理 | 审计结果和改动 |
|---|---|
| 保留 | [index.html](../index.html) 已有 `#files-page`， [stage.js](../js/stage.js) 已停用交互态文件页的画布壳， [package.json](../package.json) 已包含文件页语法检查。[filesPage.js](../js/filesPage.js) 已具备目录帧、分组数组、节点池、类型图标、错误条、原生输入与键盘处理，继续在原控制器上修补。 |
| 补接 | 接手时 [app.js](../js/app.js) 仍只输出 F1 壳快照，没有创建或同步文件页；[style.css](../style.css) 无文件页样式。补上当前盘扫描槽、舞台缩放、页层透明度、键盘优先级、底部控制条避让和 `getState().files`，清理 [flow.js](../js/flow.js) 失效的文件页壳文案。 |
| 修正 | 原实现首组也插入 36 px 组头，六行整体下移；图标和名称分别偏左 42 / 40 px。首组已加载数并入表头，保留组间 36 px 分隔。修正每页复制全部已加载数组、滚动时线性查找选中项、晚到文件夹插入导致视野和焦点移动、排序时丢失待提交输入、隐藏页继续防抖、未知总量和无权限空目录误报。 |
| 补验收 | 新增 [verify-files-readonly.mjs](verify-files-readonly.mjs)、本报告和专项截图/JSON。调整 [verify-content-nav.mjs](verify-content-nav.mjs) 的旧壳及零读取预期、[verify-browse-directory-f2.mjs](verify-browse-directory-f2.mjs) 的旧壳预期，更新相应 [F1](content-nav-f1/measurements.json) 和 [F2](browse-directory-f2-smoke-report.json) 输出。原有零写入、无裸路径、导航隔离、错误与焦点断言保留。 |

沿用 F2 `bridge.browseDirectory`，没有修改桥接、后端、权限或 `js/demo`。范围止于只读目录；未接入勾选、清理、详情抽屉或回收站。没有提交或切换分支。

## 导航、搜索与渲染策略

- 当前槽键由 `scanId`、`generation`、规范化根和卷身份组成。容量完成且同轮登记后，以空 `dirToken` 首读根；已登记但索引不全的槽可按 F2 返回值浏览。准备中与无扫描结果分别提示，按钮回概览，文件页不启动扫描。同槽跨页复用，换槽清栈。
- 子目录只传行的 `dirToken`。栈帧保留 token、搜索词、滚动、焦点项、排序、已加载分组及游标。双击、箭头、Enter 进入，面包屑或上一级回退；链接不进入，未知大小不冒充零，缺少时间留空。Esc 按设置 → AI 进度详情/确认 → 文件页顺序处理。
- 当前目录 `query` 防抖 250 ms；输入法组合期间不提交、不导航。进入搜索时保留未过滤列表和索引引用，清空时恢复视野。切换 `size_desc` / `name_asc` 从当前目录第一页重拉。组头只计已加载项，未给可信总量且尚有游标时显示“已加载 N 项 · 还有更多”。
- 文件夹、文件分组内按响应顺序追加，以 `entryId` 去重并记录组内位置。混合列表行高总和为 `66 × 条目数 + 36`，单组不加分隔。直接由滚动位置算可见区，首尾各扩展最多 12 行，离屏节点回池。剩余距离 ≤792 px 时串行续拉，`limit=200`。每次请求核对序号、槽、栈帧、token、query、sort；插入上方文件夹时补偿滚动并按条目 ID 还原焦点。

## 六行对照

脚本读取 Demo `buildLayout` 和 `computeState(t0 + 39.12)`，对比测试页两文件夹、四文件的真实 DOM 矩形。表中按相同量纲合列，JSON 保留每个视口每个锚点的 `expected / actual / delta`。小窗扣除舞台平移和缩放后比较，并检查列内容和末行未裁切。只对照布局，测试数据不复制 Demo 清理状态。

| 1280×800 锚点 | Demo | F3 | 各项绝对偏差 px |
|---|---|---|---|
| 左、右、表头 y、高 | 56 / 1224 / 274 / 34 | 56 / 1224 / 274 / 34 | 0 / 0 / 0 / 0 |
| 搜索 x、y、宽、高、排序 x | 56 / 214 / 452 / 42 / 528 | 56 / 214 / 452 / 42 / 528 | 0 / 0 / 0 / 0 / 0 |
| 图标中心、名称、大小右、类型、时间、箭头中心 x | 124 / 152 / 716 / 746 / 930 / 1196 | 124 / 152 / 716 / 746 / 930 / 1196 | 0 / 0 / 0 / 0 / 0 / 0 |
| 组头 y、高 | 440 / 36 | 440 / 36 | 0 / 0 |
| 六行 y | 308 / 374 / 476 / 542 / 608 / 674 | 308 / 374 / 476 / 542 / 608 / 674 | 0 / 0 / 0 / 0 / 0 / 0 |
| 六行高 | 均 66 | 均 66 | 0 / 0 / 0 / 0 / 0 / 0 |

720×450 最大偏差 0.006 逻辑 px，720×900、1360×620、960×600 均为 0，均低于 4 px。

## 实测口径及存量对比

Windows x64 10.0.26300，AMD Ryzen 7 H 260 w/ Radeon 780M Graphics（16 逻辑处理器），Node v24.16.0，Chrome Headless 159.0.8154.113，DPR 1，关闭加速 2D Canvas。离线加载 dist 和真实前端桥接，以合成 Tauri IPC 回包；以下是前端浏览器量测，不代表实盘枚举、Rust IPC 或 WebView2 的耗时。

- 1280×800 合成 2,000 文件夹和 98,000 文件。逐次滚到已加载末尾，由真实滚动监听串行取满 500 页，最大并发 1，预载 8,682 ms。核对末项和总高 6,600,036 px 后，从顶至底按 rAF 连续滚动 5,018 ms，采样 678 帧。独立检查 DOM 行集合与条目 ID，最多可见 8，前后各最多 12，峰值挂载 32。`PerformanceObserver('longtask')` 覆盖滚动区间并排空记录，>50 ms 为 0；预载不计入滚动窗口。
- “镜像”防抖实测 255 ms，只返回“工作镜像.iso”。清空恢复 86 项和 scrollTop 1716；“项目”筛选下进入两级后点根，恢复 81 项、搜索词和 scrollTop 990，再清空恢复 1716。故意逆序释放 2 个旧请求，丢弃 2，串页 0。IME 组合期 Enter 触发请求 0、导航 0。
- 无扫描时读取和启动扫描均为 0；权限不足、stale、换卷分别显示错误，可刷新并返回上级；空目录独立展示。追加页首次出现文件夹时原文件位置偏移 0 px、键盘焦点保持。
- [F1 基线](ai-content-nav-f1.md) 就绪态导航 IPC 0 次；F3 首进只多 1 次只读根查询，同槽重入不重复请求，写命令仍为 0。概览→文件页像素差从原壳 473,211 变为真实空目录 202,824，焦点环差分仍为 2,110 px，展开恢复角度差仍为 0°。F2 原有两页 200+120、320 个唯一 ID、查询 40 个命中不变。旧壳无 10 万项滚动基线，不计算性能提升比。

## 串行执行结果

| 命令（`tauri-ui` 下） | 结果 |
|---|---|
| `npm run check:js` | PASS，含文件页共 15 个模块 |
| `npm run prepare:frontend` | PASS，dist 的 HTML、CSS 和 js 文件逐字节与源码一致 |
| `node verify/verify-files-readonly.mjs` | PASS 15/15，零外网、零未捕获异常 |
| `node verify/verify-content-nav.mjs` | PASS 10/10，切换、隔离、跨页 AI、焦点和五视口 |
| `node verify/verify-browse-directory-f2.mjs` | PASS，13 次目录读取、非目录 IPC 0、异常 0；UI 首屏 200/320、还有更多 |
| `node verify/verify-ai-drill-expand.mjs` | PASS 50/50 |
| `node verify/verify-ai-real.mjs` | PASS，默认主流程 147 项 |
| `node verify/verify-resize-layout.mjs` | PASS，5 个尺寸全部 after 断言 |
| `node verify/verify-startup-sync.mjs` | PASS，三种速率与停止按钮、错误出口、首页控制条共 6 组 |

最后四个命令列出仓库复跑路径；本轮使用与 `verify/` 同级的临时输出目录运行字节一致的原脚本和夹具，读取同一份 dist，以保留存量回归截图与报告。临时目录已清理。
