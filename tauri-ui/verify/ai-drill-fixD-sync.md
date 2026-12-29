# 展开 D：详情、追问和核对清单同步 · 2026-12-29

基线：`1c0886a` 加工作树已有的 B2、启动 1–5 和展开 A–C。按 [展开差距 §2、§4 D](ai-drill-expansion-gap.md) 接通 `summary → drill → cards → plan`。点弧和标签只聚焦，点“详情”才打开当前对象卡；“查看全部”仍从摘要直达 `cards(all)`。验收使用 `prepare:frontend` 生成的真实前端、离线 Chrome/CDP 和模拟 Tauri IPC，未接付费模型或真实磁盘。[底条截图](ai-drill-fixD/drill-controls.png) · [D 组原始量测](ai-drill-fixD/measurements.json)。

## 来源与返回

`session.sources` 只保存当前扫描会话内的来源。进入子视图前压入 `view / publicationId / bucket / objectId / batchIndex / sort`，同时保留该层的列表、投影和拨片轨迹引用。`select` 在本层切换对象并清掉旧问答和路径展开，下一次压栈读取最新对象；逐项浏览不增加返回层数。`close` 弹栈并核对版本，卡片按 ID 定位，清单来源不依赖 `s.drill` 是否存在。

| 操作 | 返回落点 |
|---|---|
| 摘要 → 清单 | 摘要，按当前版回执显示已选数与桶角标 |
| 摘要 → 查看全部 → 清单 | 原全部列表的排序、页和对象，再返回摘要 |
| 展开 → 详情 → 清单 | 原桶卡片，再返回原批次、原焦点和领飞角度 |
| 展开 → 小球或末批“看清单” | 直接返回展开；若在首讲前进入，返回后等待手动操作 |

详情复制领飞队列作为 P4 列表，复用已取回的数据，不重读 `ai_items`。卡内改排序不重排原始投影。每页 5 项，当前行 `aria-current=true` 并滚入可见区。仅可见的 `drill` 推进计时、焦点和拨片；详情或清单打开时冻结，不自动切到下一项。D3 同名父子样本从第 2 批、风险排序进入卡片，卡内切换体积排序并进入清单，逐层返回后 **原批次保持，角差 0°，计时差 0 s**。D7 在三层来源下验证重扫与 D → C 切盘，来源深度 3 → 0；另用失效回执验证旧卡、分页记忆、来源和选择清空。切版等待 `ai_plan(reset)` 成功，清空选择、排序记忆和旧版投影。

## 权限矩阵与回执

底条与卡片共用 `decisionPolicy → decisions / edit → ai_plan(publicationId, objectId, action)`，绑定当前对象，派发前再核对权限。没有纳入权限时用短句说明原因；请求在途禁用编辑按钮。清单的移出只允许当前版已选 ID。依据：[published.rs](../src-tauri/src/evidence/analysis/published.rs) 的 `allowedActions` 与 [review.rs](../src-tauri/src/evidence/analysis/review.rs) 的 `Choices::edit`。

| 当前项 | 纳入或撤回 | 保留或取消保留 |
|---|---|---|
| 当前版 `suggested` | 有 `add` 且未选、未保留、未被上级覆盖或子项阻断才可纳入；已选可撤回 | 有 `keep` 才可用 |
| 当前版 `review` | 无，提示待核对 | 有 `keep` 才可用 |
| 当前版 `protected` | 无，提示要保护 | 有 `keep` 才可用 |
| `insufficient` / 无正式判定 | 无，依据不足；真实弃判不返回卡片，D 组额外注入异常行验证拒绝 | 无 |
| 历史版 | 无，即使夹具误带 `add` 也只读 | 无，即使误带 `keep` 也只读 |

回执到达前不预选、不提前播成功动画。拒绝纳入时保留回执中的原选择；失效时销毁会话。D1 保护、待核对和缺 `add` 的底条/卡片切换总 IPC 为 0，D5 依据不足和 D6 历史项同样断言无额外 IPC。P4 还验证了保护卡即便触发过期的 `add` 按钮事件也不会发送请求。

