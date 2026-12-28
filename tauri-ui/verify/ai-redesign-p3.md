# Tauri AI P3 · 真实入口、发布与只读下钻 · 2026-12-28

桌面按 [P2](ai-redesign-p2.md) 的命令及 [方案 B](ai-redesign-q3-addendum.md) 的发布屏障实现。分支 `feat/tauri-frontend`。未提交或推送。仅在工程 target 输出 exe。改前备份位于工程外的 `tauri-ui-preP3-backup`。

- [app](../js/app.js)、[flow](../js/flow.js)、[bridge](../js/bridge.js)：真实气泡和停靠拨片共用 onAnalyze；缺配置沿用配置栏或设置。扫描增强就绪后本地读取历史，点击再核对本次范围。确认前不请求模型；一次性 ticket 和 mode 启动，返回 jobId。强刷用新票据和 confirmCharges。断点清除在续跑气泡，明确确认清除本机全部。
- [控制器](../js/aiAnalysis.js)：监听 ai-analysis-event，启动回执后取一次 ai_snapshot 关联首包和代次，断序补快照，拒绝过时的扫描、任务、代次和序号。没有状态轮询。百分比由同一个 percent 驱动环心与 `SEAM + 360 × percent / 100`，暂停冻结，发布前最多 95，发布成功显示 100 后恢复空间值。取消丢弃草稿，保留扫描；重扫、切盘、改配置作废旧视图。暂停、继续、仅失败重试和本机重存均按 P2 对应命令操作。
- [卡片](../js/aiPanel.js)、[入口](../index.html)、[样式](../style.css)、[命中](../js/hover.js)：DOM 使用 stage-box 和当前 chrome 偏移，圆环按剩余宽度投影，扇区与外部标签共用 hover 命中。发布回执 summary 和历史版本独立；只在下钻后读 ai_items，按版本和桶绑定游标。每页至多 40 项，取全当前筛选后按风险或大小全局排序、每 5 条翻页。列表、卡片和键盘共用同一数组，不写 selected。大量目录时首开可能较慢，未做全盘实测。
- 后端边界：[published.rs](../src-tauri/src/evidence/analysis/published.rs) 当前固定 `source: "ai"`，只投影 `card.facts()`，不返回 evidenceRefs 或逐项缓存标记。界面展示返回的本机事实及来源，无法证明每条事实都被模型直接引用。汇总缓存来自进度 cached。未改后端、冻结引擎、Demo 或 GPUI 源码；灵核追问、入球/保留/撤回和回收留待后续阶段。

在 tauri-ui 下复核数据来源：

```text
rg -n 'ai_analyze|ai-analysis-progress|样例目录|离线工具资源|松塔|setInterval' js/aiAnalysis.js js/aiPanel.js js/app.js js/bridge.js
无命中。
rg -n 'api.items|s.receipt = p|p.scope.byBucket|v.summary|item.facts|item.purpose|api.snapshot' js/aiAnalysis.js js/aiPanel.js
命中：s.receipt = p；api.snapshot(j.id)；api.items(s.receipt.publicationId, bucket, cursor)；p.scope.byBucket；v.summary；item.purpose/reason/impact；item.facts。
```

## 验证与证据

38 个 JS/MJS 语法通过，prepare-dist、cargo test --lib（41/41）、debug、release 顺序通过；rust-ui/check.ps1 -SkipFmt -SkipClippy -SkipTests 通过。目标为 `src-tauri/target/{debug,release}/dashao-huo-tauri.exe`，分别 19,555,328 字节（18:56:08）和 12,705,280 字节（18:57:16），时间为 2026-12-28 本机时间。

[结果表](p3-checks.json)：P0、four-fixes、settings-about、drive-switch、hover-motion、startup-sync 通过，Demo 五时刻 diffPixels / maxDelta 均为 0。额外 verify-browser 在键盘模拟处 keyLen 期望 4 实际 0，改前备份复现，同样五帧像素全零。

[verify-tab-warn](verify-tab-warn.mjs) 只增加同期首页静置采样及 JSON 输出，未修改 25 ms 阈值。所有功能断言通过（含悬停退出归零）；**帧时断言失败**。[同期数据](p3-frame-times.json) 静置均值/最大 10.26/21.1 ms，悬停 10.95/27.2 ms（1 帧超限），详情 14.12/28.2 ms（4 帧超限）。前一次同组平均为 11.17/9.83/13.53 ms。静置也明显慢于约 6 ms 基线，按约定判为环境因素，不视为性能门槛已通过。末轮只修取消后的扫描标记保留，复验库测试、构建、P3 专项及 GPUI 检查。

[离线专项](verify-ai-real.mjs) [49 条断言及 IPC 记录](p3-report.json)：Chrome 本地文件加载 dist，禁止 HTTP(S)/WS(S)，网络记录为空；模拟事件、确认和重启，未实际调用外网或模拟系统断电。前端只发 jobId，测试替身核对失败目标集合；真实分派隔离另由 P2 Rust 测试覆盖。

- [确认](p3-confirm.png) · [运行](p3-running.png) · [冻结](p3-paused.png) · [失败缺口](p3-gaps.png) · [95%](p3-cap.png) · [保存失败](p3-save-failed.png) · [发布](p3-published.png)
- [960×600](p3-card-960x600.png) · [720×450](p3-card-720x450.png) · [720×900](p3-card-720x900.png) · [1360×620](p3-card-1360x620.png) · [查看全部](p3-list.png) · [恢复和版本](p3-recovery.png)
