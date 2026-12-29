# 真实端展开棒 C：拨片逐项领飞（停等）

2026-12-29 · 已同步 dist。展开专项 **29/29**（原 A/B 16 项，新增 C 13 项），指定命令全部串行退出 0。原始记录：[C 组量测](./ai-drill-fixC/measurements.json) · [A 组](./ai-drill-fixA/measurements.json) · [B 组](./ai-drill-fixB/measurements.json)。

## 接手审计与处置

接手时已有巡航、焦点、批次和按钮，dist 未同步，专项止于 B8。保留符合规格的实现。本次续作修改 aiDrillTour.js、aiAnalysis.js、app.js 和 verify-ai-drill-expand.mjs，新增本报告与量测。下表区分原有接入和实际修正。

| 文件 | 保留 | 发现与处置 |
|---|---|---|
| [aiDrillTour.js](../js/aiDrillTour.js) | 180°/s、局部 1/30 s 限步、解析加减速、短刹、最近等价角、按 ID 定位、5 项分批、开 360/收 200 ms | 切换排序后同体积仅按扫描序会偏离 P4，改按当前 P4 稳定次序；重复聚焦同段不重启开动画；简述只取 purpose/reason/impact，缺项省略，同文不同字段保留。 |
| [aiAnalysis.js](../js/aiAnalysis.js) | 会话接管、自动首项与抢先取消、原有发布门禁、关闭回交、按本批份额归一 | 先前缺 P4 当前排序传递；聚合段点击清空当前项；重复记录导致计数偏大；零份额仍追上个目标；缩放时 decorate 写投影却不重定位。现按发布版本读取排序，按 ID 去重，点组进入首个对应成员，零份额只展示不造弧，视口同步时重定位，快照保留全桶批数；补齐上下键。 |
| [flow.js](../js/flow.js) | bladeOwnedByAi 抑制闲置归位，交接后沿用 aiHandoffClamp | 已接入，未修改；静置与中途退出逐帧验证。 |
| [stage.js](../js/stage.js)、[aiDrillOverlay.js](../js/aiDrillOverlay.js) | stage 负责调用绘制，焦点由 aiAnalysis 输出到段半径与 focusExpand，叠层消费焦点，按当帧拨片角计算 bladeRect | 接手时链路已齐，未改绘制、标签排布或 A 的展开几何；补动态避障量测。 |
| [app.js](../js/app.js) | realScan.update 后 analysis.advance；snapshot 可见渲染角、段和焦点 | 在 decorate 前同步有效比例；补成员 ID、保留焦点原始精度，避免近终点四舍五入过早判满。 |
| [aiPanel.js](../js/aiPanel.js)、[style.css](../style.css) | 已有名称、等级、简述、批内序号、上下项、下一批、末批回分类/看清单和禁用态 | 保留；验证真实 DOM 按钮、字段缺省、末批两条路径和窄窗边界。 |
| [verify-ai-drill-expand.mjs](./verify-ai-drill-expand.mjs) | 原 A/B 断言与检查集 | 补 C 组，逐帧用最终画面而非动画计划自证；独立输出 C 量测。 |

## 状态与边界

1. 点击后沿用 A 的 loading → entering → active。快页点击 +800 ms 到 active，随后等待 1300 ms。用户先点段、标签、下一项或有效方向键即取消自动首项；只触发一次，不自动跳项或跨批。
2. 队列以本版本 P4 最近的排序为准。风险顺序为保护、核对、建议，同级按体积降序。按 objectId 找独立弧或所属 memberIds，按 drillKey 绑定焦点。首批保持全桶几何；后续批按本批 shareBytes（旧数据回退 attributableBytes、bytes）归一，保留全桶总量和对象数，标明“本批占比”。
3. 换目标取当前角最近的模 360° 等价角，反向先制动。advance 只推进一支拨片；decorate 只读领飞状态。到位归零速度，等待输入。收起时关闭焦点并循最近方向归位，leaving 结束由 handoffSessionBlade 交还实际角；看清单复用 plan 路径。
4. 首轮综合回归暴露重新打开“查看全部”时沿用上次体积排序，改变了 P4 默认入口。已恢复每次重新打开 P4 默认按风险，领飞只读取最近列表顺序。原 verify-ai-real 断言未改，完整复跑通过。