展开环按 `objectId / memberIds` 标出可见段的已选数，不把其他批次的选择挂到桶内第一个弧段。摘要、卡和清单沿用外带桶角标；小球读本版清单总数和容量。D4 全桶 `shareBytes` 合计 **99,000,000 B**，父项自身份额 10,000,000 B，子项 6,000,000 B。卡内先纳入子项，再从底条纳入父项，最后从清单移出：回执项数 **1 → 1 → 0**，容量 **6,000,000 → 16,000,000 → 0 B**。按服务端最外层目录计量，移出父项不复选子项。已保留子项阻断父项，取消保留后仍需手动纳入。全局发布四数和等级点不随清单编辑改变。

## 请求证据

| 场景 | `ai_ask` 增量 | 实测 |
|---|---:|---|
| 卡内或原位点“为什么”“影响” | 0 | 直接读当前 `reason / impact` |
| D2 在卡内明确询问影响 | 1 | `custom-pub-42 / parent / impact`，切到同名 `child` 后迟答未显示 |
| P4 原位点“进一步询问模型” | 1 | `ledger-7 / id0 / impact`，打开对应卡；关闭后换项再打开另一张卡，迟答未显示 |

问答按会话、版本、卡片上下文、对象 ID、问题实例和请求代次校验。[完整 P4 调用日志](p4-report.json) 共 5 次 `ai_ask`，包括既有的显式询问、超时后手动重试、纯文本展示和换卡迟答 4 次，以及新增原位询问 1 次。P3、P4、展开专项的外网请求均为 0。40 / 41 / 100 项分别验证全部直开和桶展开各读 1 / 2 / 3 页，批次数 8 / 9 / 20，末行 ID、去重数和批次均正确。

## 文件与最终串行结果

- [aiAnalysis.js](../js/aiAnalysis.js)：来源栈、显式详情、问答路由、回执派发和失效处理。
- [aiPanel.js](../js/aiPanel.js)、[style.css](../style.css)：底条、权限短句、定位行和返回文案；复用既有 540 × 66 的领飞条空间。
- [aiOrb.js](../js/aiOrb.js)：展开条清单入口、按段 ID 绑定的角标及发布版总数。
- [verify-ai-drill-expand.mjs](verify-ai-drill-expand.mjs)、[verify-ai-real.mjs](verify-ai-real.mjs)、[verify-ai-review.mjs](verify-ai-review.mjs)：D1–D7、四视口定位和条内命中、P4 三来源与分页。原脚本运行时同步刷新各自报告和截图。

在 `tauri-ui` 下串行执行，对比 [棒 C 存量](ai-drill-fixC-tour.md)。

| 命令 | 结果 | 秒 |
|---|---|---:|
| `npm run check:js` | 通过，14 模块 | 2.22 |
| `npm run prepare:frontend` | 通过，dist 已同步 | 0.92 |
| `node verify/verify-ai-drill-expand.mjs` | 29 → 36，原 A/B 16、C 13 全保留，新增 D 7 | 38.40 |
| `node verify/verify-ai-real.mjs` | 135 → 147，通过 | 42.22 |
| `node verify/verify-ai-real.mjs --p4` | 29 → 47，通过，含 verify-ai-review | 17.90 |
| `node verify/verify-drive-switch.mjs` | 通过 | 14.87 |
| `node verify/verify-drive-cache-ai.mjs` | 通过 | 3.12 |
| `node verify/verify-evidence-gate.mjs` | 7 项通过 | 9.61 |
| `node verify/verify-evidence-tail.mjs` | 7 项通过 | 5.73 |
| `node verify/verify-startup-sync.mjs` | 通过 | 6.56 |
| `node verify/verify-drive-scan-demo.mjs` | 通过 | 2.52 |
| `node verify/verify-resize-layout.mjs` | 通过 | 6.76 |

三组 AI 验收合计 193 → 230，新增 37 项。展开金样边缘误差 1.954e−7 px、边界角误差 5e−7°，与 C 报告一致；30/60/120 Hz 领飞峰值 6/3/1.5° 每帧，最大终差 2.274e−13°，本轮 24,945 次标签矩形检查无交集。未改展开几何、标签布局、领飞运动学和 Rust 后端；本棒不涉及 `cargo test --lib`。未提交或切分支。
