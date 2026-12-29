# 真实端展开 E1：份额可信度（`attributionStatus`）后端定型与前端门禁验收报告 · 2026-12-30

- **基线**：`HEAD 4ded477` + 工作区既有 B2 / 启动 1–5 / 展开 A–D 未提交改动（未 commit、未切分支）
- **方案基线**：[demo-content-gap.md](demo-content-gap.md) 第 3、第 5 节 E1 与决策 1（本棒只做可信度数据契约与门禁，不做 E2 余量底纹/微项实名呈现改造）
- **红线核对**：
  - 未修改 `tauri-ui/src-tauri/src/evidence/analysis/wire.rs`（模型请求体与校验协议）、`store.rs`（缓存键与持久化账本结构）、`worker.rs`（发布屏障、95% 进度门与 `Summary` 计数）；
  - 未修改 `tauri-ui/js/demo/*`、未做 E2 视觉呈现改造、未涉及任何文件浏览或回收站代码；
  - 彻底清除前端与后端摘要中所有用原始 `bytes` / `attributableBytes` 回退画比例的分支（`grep` 清零）。

---

## 1. 状态 / 原因码枚举表与字段口径

### 1.1 状态与原因码枚举

定义于 [published.rs](../src-tauri/src/evidence/analysis/published.rs)（前端同步常量于 [aiDrill.js](../js/aiDrill.js)）：

| 类型 | 枚举值（JSON 序列化） | 语义 | 触发条件 |
|---|---|---|---|
| `AttributionStatus` | `trusted` | 可信份额 | 桶内有 ≥1 张入卡 `Decision`，全部入卡项 `objectId`/路径非空且唯一、无路径/跨桶/子超父矛盾、且 `0 < ΣshareBytes ≤ T`，同时输出精确 `residualBytes = T − ΣshareBytes` |
| `AttributionStatus` | `unattributed` | 不可拆分占比（安全回退） | 任一条件不满足、无入卡项、全零份额，或旧缓存/旧响应缺失 `attributionStatus` 字段 |
| `AttributionReason` | `no_cards` | 桶内无入卡项 | 桶内 0 条入卡 `Decision`（含全 `Insufficient` 或非零扫描桶无候选行） |
| `AttributionReason` | `missing_share` | 缺少可信份额 | 后端行/候选长度不匹配或 `objectId`/路径为空；或前端收到缺少 `attributionStatus` / `shareBytes` 的旧缓存与残缺响应 |
| `AttributionReason` | `invalid_share` | 份额或树关系无效 | 子超父（`child_sum > own_size`）、重复 `objectId`（同桶或跨桶）、同规范化路径不同 ID 冲突（Windows 忽略大小写）、`row.path != entry.path`、跨桶祖先冲突、前端 `shareBytes` 非法/负值或后端口径字段不一致 |
| `AttributionReason` | `overflow` | 份额合计超桶总量 | 去重后 `ΣshareBytes > T`（含 `T = 0` 且 `ΣshareBytes > 0`，或累加溢出 `u64`） |
| `AttributionReason` | `zero_share` | 有卡但份额全 0 | 桶内 ≥1 张卡、无上述冲突与超额，但 `ΣshareBytes == 0` |

### 1.2 输出载体字段一致性口径

| 载体 | `trusted` 时输出 | `unattributed` 时输出 | 序列化属性 |
|---|---|---|---|
| `Receipt.bucketOverview[b]` | `attributionStatus: "trusted"`、`attributionReason` 省略、`bucketBytes: T`、`shareSumBytes: W`、`residualBytes: T − W`、`protectedBytes: Σprotected_share ≤ T`、`dots[].shareBytes: w` | `attributionStatus: "unattributed"`、`attributionReason: <reason>`、`bucketBytes: T`、`shareSumBytes` 省略、`residualBytes` 省略、`protectedBytes: 0`、`dots[].shareBytes: 0` | 新增字段均为 `Option<T>` + `skip_serializing_if = "Option::is_none"`；零目录名/路径/凭据 |
| `Page`（`ai_items` 单桶查询 `bucket != "all"`） | 同 `bucketOverview[b]`（第 1 页、第 2 页…跨 40 条页边界完全一致） | 同 `bucketOverview[b]`（全页统一 `unattributed`，后页不可复活） | `bucket == "all"` 时页级 5 个可选字段省略，每条 `SuggestionView` 携带各自所属桶结论 |
| `SuggestionView`（`Page.items[]`） | `attributionStatus: "trusted"`、`attributionReason` 省略、`shareBytes: Some(w)`（`w ≥ 0`） | `attributionStatus: "unattributed"`、`attributionReason: <reason>`、**`shareBytes` 严格省略（`None`）** | `share_bytes` / `attribution_status` / `attribution_reason` 均 `skip_serializing_if = "Option::is_none"` |