## 实测

离线 Chromium 加载 dist，使用脚本内 Tauri IPC 桩、真实 DOM 和画布，暂停系统 rAF，以 tickManual 推进前端时钟。计数起点在预置清单后、点击分类前。各帧比较未绕回的显示角差与 180 × min(dt, 1/30)，只扣双精度末位噪声；终点按最终画面实际弧中角模 360° 比较。时序容差一帧，终点上限 1°。

| 刷新率 | 首项 ms | 开满 ms | 收完 ms | 峰值 °/帧 | 最大终差 ° | 跨零次数 |
|---:|---:|---:|---:|---:|---:|---:|
| 30 | 2100 | 366.67 | 200 | 6.00 | 5.68e-14 | 2 |
| 60 | 2100 | 366.67 | 200 | 3.00 | 5.68e-14 | 2 |
| 120 | 2100 | 366.67 | 200 | 1.50 | 0.00e+0 | 2 |

- 金样 P4 逐页读取并与底条逐项比对：wsl → setup → wcache → temp → bin。三频均覆盖反向、双向跨零、快连点、非零速度按 Esc 和归位；另覆盖 9/16/31/120/200/7 ms 不等帧长及抢先点标签。
- 60 Hz 到位后静置 10 s（600 帧），每帧角度恒为 287.610344827°，对象 wsl，选中集合始终为 [other_0]，已选数和字节未变。静置总 IPC 0；所有 C 场景从点击分类起 ai_ask、ai_start 都为 0，无 ai_plan 写入。这里测的是应用时钟上的连续 10 s。
- 混合等级、体积并列、重复 ID、零份额、缺字段样本：12 个不同 ID 分 5/5/2，首批全桶 7600 B、后两批 4000/2300 B，回上一批恢复全桶；两次走到末项分别验证回分类和看清单。100 项分组点击进入 g5 所在批；窗口由 1280×800 缩至 720×450，t0 从独立弧转为尾段，终差 0°。
- 六视口：1280×800、960×600、720×450、720×900、1360×620、854×533 @1.5。共 6233 次采样（含操作后的零步长复绘），3639 次移动包围盒更新校验，24873 次可见标签矩形检查，和拨片、实际底条、标题、图例、其他标签交集 0。所有场景最大终差 2.274e-13°。

## 最终串行回归与存量对比

在 tauri-ui 目录执行。A/B 原有 16 项全部保留，金样边缘误差 1.953999628767633e-7 px、角误差 4.999999987376214e-7°；C 新增 13 项。检查脚本如下，耗时为最后一轮实测。

| 命令 | 结果 | 秒 |
|---|---|---:|
| npm run prepare:frontend | 通过，dist 已同步 | 0.58 |
| npm run check:js | 通过，14 模块 | 2.08 |
| node verify/verify-ai-real.mjs | 135 项通过 | 40.21 |
| node verify/verify-ai-drill-expand.mjs | 29 项通过 | 32.49 |
| node verify/verify-ai-real.mjs --p4 | 29 项通过 | 10.12 |
| node verify/verify-drive-switch.mjs | 通过 | 14.51 |
| node verify/verify-drive-cache-ai.mjs | 通过 | 2.98 |
| node verify/verify-evidence-gate.mjs | 7 项通过 | 9.54 |
| node verify/verify-evidence-tail.mjs | 7 项通过 | 5.48 |
| node verify/verify-startup-sync.mjs | 通过 | 6.45 |
| node verify/verify-drive-scan-demo.mjs | 通过 | 2.56 |
| node verify/verify-resize-layout.mjs | 通过 | 6.84 |

范围边界：末批“看清单”沿用现有 plan，返回来源同步、P4 详情和原位编辑留棒 D。未改 aiOrb 计数、demo、后端、展开几何、标签布局或 B2 常量。未切分支、未提交。