---

## 2. 判定规则与前后端门禁

### 2.1 后端一次性桶级判定（`published.rs::project_attribution`）

1. **权威桶总量 `T` 对齐**：在 [snapshot.rs](../src-tauri/src/scan/snapshot.rs) 新增 `ScanSnapshot.bucket_totals: [u64; 5]`，由 [scan.rs](../src-tauri/src/scan.rs) `register_with_protections` 直接从 `ScanCompletePayload.categories` 写入，使后端 `T` 与前端 `scan-complete.categories` 逐字节一致（完整包含根直属独立文件及 `other` 桶的 `hidden_file_bytes`，不再漏算非目录项）。
2. **全量一次算清、跨页共享结论**：`receipt()` 与 `page_from_publication()` / `items()` 均基于整份 `Draft` + `Prepared` 调用 `project_attribution`，分页切片仅发生在整桶结论确定之后，确保首批（0..40）与后批（40..N）及 `bucketOverview` 结论严格一致。
3. **组件路径祖先去重（不按名字猜祖先）**：按规范化路径组件（Windows 统一小写与分隔符）索引入卡行，沿 `Path::ancestors().skip(1)` 寻找**最近入卡祖先**并扣减其直属入卡子树大小：
   - 跳过未入卡祖先（`Insufficient` 中层自动回退至更上层入卡祖先，无上层卡则各子卡独立计份额）；
   - 前缀相似兄弟（`Cache` vs `Cache2`）与同名不同路径目录（`Outer\Logs` vs `OtherBranch\Logs`，不同 `objectId`）严格隔离、均判 `trusted`；
   - 同规范化路径不同 ID（如 `SameDir` 与 `samedir`）或重复 `objectId`（含跨桶）或跨桶祖先冲突，整桶判 `unattributed(invalid_share)`。
4. **整桶原子降级**：按 `no_cards` → `missing_share` / `invalid_share` / 累加 `overflow` → `W > T` (`overflow`) → `W == 0` (`zero_share`) → `trusted` 判定。任一条件不满足即整桶 `unattributed`，`item_shares` 全部置 `None`（不做逐项猜测修复），且 `build_bucket_overview` 取消 `.unwrap_or(c.entry.size)` 原始字节回退。

### 2.2 前端一致消费与防复活门禁

1. **[aiDrill.js](../js/aiDrill.js) `computeDrillProjection`**：
   - 彻底删除 `attributableBytes` 与 `Number(item.bytes)` 回退分支；仅在桶级 `attribution`（若存在）与全部项均显式 `attributionStatus === 'trusted'`、全部 `shareBytes` 为有限非负数、无重复 ID 矛盾、`0 < ΣshareBytes <= T` 且与后端 `bucketBytes`/`shareSumBytes`/`residualBytes` 一致时返回 `status: 'ok', attributionStatus: 'trusted'`；
   - `buildDrillRenderArcs` 额外校验 `projection.attributionStatus === 'trusted'`，双重阻止伪段渲染；
   - 原有 §3 降级分段规则（`θmin` 32 CSS px、`K ≤ 12`、头尾与 5 项分组、`W + R === T`）保持不变。
2. **[aiDrillTour.js](../js/aiDrillTour.js)**：
   - `computeItemWeight` 仅读取 `attributionStatus === 'trusted'` 项的 `shareBytes`，禁止回退 `item.bytes`；
   - `computeBatchProjection` 在 `fullProjectionStatus !== 'ok'` 或桶级非 `trusted` 或后批任一项缺可信份额时立即返回原桶 `unattributed`（`isBatchLocal: false`, `segments: []`），严禁后批复活伪段。
3. **[aiAnalysis.js](../js/aiAnalysis.js) / [aiPanel.js](../js/aiPanel.js) / [aiDrillOverlay.js](../js/aiDrillOverlay.js)**：
   - `resolveBucketAttribution` 保守合并 `receipt.bucketOverview[bucket]` 与所有已拉取 `Page` 元数据：任一来源未显式 `trusted` 或数值不一致，整桶按 `unattributed` 处理；
   - `unattributed` 回退路径保留原 5 类分类环、原分类标签（`ovLabelC` 不淡出）与概览发布标记，0 展开段、0 展开标签/图例，底条按 `attributionReason` 说明「暂不能拆占比」并提供「查看列表」（直开本桶 P4 列表并附说明，零额外 `ai_items` IPC）与「返回」；
   - `saveDrillMemory` 持久化 `bucketAttribution` / `attributionStatus` / `attributionReason` / `pageMetaList`，切到其他桶再切回时结论与原因码完全一致；
   - `computePublishMarkers` 仅在 `ov.attributionStatus === 'trusted'` 时消费 `dots[].shareBytes` 与 `protectedBytes` 比例权重，否则使用均匀分布与中性保护跨度。

---

## 3. 兼容策略与 Wire 协议说明

- **旧缓存安全侧兼容**：
  - 后端持久化层（`store.rs` `Ledger` / `Draft` / `Cache`）结构与缓存键未变更，读取旧版已发布账本时由 `published.rs` 实时按当前快照重算 `attributionStatus` 与 `residualBytes`；
  - 前端收到不含 `attributionStatus`（或仅含旧版 `shareBytes` / 原始 `bytes`）的历史缓存或兼容响应时，一律按 `attributionStatus = 'unattributed'`、`attributionReason = 'missing_share'` 处理，0 伪段回退原环 + 列表说明。
- **可选序列化**：所有新增 Rust 字段均声明为 `Option<...>` 并标注 `#[serde(skip_serializing_if = "Option::is_none")]`。
- **Wire / IPC 白名单说明**：
  - `src-tauri/src/evidence/analysis/wire.rs`（模型请求体与响应解析校验白名单）**零改动**，不向模型发送任何新增字段；
  - 本棒未新增 Tauri IPC 命令，仅在既有 `ai_prepare` / `ai-analysis-event(published)` / `ai_items` 的只读响应体上增加可选投影字段，`lib.rs`、`build.rs`、`capabilities/default.json` 无需放宽或修改权限白名单。

---

## 4. 改动文件清单与关键单测覆盖

### 4.1 改动文件

| 文件 | 变更摘要 |
|---|---|
| [snapshot.rs](../src-tauri/src/scan/snapshot.rs) | `ScanSnapshot` 新增 `bucket_totals: [u64; 5]` 保存完整五桶扫描总量 `T` |
| [scan.rs](../src-tauri/src/scan.rs) | `register_with_protections` 从 `ScanCompletePayload.categories` 写入 `bucket_totals` |
| [published.rs](../src-tauri/src/evidence/analysis/published.rs) | 新增 `AttributionStatus` / `AttributionReason` / `project_attribution` / `page_from_publication`；为 `BucketOverview`、`Page`、`SuggestionView` 输出一致的可信度、原因码与 `bucketBytes`/`shareSumBytes`/`residualBytes`；移除 `build_bucket_overview` 原始大小回退 |
| [tests.rs](../src-tauri/src/evidence/analysis/tests.rs) | 扩展 `share_projection` Rust 单测（2 → 6 项），全分支覆盖可信度与分页一致契约 |
| [aiDrill.js](../js/aiDrill.js) | 新增 `ATTRIBUTION_STATUS` / `ATTRIBUTION_REASON` 及文案辅助；`computeDrillProjection` 与 `buildDrillRenderArcs` 实施 `trusted` 硬门禁，彻底清除 `attributableBytes` 与 `item.bytes` 回退 |
| [aiDrillTour.js](../js/aiDrillTour.js) | `computeItemWeight` 禁止原始 `bytes` 回退；`computeBatchProjection` 强校验桶级/项级 `trusted`，阻止后批复活 |
| [aiDrillOverlay.js](../js/aiDrillOverlay.js) | `computePublishMarkers` 仅在 `trusted` 时消费份额权重；`unattributed` 回退保留原概览标记与原环并隐藏展开图例/标题 |
| [aiAnalysis.js](../js/aiAnalysis.js) | 接入 `resolveBucketAttribution`、`openDrillList`（查看列表）、`drillMemory` 可信度持久化、`focusTourItem`/`syncDrillScale` 门禁、`ovLabelC` 保留及快照暴露 |
| [aiPanel.js](../js/aiPanel.js) | `unattributed` 底条按原因码提示并提供「查看列表」入口；桶列表页顶部展示暂不能拆占比说明 |
| [verify-ai-drill-expand.mjs](verify-ai-drill-expand.mjs) | 对齐既有 trusted 夹具至 E1 契约，并新增 `E1-1` 至 `E1-6` 专项验收（输出 [ai-drill-fixE1/measurements.json](ai-drill-fixE1/measurements.json)） |
| [verify-ai-real.mjs](verify-ai-real.mjs) / [verify-ai-review.mjs](verify-ai-review.mjs) | 模拟后端 trusted 样本补充 `shareBytes` 与 `attributionStatus: 'trusted'` 字段以匹配新契约 |
| `tauri-ui/dist/*` | `npm run prepare:frontend` 同步产物 |

### 4.2 关键单测与验测覆盖列表

- **Rust `published` 单测（`share_projection` 模块，6 项）**：
  1. `share_bytes_deducts_nearest_card_descendants_respects_path_components_and_bounds_by_bucket_total`：父子去重、跨 `Insufficient` 中层回退、`Cache` vs `Cache2` 前缀兄弟隔离、`bucketOverview` 零隐私泄露、子超父且原始和 `< T` 触发 `unattributed(invalid_share)` 且 `shareBytes`/`shareSumBytes`/`residualBytes` 省略、`protectedBytes = 0`、`dots[].shareBytes = 0`；
  2. `published_page_emits_share_bytes_and_bounds_overview_dots_to_five_per_bucket`：端到端 `ai_items` 与 `Receipt` 断言 `trusted`、`W + R = T` 及每桶点位 `≤ 5`；
  3. `attribution_handles_deep_nesting_missing_ancestor_fallback_same_name_diff_id_and_direct_file_residual`：三层嵌套（`Grand -> Mid -> Leaf`）、外层祖先不在卡回退（`Outer` 为 `Insufficient`）、同名不同路径不同 ID（`Outer\Logs` 与 `OtherBranch\Logs` 均为 `trusted`）、根直属文件 `loose.bin` 计入 `T` 且 `W + R = T` 精确到字节、每个正份额 ID 唯一入段；
  4. `attribution_rejects_duplicate_id_same_path_conflict_overflow_zero_share_missing_share_and_no_cards`：重复 ID（含跨桶波及双桶）、同路径不同 ID 大小写冲突（`SameDir` vs `samedir`）、`W > T` (`overflow`)、全零份额 (`zero_share`)、缺 `objectId`/行长度不匹配 (`missing_share`)、全 `Insufficient` 与空桶 (`no_cards`)、以及父子等大混合部分 0 份额保持 `trusted`；
  5. `empty_non_zero_bucket_with_zero_candidates_emits_no_cards_in_bucket_overview`：非零扫描桶（`Temp` 2 MiB 被策略跳过、0 候选行）在 `bucketOverview` 与 `ai_items("cache")` 一致输出 `unattributed(no_cards)` 且 `bucketBytes` 一致；
  6. `attribution_is_consistent_across_40_item_page_boundary_for_trusted_and_unattributed`：45 项跨 40 条页边界——第 1 页父项 + 第 2 页子项在有效时跨页准确扣减且 `W + R = T`；第 2 页子超父时第 1 页、第 2 页与 `Receipt` 全部统一降级 `unattributed(invalid_share)` 且 `shareBytes` 省略。
- **前端 Chrome/CDP 验测（`verify-ai-drill-expand.mjs` E1-1..E1-6）**：
  - `E1-1-pure-gate-matrix`：纯函数校验旧缓存（原始和 `< T`）、旧 B 缓存（仅 `shareBytes` 无 `attributionStatus`）、显式 `unattributed`、`zero_share`、`overflow`、`no_cards`、`trusted`（`W+R=T`）及 `computeBatchProjection` 后批绝不复活；
  - `E1-2-legacy-raw-lt-T-overview-and-list`：12 项旧缓存（24 MB < 100 MB）0 伪段、保留 5 类原环与 `ovLabelC = 1`、方向键不复活、点「查看列表」零额外 IPC 翻页返回仍 0 伪段；
  - `E1-3-cross-40-page-invalid-blocks-all`：45 项两页分页第 2 页无效阻断整桶、0 伪段；
  - `E1-4-zero-share-fallback`：`zero_share` 独立原因码、0 伪段、底条「份额全为 0，暂不能拆占比」；
  - `E1-5-bucket-switch-roundtrip-consistency`：`cache(unattributed)` → `app(trusted)` → `cache` → `app` 切桶往返命中记忆（0 额外 `ai_items`）且结论完全一致；
  - `E1-6-trusted-parent-child-overlap-W-plus-R-eq-T`：父 80 MB（份额 20 MB）+ 两子（45 MB + 15 MB），`T = 100 MB`、`W = 80 MB`、`R = 20 MB`、`W + R === T` 精确到字节，渲染段字节和 `=== T`，3 个正份额 ID 各恰落 1 段，父标签标「自身占比」。

---

## 5. 串行实跑回归结果与存量对比

全部验收命令均串行执行、退出码 `0`（Rust 零编译警告，前端零运行错误与外网请求）：

| 序号 | 命令 / 检查项 | 存量基线（棒 D / 棒 B） | 本次实跑结果 | 耗时 |
|---:|---|---|---|---:|
| 1 | `cargo test --lib` (`tauri-ui/src-tauri`) | `58 passed` | **PASS · 62 passed; 0 failed**（+4 项 E1 单测，0 warning） | `8.19 s`（测试 `1.04 s`） |
| 2 | `npm run prepare:frontend` | PASS | **PASS**（`dist/` 已同步） | `0.69 s` |
| 3 | `npm run check:js` | PASS（14 模块） | **PASS**（14 模块语法全过） | `1.78 s` |
| 4 | `node verify/verify-ai-drill-expand.mjs` | `36 checks` | **PASS · 42/42 checks**（A 9 + B 7 + C 13 + D 7 + E1 6，金样边缘误差 `0.0000 px`，锚点误差 `0.000 px`） | `34.50 s` |
| 5 | `node verify/verify-ai-real.mjs --p4` | `47 checks` | **PASS · 47/47 checks**（含 `verify-ai-review.mjs`） | `15.25 s` |
| 6 | `node verify/verify-ai-real.mjs` | `147 checks` | **PASS · 147/147 checks**（含 95% 门、巡航、排队下钻、运行气泡全绿） | `37.33 s` |
| 7 | `node verify/verify-evidence-gate.mjs` | `7 checks` | **PASS · 7/7 checks** | `9.50 s` |
| 8 | `node verify/verify-drive-switch.mjs` | `DRIVE_SWITCH_VERIFY_OK` | **PASS · `allPassed: true`**（含 30fps MP4 与 8 组切盘门禁） | `13.33 s` |

---

## 6. 范围外发现（≤ 3 条）

1. **旧研究脚本 `verify/demo-content-gap/capture.mjs:108` 仍使用无 `attributionStatus` 的旧调用探针**：该脚本属于此前只读差距研究产物，不在本棒改动范围；若后续重跑，其 `shareFallback` 探针将自然反映新的安全行为（缺 `attributionStatus` 一律返回 `unattributed`）。
2. **`verify/verify-ai-drill-expand.mjs` 中棒 D `D7` 结束后遗留未完成的切盘飞行态**：`D7` 在触发 `__dashao.switchDrive()` 后仅推进 1 帧即结束，本棒在 `E1` 入口显式推进 `1.0s` 落地并清空 `onPlan/onAsk/onItems` 钩子以防跨组干扰，未改动 `D7` 本身断言。
3. **本机 MSVC 工具链位于 `D:\Visual Studio` 与 `D:\Windows Kits\10\...\10.0.26100.0`**：默认非开发者终端下 `cargo test` 需先加载 `vcvars64.bat` 并补充 `D:\Windows Kits\10` 的 `INCLUDE`/`LIB`/`PATH` 才能编译 `vswhom-sys` 与 `ring` 依赖；属本机环境配置，未修改项目构建文件。
