# 桌面扫描、证据与 AI 入口：根因及合并修复提案

2026-12-28 · `feat/tauri-frontend` 未提交工作树。推荐启动时让前两块固定盘各跑一次带索引的 `browse`，前台只投影当前盘；容量出来先展示，证据就绪后把范围和费用写进原气泡，点一次启动。**切盘、读取证据、点击开始都不应隐式重扫。**

定位约定：`J` = `tauri-ui/js/`，`T` = `tauri-ui/src-tauri/src/`，`V` = `tauri-ui/verify/`；`B` 行号来自本地 `git show a408a05:rust-ui/src/<文件>`，不是工作树 `rust-ui`。依赖固定见 `src-tauri/Cargo.toml:22–23`、`src-tauri/frozen-engine/build.rs:40–68`（附加 MFT 进度等适配）。`D` = `J/demo/`，`G` = 仓库外 `minimax-astra-fusion/src/`。本次逐字节比对 D/G 的 `aiBubble.js`、`data.js`、`state.js` 全相同；`ui.js` 不同，下面单列其行号。末附一个可直接执行的脚本，既是复现步骤也是现状断言。未使用真实桌面事件日志；截图描述能确定的分支与仍需测量的原因分开标注。

## 1. 切盘总重扫，芯片 C 与环心 D 看起来矛盾

### 现象与根因

1. **启动只发一次。** 桌面默认进入 intro（`J/app.js:798–801`）；`831–847` 先 `triggerRealScan()`，再把扫描回执、配置和并行的盘列表放入 `Promise.all`。`570–601` 先切 `scanning/id=0`，等监听器再 `start_scan`，列表通常尚无映射，传空路径。`T/scan.rs:1015–1035` 后端优先固定盘 C、否则首盘、最后兜底 C；`J/bridge.js:84–108` 独立选择 C 或首盘。`app.js:847` 只补 idle，非第二盘调度。启动不等整盘结束才读列表；`noscan=1` 例外。
2. **切回命中的是画面。** `J/app.js:618–657` 冻结帧、废止分析、改映射，随后无条件 `beginScan` 和 `startRealScan(sw.root)`。`J/flow.js:424–434,441–474,553–587` 的 `cacheByRoot` 只缓存完成载荷；读到缓存仍是 `scanning`。`J/driveSwitch.js:76–135,473–508,821–839` 用其绘制进场扇区/泊位小环，无缓存用占位。后端另有持久化目录索引，命中也要发起新任务；手动重扫和自动切盘都走 `T/scan.rs:859` 的 `browse(..., None, false, ...)`，并不强制 MFT。两种扫描来源见 §2。
3. **全局只有一个有效句柄。** `T/lib.rs:325–327` 只挂一个 manager，`T/scan.rs:289–335,1038–1057` 内部也只有一套 `current_id/generation/cancel/snapshot/prepared/jobs`；启动下一轮会取消前一轮、置旧快照 stop、撤销票据/任务并增代，即便前一轮已完成也会撤销。`finish_task` 只清 cancel（578–582）；注册和发送再按单一 current_id 过滤（343–387、860–862、1057–1075）。`T/evidence/analysis.rs:266–285` 还撤销 review。P1 用单槽防旧证据跨盘被使用（`V/ai-redesign-p1.md:13–15`），不是引擎只能读一卷。直接连发两次 `start_scan` 会互相抢占；仅改后端也不够：`J/flow.js:492–520,547–550` 取较大 ID 当外部新扫描，`J/aiAnalysis.js:39–47` 同样只有一个增强事件。
4. **截图能由正常状态完整解释。** `J/bridge.js:93–108` 把当前卷放 `primary/DISK`，下一个可切卷放 `other/OTHER_DISK`。稳态首页 `heroMix=0`（`J/flow.js:61–66`、`D/state.js:545–547`），`D/ui.js:1949–1967` 此时绘制 OTHER_DISK，`J/stage.js:648–651,665–703` 替换为另一盘真实标题和容量。环心则由 `J/flow.js:602–648,744,895–955` 使用取消载荷的根、访问数；本盘没有上次完整结果才显示「未扫完」。飞行中 `J/driveSwitch.js:607–638,738–755,970–972` 按旧 ID 和根过滤、落地交付目标终态，芯片交叉淡入下一个目标。C 是**切换目的地**，D 是**当前盘**。无法从这一帧反推谁点了停止；它本身不是取消串盘的证据。

**离线复现**：附录 `STOP` 先完成 C#1，飞向 D#2，注入旧 C#1 取消（断言未暂存），再注入 D#2 取消，推进 15 × 0.1 秒。实得 `heroMix=0 / C: / 扫描已停止 / D: 新加卷 · 未扫完 / 已访问 634,264 项`。`RETURN` 切回 C 得 `scanning` 且 `complete.scanId=1`。`NAIVE` 将 D#8 进度直接送到 C#7 控制器，C#7 完成被丢弃：说明并行必须先拆路由。

### 推荐方案、备选与代价

| 选择 | 调度、代价与边界 |
|---|---|
| **A 推荐：同一启动批次并行两卷** | 按 `T/drives.rs:26–50,91` 的 `DRIVE_FIXED` 枚举，主盘沿用 C 优先，第二盘取芯片顺序下一可访问且卷身份不同的盘，不写死 C/D。主盘优先提交，两条 worker 都无需等另一条 Complete/Done。自动预扫最多 2 卷，在途上限 2（含补建），单盘只开一条；第三盘起首次选中才排到队首，已在跑的盘只接管显示。列表为空/失败报可重试，单卷不显示切盘。|
| **B 备选：主盘 Done 后再扫副盘** | 共用相同的盘槽，工作上限改 1；主盘失败或停止也释放队列。降低同物理盘寻道、内存峰值和回退遍历竞争；早切时副盘可能还没开始，不能承诺「同时」。适合用户开启节能模式；不能只因两个盘符就认定两块物理设备。|
| **首屏规则（两案相同）** | `J/app.js:730–735` 只喂启动主盘。沿用 `J/flow.js:1484,1773–1802,1820–1892,1944–1964,2004`：MFT 有总量才按记录数推进，弧和百分比同取 headDeg，无分母显示访问数；主盘容量完成补满且动画至少 1 秒，停止/失败走原出口。副盘既不平均百分比也不阻止 morph，状态显示在「切换到 D: · 扫描中/已就绪/已停止」；环心标「当前 D:」。|

**资源评估。** Tauri 自己的 `src-tauri/app.manifest:18`、`src-tauri/build.rs:17–18,45–48` 已为桌面主程序设置管理员令牌；两工作线程可在同进程分别开卷，无需二次提权，非 NTFS/不可读卷仍可能降级。与 WPF `asInvoker` 无关。`B/mft/volume.rs:59–113,180`、`B/mft/mod.rs:41–50,132–156,232–272` 独立流式读取和建树；`B/scan.rs:955,1011–1028,1066–1092` 的全局锁串行保护部分装载与写回，不覆盖全程，不能保证吞吐翻倍。`B/scan/batch.rs:13–17,109–111,135–136` 目录回退前台可至 6 工作者/卷，两卷共可至 12，UI 的“后台盘”仍调用普通 browse。`B/index.rs:17–23,56–70,92–113` 每份索引最多 750,000 个 totals 槽、名称计数预算 36 MiB；两份合计上限 150 万槽、72 MiB 名称预算，另加 B 树、Total、分配开销、MFT 临时树和旧/新索引重叠，**72 MiB 不是总内存上限**。每盘只共享一份 `Arc`，常驻两盘，第三盘淘汰最久未用的非活动、非在扫、未被任务引用的索引；只留标明过期的容量预览。无可淘汰项先排队。上线前比较冷热启动、同盘分区/异盘首屏时延、峰值工作集、I/O 和退回目录扫描；本次未实测这些指标。

### 改造文件清单

- `T/scan.rs`、`T/scan/snapshot.rs`：全局分配唯一 scanId，按规范根+卷身份建槽（`stamp` 取卷、文件 ID、创建时间，见 `14–40`），槽内独立 generation、stop、阶段、完整结果、快照与错误。只同卷新轮替换旧轮，线程结束、错误、stop 及迟到事件都要核对槽和 ID。尤其改 `1038–1047` 的路径失败全局 stop 与 `565–575` 的空闲也 invalidate。锁内交换句柄，重 I/O 在锁外。
- `T/lib.rs`、`T/drives.rs`、`src-tauri/build.rs:52–77`、`src-tauri/capabilities/default.json:8–15`、`J/bridge.js`：新增启动批次/选盘/读状态命令并同步授权；后台一次枚举并返回主盘、任务及当前阶段。先挂监听，回执前事件按 scanId 缓冲、合并最新进度并保留终态，必要时读回；`stop_scan(scanId)` 只作用于所见卷。手动重扫另传 refresh；同卷在扫的普通选择幂等。
- `T/evidence.rs`、`T/evidence/analysis.rs`、`T/scan.rs:390–476,500–520`：每盘保存可复核快照，但保留**一个前台 AI 任务**。显式选盘切换前台代次，撤旧票据、旧分析及选择集，释放旧视图，不把旧盘 snapshot.stop 置真。后台完成不改变当前任务。切回核对卷、保护、配置后新准备；`T/lib.rs:75–79` 更新配置全局废票，P4 `V/ai-redesign-p4.md:7` 清单不跨盘。扫描代、前台选择代、任务代分别校验。
- `J/app.js`、`J/flow.js`、`J/aiAnalysis.js`、`J/driveSwitch.js`、`J/stage.js`：先分发到盘槽，按当前选择投影（避免 `app.js:80–82` 持有过时对象）。飞行只冻结画面，不丢后台状态；以切换 seq 决定落地目标，不再用全局最大 ID 否决切回。保留 `driveSwitch.js:21–42,440–489,680–715,758–772` 的 0.72 秒交换、快速反向接续、数据变化才做 0.38 秒收尾；同一缓存版本直接落位，进行中 0.24 秒交接。后台完成更新小环，标签明确「切换到」。

### 验收断言

- [ ] 0/1/2/3 块固定盘、无 C、别名和不可读卷：不扫网络或可移动盘，不重复同卷。双盘以屏障夹具证明两条 worker 都已进入再放行其一；先后交换完成顺序，任一盘故障不影响另一盘。
- [ ] C#7 在扫、D#8 先完成不改变 C 的弧、百分比、标签或退出时刻；快照秒回首屏仍 ≥1 秒。C 就绪可分析，无需等 D。D 在扫切入接续原访问数，C→D→C 含飞行中反点不新增调度；重扫 D 只增 D 的代次。
- [ ] 停 D 不停 C；C 的迟到 ACK/取消/增强不会更新 D。C 芯片明确可切到 C，D 中心明确当前状态；换卷复用盘符时旧索引、票据和建议不可用。扩充 `V/verify-drive-switch.mjs`、`V/verify-startup-sync.mjs` 及 `T/scan.rs:1276–1363` 的单槽测试。

## 2. 容量已经显示，点击分析仍提示证据未就绪

### 现象与根因

**可以确定的是点击时未持有匹配的增强事件。** 当前工作树原文为「扫描证据尚未就绪，请稍后**再试**」（截图描述作“重试”）。唯一命中 `J/aiAnalysis.js:87–100`：非 history 且 `!evidence || evidence.scanId !== scan.scanId`，执行 `notify`、清 session 并返回，在 `api.prepare` **之前**。它不检查布尔值 `evidenceReady`。`19–24,76–84` 先清旧通知再写同一个 `#ai-notice`，3.8 秒隐藏；没等到事件每点一次重置一次，并非定时自动弹，也不叠多条。若部署包文字真的不同应先核对包与工作树版本。

| 阶段 | 快照命中 | MFT 冷扫 / 共用出口 |
|---|---|---|
| 索引来源 | `B/scan.rs:999–1046,578–624`：卷根加载、校验根和完整索引；USN 证明无变化是 Cached，有变化可 Incremental，游标缺失/验证失败且足够新、允许快速复用才是 Snapshot。`654–667,769–810` 仍列根、复用子树总量和 skipped，少量 visited 可伴随大量跳过。 | 缓存不可用且有子目录才尝试 `B/scan.rs:721–761` 的 MFT；约每 80 ms 报 Stats/Progress，成功用记录数及完整索引；失败或超限回退目录遍历。`T/scan.rs:905–922` 取真实 MFT 分母。|
| 容量完成 | **快照也会发 Indexed**：`B/scan.rs:851–878` 的非增量 cached 分支直接 clone `Arc`。 | MFT 取 mft_index，完整遍历取 fresh；共同顺序为 Stats → 可选 Indexed → CapacityReady → Progress。`B/scan.rs:1051–1054` 转发 Indexed；`T/scan.rs:859–877,923–933` 暂存 `state.indexed`，CapacityReady 只置标志，随后 Progress 触发一次 `scan-complete`；少此路径则 Done 兜底先发。|
| 增强完成 | 不重新持久化命中的 Snapshot，但仍有本地洞察、身份、建议、增长历史及旧标签等工作。 | `B/scan.rs:909–949,1066–1108`，新测得的索引还会 persist。之后 **引擎内部** Done → `T/scan.rs:956–966,343–387` 检查当前号、取消、根身份、保护数据，登记快照或错误，再发 `scan-enhanced{scanId,root,generation,evidenceReady,diagnostics}`；没有另一个 JS `scan-done`。`T/scan.rs:1327–1348` 已有先容量、后就绪的测试断言。|

环面五类、访问数、耗时来自 `T/scan.rs:759–782` 和 `J/flow.js:1206–1237` 的容量帧；0.01 秒不是 Done 时延，29 不是索引目录数。`skipped>0` 可令 `incomplete=true`，不会单独令 ready=false。`T/scan/snapshot.rs:97–109`、`src-tauri/frozen-engine/src/bridge.rs:17–18` 要求未停、未截断、完整同根索引；候选另行排除不完整/保护对象。图中 3,470 不能证明截断，也不能保证都是访问权限错误。

**三种失败不可混用：**

- 容量先到、增强晚到/丢失/错轮/被清：`J/app.js:525–548,580,636,730` 先装监听，Complete 可被动画暂存，Enhanced 直接交 `analysis.enhanced`；`J/bridge.js:345–355` 解包，`J/aiAnalysis.js:27–48` 仅保留一个按 ID 取大的事件，不按根或代次缓存。配置改变走 `keepScan=true`；切盘、重扫、部分失效会清空。没有状态回读。晚到只造成窗口，**不能单独解释持续失败**。若 ACK/事件无误、Done 如期登记，正常快照可用。
- 已收到同轮 `false`：阻止自动 history，但手点仍发 `ai_prepare`。有快照而无完整索引时 `T/evidence.rs:42–46,195–199,216–237,247–266` 给 `needsIndex=true`、0 候选、无票；`J/aiPanel.js:55–62,244–246` 显示「需要完整扫描 / 扫描索引不完整」。根身份/保护读取失败时没有快照，`T/scan.rs:353–363,397–410` 返回具体错误；无登记的另一个命令错误是「扫描证据尚未就绪或已取消」。这些都与本 toast 不同。`V/ai-redesign-p1.md:15` 的缺索引未补建是独立缺口，非截图提示直接来源。
- 容量后被中止：`T/scan.rs:565–575,962–983` 及 `B/scan.rs:923–925,948–950,1070–1073` 允许取消导致不再登记或发送增强；`J/flow.js:547–550` 对同号后续 cancelled/error 拒绝改写 complete，飞行中 `J/driveSwitch.js:630–637` 也只存首终态。这条路径可产生持久错觉。另有 `T/scan.rs:1057–1070` 忽略 emit 返回错误。**没有该次事件轨迹，不能确定是何种中断、丢送还是失效，不把其中任一猜测写成桌面实因。**

**代次核对**：Complete 载荷 `T/scan.rs:759–782` 无 generation；Enhanced 使用登记时的扫描代（`226–237,352,364–369,809–819`），preview.scope 复制同一代（`T/evidence.rs:210–215`）。`J/aiAnalysis.js:100–103` 目前只核 scanId。`T/evidence/analysis.rs:266–278,313–320` 另生成 job.generation，`J/aiAnalysis.js:136–150,181–203` 用 `ai_snapshot(jobId)` 对齐任务流，不能拿它补扫描状态或要求两种 generation 数字相等。

**离线复现和修复目标**：附录传入 C#7、Snapshot、10 ms、visited 29、skipped 3470，已配置；每组 `onComplete → [enhanced] → sync → start`，再点一次。`confirm` 是控制器阶段名，false 时实际渲染的是阻断卡。现状由真实控制器运行，后列是待实现的验收契约。

| 输入 | 本次实跑 | 修复目标 |
|---|---|---|
| lost / wrongId #6 / invalidated | 两次均 idle + 相同提示，0 prepare | 等待态，查本轮后端；恢复匹配 ready 后可点，绝不用旧票 |
| late：第一次后才到 true | 第一次提示，第二次 confirm；history + new 共 2 prepare | 到达前原气泡显示整理中，到达后 1 次预取，单击启动 |
| 同轮 false + needsIndex | 1 prepare、无票，进阻断卡 | 解释索引问题，受控补建，0 模型请求 |
| 同轮 true + 232 个候选 | 2 prepare、confirm，尚未 start | 一份预览，一次明确点击才有 1 start |
| CUT：Complete 后取消 | UI 仍 complete | 容量保留，分析态明确已取消，不永久等待 |

现机再次出现时可在同一窗口只读 `window.__dashao.getScanEvents()`（`J/app.js:538–557,1231,1292`），只摘 `event/scanId/盘符/sourceKind/generation/indexedDirs/truncated/evidenceReady` 及 `diagnostics.{elapsedMs,insightsElapsedMs,reused,cacheError}`，不导出 children、路径或票据。对齐点击时刻与切盘 seq：若 Enhanced 在后，量间隔；若有同号事件却仍提示，查前端接收/清空顺序；若无，需补端侧 `capacity → done → register/拒绝原因 → emit 成败 → finish` 的脱敏记录以及本地状态回读才能区分。`V/verify-ai-real.mjs:114–116` 紧邻发 true，未覆盖上述窗口。

### 推荐方案、备选与代价

1. **优先复用 §1 的两条正常 browse**。缓存盘不额外扫第二遍。每槽区分 `capacity` 和 `evidence: pending / ready / missingIndex / truncated / invalidRoot / protectionError / cancelled / failed`，带 scanId、扫描代、单调 revision、原因及轻量诊断；只在同轮 Done 登记后 ready。先存再通知，worker 所有出口（含取消、出错、无 Done、异常）落明确状态。容量显示、可分析、可签票三道条件独立。
2. **恢复事件缺口**：新增只读 `scan_status(scanId)`，只给上述状态；进入已完成盘或落地后缺增强时合并读一次，pending 保持事件订阅，超过例如 2 秒再对账一次并给「检查进度」手动回读，不循环轮询或每帧 invoke。迟到旧 revision 不回退。仍在整理写「空间统计完成 · 正在整理分析所需的目录」，有可靠分母才显示进度，未就绪禁用开始，绝不排队自动联网。已就绪转 §3 一次本地准备；取消、换卷、白名单失败各给对应原因与重试入口。
3. **真缺索引才修复**：推荐给「补建目录索引」一次明确的本机动作，符合 `V/ai-redesign-p0-contract.md:29` 的缺失后授权边界。用户触发后由同一调度器后台 `browse(root, cancel, None, true, ...)`，按同卷新一代完整走适配器，旧容量只作带时间的预览；`B/scan.rs:1011–1046,592–624` 会禁用仅凭新鲜度的退路，仍可能经 USN 命中或增量，不保证强制 MFT。重收 direct、local、skipped、保护及身份并原子登记；不要把新 Index 塞到旧快照。成本可能等同冷扫，显示「正在补建 · 已访问 N 项」或真实 MFT 比例，可停止；首次失败或预算截断停止重试，显示「目录索引超出上限，仍可查看空间统计，本次无法分析」或实际读卷错误，绝不以空结果发布或回退到 `T/ai_analysis.rs:42–70,116` 的汇总分析。
4. **备选**：`B/scan.rs:311–351` 的 `recognition_index(root,None,cancel)` 走较轻的 background 模式，但会重读快照、允许新鲜度回退，传任意 Some 会直接返回；没有进度回调，也不返回前台 direct、本地事实或完整缺口。只能在另做一致性核对和补齐事实后用，且无票时不能指望 `ai_start` 来补。每次启动都先快照再全量扫成本翻倍且有换代风险；不推荐。自动补建若取代手动触发，需同步更新 P0 授权边界、每卷每轮最多一次且复用队列。

### 改造文件清单

`T/scan.rs`、`T/scan/snapshot.rs` 补持久到本轮结束的阶段与原因、受控 refresh、注册与发送诊断；`T/lib.rs`、`src-tauri/build.rs`、`src-tauri/capabilities/default.json` 加只读查询及补建入口；`T/evidence.rs` 区分未就绪、无索引、截断和真实空集。`J/bridge.js` 统一字段归一化，`J/app.js`/`J/driveSwitch.js` 先入槽再展示，`J/flow.js`/`J/aiAnalysis.js`/`J/aiPanel.js` 使用同一状态，移除依赖单次事件的 toast 门槛。

### 验收断言

- [ ] `V/verify-ai-real.mjs` 覆盖上表，并追加 Enhanced 先于动画交付、不同根同序号、旧回读晚于新事件、取消/错误在 Complete 后、回读失败再试。每种均无重复弹窗、无提前联网；无通知但后端 ready 可以恢复。
- [ ] 夹具分别重放 Snapshot 和 MFT 的 `Indexed → CapacityReady → Progress → Done`，Complete 时不可签，Done 后同轮同代才签。skipped 非零且完整索引允许筛选，缺索引/截断/身份错误/空集合各有不同退出；两卷互不废票。
- [ ] 补建只占一个扫描名额，不因点击分析、切盘、失败而重入；旧进度无法覆盖新轮，补建成功仍等明确点击开始。真实时间和内存需另做获授权实机验收。

## 3. 点「开始 AI 分析」后又要确认

### 现象与根因：D/G 的原版确有第二次点击

D/G 是**同一画布气泡更换规格**：先 ready 一钮，再 confirming 两钮，绝非原地加一句后仍用同一钮；也不是两个叠着的弹窗。桌面把第二步做成独立 DOM 面板并挪动环。按用户明确要求，**首次分析删掉第二次点击**，其余按原版节奏。不能把这个决定描述为逐帧照搬原版。

时间均为相对 `t0` 的秒（D/G `state.js:477–478`），动作时刻与气泡切换有几十毫秒错开。下表 `data/state/aiBubble` 均为 D/G 同名 `.js` 的相同行号。

| 原版时间 / 操作 | 实际内容与触发证据 | 改后用户看到什么 → 系统做什么 |
|---|---|---|
| 尚未配置，6.70 提醒，8.00 点「去配置」 | `data:170–184`、`aiBubble:70–81,469–471`、`state:322–326,485,578–584`：「我还没配模型，点我配置 / 配好我就能帮你看整盘」，拨片变设置条，演示选服务商、模型、输入密钥、测试。 | 仍展示「去配置 AI」及原快捷栏/设置；保存与主动测试独立，预取不发模型请求。 |
| 12.15 保存 | `data:185–188`、`state:327,485,564–567,578–579,1446–1448`：逻辑先 ready，设置条至 12.32 淡出，拨片至 12.85 飞回；期间无就绪按钮。 | 等本机保存成功再收回；失败留在原处并显示错误。已配置直接走扫描完成入口，无需重复配置。 |
| 12.85 就绪，13.60 点开始 | `data:188–189`、`state:328,594`、`aiBubble:83–90,473–475`：88 高，「配好啦，点我就开始」+ 唯一 `start`「开始 AI 分析」。 | 同一停靠气泡展示范围、模型、费用；同一轮只预取一次。缺证据显示整理进度，可用后才亮明确的开始按钮；点它直接消费票据。 |
| 13.65 至 15.01，原版 14.95 再点 | `data:190–193`、`state:329,566–568,589`、`aiBubble:92–110,238–239,476–478,570–579,632,645`：158 高，询问整盘、锁定 C/762 GB/5 类、脱敏/零勾选/仅建议、确认前不建索引也不请求，下有 `cancelConfirm`「取消」和 `confirmOk`「确认分析整个磁盘」。 | **删除整个首次 confirming 窗口**，不出现「核对范围 · 232 个目录」卡。点击前可收起，点击后原地改「启动中…」，收到 jobId 转运行，不人为等 1.35 秒。 |
| 15.00 拨片起跑，15.01 起运行气泡 | `data:193–197`、`state:44–48,163–193,790–809`、`aiBubble:35–42,112–125,480–482,581–586`：右上固定 `(900,176)`，两行批次名及已识别量/%；无气泡按钮，底部暂停（D `ui.js:1208`，G `ui.js:761`）。 | 以真实事件代替五批脚本；右上仅进度、底部固定暂停，拨片与环心共用百分比。未知总量只说阶段；按 Q3 发布前最高 95%。 |
| 17.65 暂停，19.20 继续 | `data:197–199`、`state:331–332`、`aiBubble:127–141,483–488`：「已暂停 · …不会发布建议 / 我先停在这，你说了算」，静态气泡回拨片旁，有继续/取消；脚本选继续。 | 停派即冻结，在途收齐前显示正在暂停，暂停后在停靠气泡继续或取消。取消沿用丢弃草稿确认，迟答不可发布；不承诺已发请求可撤回。 |
| 20.35 失败、21.05 不完整，22.20 重试 | `data:201–206`、`state:333,569–571`、`aiBubble:143–172,489–494`：失败项重试、未开始项继续（示例禁用）、重新识别；22.25 起 retrying。 | 按真实缺口启用对应按钮，不完整不展示建议；主动重新识别保留跳过缓存和可能重新计费的独立确认。 |
| 23.00 done，23.25 published，24.20 点扇区 | `data:207–210`、`state:571–572,590,840`、`aiBubble:174–184,221–230,495–500`：「正在把建议递给你…」再给分级摘要、「默认 0 项勾选，点扇区听我细说」。 | 真实保存成功才给 100% 和分级摘要；不照抄样例数字。点扇区下钻，P4 追问与手动清单延续。 |

**复现**：附录直接调用 `D/state.computeState`（替代文本测宽，不比较像素）。实得 12.20 无气泡，13.25/13.61 `ready[start]`，14.40 `confirming[cancelConfirm,confirmOk]`，15.02 `running[]+aiPause`，17.80 `paused[resume,cancel]`，19.40 恢复，21.60 incomplete，22.50 retrying，23.10 done，23.75 published。`state.js:322–333` 的脚本点击计划独立证明两次点击。演示没有走取消分支；交互壳 `J/flow.js:2262–2264,2282–2283` 让取消确认/暂停取消回 ready。

**桌面现链**：`J/flow.js:1206–1249,2569–2587,2258–2260` 的完成气泡由 modelBadge 决定「去配置/开始」；快捷保存后另有 `2156–2167,2235–2252` 的 ready 气泡。`J/app.js:66–67` 注入 onAnalyze，所以真实按钮跳过 demo 的 playSegment；`J/aiAnalysis.js:76–121` 先 home → prepare(new) → `loading` → `confirm`。`J/aiPanel.js:55–78,242–246` 在 DOM 渲染目录数、模型、分类、字段、排除、费用和「取消/确认分析」，`J/aiAnalysis.js:375–401` 隐去画布气泡、收窄圆环区。第二次点 `launch` 才经 `329–338,124–146`、`J/bridge.js:477–482` 发 `ai_start(ticket,new)`；进度 `J/aiPanel.js:101–116` 当前暂停后继续仍在底条，运行时也有取消链接，和原版的位置不同。依据是 `V/ai-redesign-proposal.md:35,90–95,145`、`V/ai-redesign-p0-contract.md:8–10,103–104`、`V/ai-redesign-p3.md:5–7` 的范围确认设计。故按新要求删的是首次付费前的**第二个交互步骤**，不是删除后端范围核对。

### 推荐方案、备选与代价

**推荐复用 history 的本地预取。** 当前 `J/aiAnalysis.js:42–47,87–117` 在增强、配置、完成齐备时调用 `prepare('history')`，实际上已取得 preview、票据及历史；接着点开始又 prepare 一次。`T/scan.rs:397–430` 每次开始预览都会清上张票并推进 revision。改成前台落定后按 `(卷身份,scanId,scanGeneration,选择代,配置版本,mode)` 合并一个在途请求，先显示准备状态；读 `T/evidence.rs:210–267` 原有返回，展示和启动使用**同一张票、同一份范围**。旧请求晚到直接丢弃，配置保存和事件重复通知合并。后台盘只保快照，不抢前台预览。断点/历史仍显示「查看断点/查看分析」（`J/aiAnalysis.js:83,111–116,378–381`），不自动开启新一轮。

- **同一气泡的文案**：快捷配置保留「配好啦，点我就开始」，常规完成保留「扫完啦 · 磁盘快照 · 用了 0.01 秒」及访问/跳过数。把原模型小字 `J/flow.js:228–244,1240–1246` 扩成可换行的「C: · 232 个目录 · 服务商 / 模型」「仅发送过滤后的目录名、子目录名及特征统计 · 可能分多次请求并计费」「只给建议，不自动勾选」。所有值取当前 preview；有缺口显示跳过/排除数。「范围详情」原位展开五桶、完整 evidenceTypes、排除与目标服务信息，不要求再点详情才能开始。不要写“确认前不建索引”。动态测宽高、避让扇区、长模型与小窗换行。首页保留独立重新扫描，配置就绪仅一个主按钮。
- **授权与取消**：保存成功前禁启动；`J/flow.js:2235–2252` 目前先设 saved、异步结果未判，改为检查 `J/aiConfigStore.js:183–215` 返回。展示预览、收起或 Esc、离开、保存均 0 分析请求；收起后拨片可重开。不再让 `J/flow.js:1642–1671,2543–2546,2609–2617,2647–2667` 的气泡空白区或泛化拨片点击静默变成付费动作：仅明确「开始 AI 分析」按钮及其键盘激活授权。禁止禁用时误落到重新扫描。暂停后取消仍按 `J/aiPanel.js:237–241` 丢稿；断点续跑、重新识别和清除断点各自保持原意，不借一键启动自动付费。
- **可靠启动**：仅 `mode=new` 移除 `launch` 必须先有 confirm view 的前置条件。按下后立即置 launching 并单次调用；`T/scan.rs:445–476` 的 300 秒过期、同快照、单活和一次性消费，以及 `T/evidence/analysis.rs:313–334,414–432` 的配置与模式保护保留。票过期/换盘/配置变化先取消旧意图并更新就绪气泡；不得在后台换票后自动发送。无票、真空集、缺索引明确分支。保留 `J/aiAnalysis.js:136–150,154–203` 启动后取 `ai_snapshot`、序号去重、发布回执与 100% 闪现。执行与取消按 `V/ai-redesign-q3-addendum.md:36–38`，不提前释放草稿。
- **备选**：点击才做 prepare 并立刻 start 可省闲置计算，但无法事前看到实际范围、排除与费用对应的版本；再让用户确认又回到原问题。若准备很慢，可以先画原气泡并异步填内容，准备完再启用按钮，仍只需一次明确点击。

### 改造文件清单

`J/app.js`、`J/flow.js`、`J/hover.js` 统一完成/ready 两个入口与命中；`J/aiConfigStore.js` 提供可靠配置版本；`J/aiAnalysis.js` 管理单次预取、授权、失效和启动；`J/aiPanel.js`、`style.css` 调整静止气泡和暂停控件，保留特殊模式；`J/bridge.js` 继续传不透明票据。`T/evidence.rs` 调整 `billingNotice` 的“确认后”措辞，必要时提供票据有效期；服务端票据校验与 Q3 屏障不放松。同步更新 `V/ai-redesign-proposal.md` §3.4、P0、P3 及 `V/verify-ai-real.mjs:162–176,230–254`、`V/verify-ai-review.mjs:44` 仍要求二次 launch 的断言。保留 D/G 参考源码。

### 验收断言

- [ ] 未配置→去配置→保存失败留原处；成功收回至停靠才出 ready。已配置直接显示完成气泡。两入口在票据就绪前按钮不可点，缺口能读，详情可选，关闭/切走/普通拨片不发模型请求。
- [ ] 正常同轮一份 prepare，点击一次仅一笔 `ai_start(new)`，无 `confirm`、无第二卡、无环先挤开再回弹；快速连点、过期、无票、后台另一盘完成、配置改动及迟到回包不会误启动。特殊模式独立验证计费与续跑。
- [ ] 右上运行气泡无追随按钮，暂停在底部；暂停后就地继续/取消，失败不发布，取消不迟发，成功后摘要可下钻，清单初始为空。小窗、100%/150% 缩放及长模型状态均不遮开始、切盘和底部暂停。

## 三问题合并实施顺序

1. **契约与观测**：先在单卷跑通扫描阶段、生成号、终态原因、轻量查询与事件对账。把附录的迟到、丢失、取消、false、乱序做成固定夹具，记录完成至增强的时间差。此时不开放双扫。
2. **独立盘槽和前台选择**：拆全局 stop、注册、worker 清理和事件路由，保存两份可复核证据，仍限制一个 AI 任务。先过换盘、失效和旧消息测试，再打开双 worker，接主盘 splash、泊位与动画。不能先 `Promise.all(start_scan, start_scan)`。
3. **统一证据准备**：在同一调度器接真正缺索引的受控补建、无事件恢复、可分析条件、本地预取和票据失效。先确认快照正常命中 0 额外扫描、0 模型请求，再让按钮消费预取结果。
4. **入口与回归**：合并首次确认，调整披露、命中、暂停与发布交互；同步 P0/P3 和脚本。回归启动、切盘、P2 发布、P4 清单，最后单独做授权实盘性能测量。以上均为后续实施边界，本次只交付分析。

## 需用户拍板的问题

| 取舍 | 推荐默认值 |
|---|---|
| 两块盘一起扫，启动时可能更占内存、硬盘也更忙，是否优先满足同时扫描？ | **是。** 主盘和下一块固定盘同时开始，最多两块。更多盘按需；资源紧张可选顺序模式。 |
| 空间数字已出来、AI 还要等时，是否继续让用户浏览？ | **是。** 气泡内写「正在整理分析所需的目录」，就绪自动亮按钮。只有真缺索引时提供本地补建，不自动再扫一轮。 |
| 一键开始前，哪些说明应直接看见？ | **盘符、目录数、服务商与模型、发送内容、可能多次计费、零自动勾选**直接放原气泡，分类细节折叠。首次不再二次确认，重新识别的额外费用仍单独说明。 |

## 附：离线复现（脚本内嵌在本文件，零额外文件）

在 `tauri-ui/` 的 PowerShell 用 Node 24 运行下面一行。只取本文标记的 JS 块送入 Node；不启动 WebView、扫描、构建或模型请求。不读用户配置。前半段使用工作树实际 JS，DOM、计时外设和 Tauri 返回值是替身；末段 AFTER 是提议契约的可执行例子，**不代表修改后产品已通过**。

```powershell
node -e "const s=require('fs').readFileSync('verify/ai-issues-fix-proposal.md','utf8');process.stdout.write(s.split('/* BEGIN-OFFLINE */')[2].split('/* END-OFFLINE */')[0])" | node --input-type=module
```

```js
/* BEGIN-OFFLINE */
import assert from 'node:assert/strict';
import {buildLayout} from './js/demo/layout.js';
import {computeState} from './js/demo/state.js';
import {createRealScanController,REAL_BUCKETS,ANCHORS} from './js/flow.js';
import {applyRealDrives} from './js/bridge.js';
import {createDriveSwitchController} from './js/driveSwitch.js';
import {createAiAnalysis} from './js/aiAnalysis.js';
const L=buildLayout({measureText:s=>({width:s.length*9}),save(){},restore(){}},1280,800);
const frame=t=>computeState(t,0,L,{showCursor:false});
for(const t of [8.95,12.2,13.25,13.61,14.4,15.02,17.8,19.4,21.6,22.5,23.1,23.75]){
  const f=frame(t); console.log('D',t,f.aiBubble?.kind,f.aiBubble?.buttons.map(b=>b.key),f.fixedAction?.kind);
}
assert.deepEqual(frame(14.4).aiBubble.buttons.map(b=>b.key),['cancelConfirm','confirmOk']);
const drives=['C','D'].map((key,i)=>({key,letter:key+':',label:i?'新加卷':'OS',root:key+':\\'}));
const [C,D]=drives.map(d=>d.root), B={rawDrives:drives,mapping:applyRealDrives(drives,0)};
const payload=(scanId,root)=>({scanId,root,visited:29,skipped:3470,incomplete:true,sourceKind:'Snapshot',source:'磁盘快照',elapsedMs:10,totalBytes:458058249830,categories:REAL_BUCKETS.map((b,i)=>({...b,bytes:Math.round([400,20,4,2,0.6][i]*2**30)}))});
const R=createRealScanController(), W=createDriveSwitchController({realScan:R});
R.beginScan({scanId:1,root:C}); R.onComplete(payload(1,C));
const move=()=>{const a=W.beginSwitch({drives,currentActiveIndex:B.mapping.activeIndex,bridgeState:B});B.mapping=applyRealDrives(drives,a.toIndex);R.beginScan({root:a.root});return a};
const land=()=>{for(let i=0;i<15;i++)W.update(.1)};
const a=move(); W.onScanStartResult(a.seq,{ok:true,ack:{scanId:2,root:D}},D);
W.interceptScanEvent('cancelled',{scanId:1,root:C,visited:1},null,B);
assert.equal(W.hasStagedTerminal(),false);
W.interceptScanEvent('cancelled',{scanId:2,root:D,visited:634264},null,B);land();
const S=frame(ANCHORS.home);R.applyOverrides(S,L,{bridgeState:B,flowStage:'home'});W.applyOverrides(S,L,{bridgeState:B});
console.log('STOP',S.heroMix,B.mapping.other.letter,S.center[0]);
assert.equal(S.heroMix,0);assert.equal(B.mapping.other.root,C);assert.match(S.center[0].C,/D:/);assert.equal(R.state.visited,634264);
move();console.log('RETURN',R.state.status,R.state.complete.scanId);assert.equal(R.state.status,'scanning');
// Without routing per drive the larger id takes the foreground; both the live and terminal state change.
const one=createRealScanController();one.beginScan({scanId:7,root:C});
one.onProgress({scanId:8,root:D,visited:800});one.onComplete(payload(7,C));
console.log('NAIVE',one.state.root,one.state.scanId,one.state.status);assert.equal(one.state.root,D);
// The capacity terminal masks a later cancellation in the UI, but no Enhanced will follow a stopped worker.
const cut=createRealScanController();cut.beginScan({scanId:7,root:C});cut.onComplete(payload(7,C));
cut.onCancelled({scanId:7,root:C,visited:29});console.log('CUT',cut.state.status);assert.equal(cut.state.status,'complete');
const el=()=>({parentNode:{append(){}},classList:{toggle(){}},dataset:{},hidden:true,append(){},replaceChildren(){},setAttribute(){},addEventListener(){},querySelector(){return null},querySelectorAll(){return []},contains(){return false}});
const panel=el(),notice=el(),bar=el();globalThis.document={getElementById:id=>({'ai-result':panel,'ai-notice':notice,'ai-control':bar}[id]),createElement:el};
const calls=[];let ready=true;
const preview=()=>({configured:true,model:'offline',provider:'mock',scope:{scanId:7,generation:4,total:ready?232:0,byBucket:{}},evidenceTypes:[],exclusions:{},scanGaps:{needsIndex:!ready},ticket:ready?'local':null,evidenceReady:ready});
globalThis.window={addEventListener(){},__TAURI__:{core:{invoke:async cmd=>{calls.push(cmd);assert.equal(cmd,'ai_prepare');return preview()}}}};
const settle=()=>new Promise(r=>setImmediate(r));
for(const kind of ['lost','late','false','true','wrongId','invalidated']){
  calls.length=0;notice.textContent='';ready=kind!=='false';
  const r=createRealScanController();r.beginScan({scanId:7,root:C});r.onComplete(payload(7,C));
  const ctrl=createAiAnalysis({configStore:{getModelBadge:()=> 'offline'},scan:r.state,flow:{state:{stage:'home'},closeWarnDetail(){},enterHomeInteractive(){}},isSwitching:()=>false,renderNow(){},openSettings(){}});
  const send=()=>ctrl.enhanced({root:C,scanId:kind==='wrongId'?6:7,generation:4,evidenceReady:ready});
  if(!['lost','late'].includes(kind))send();
  if(kind==='invalidated')ctrl.invalidate();
  ctrl.sync(false);await settle();
  for(let i=0;i<2;i++){
    if(i&&kind==='late'){send();ctrl.sync(false);await settle()}
    ctrl.start();await settle();console.log(kind,i+1,ctrl.snapshot().phase,notice.textContent,calls.join(','));
    const missing=['lost','wrongId','invalidated'].includes(kind)||(!i&&kind==='late');
    if(missing){assert.match(notice.textContent,/扫描证据尚未就绪/);assert.equal(calls.length,0)}
    else {assert.equal(ctrl.snapshot().phase,'confirm');assert.equal(calls.length,ready?2:1);assert.equal(notice.textContent,'')}
  }
}
// AFTER: reference contract, not the application. A lost event can be recovered by a local read.
const model=()=>{let state='pending',ticket=null,requests=0;
  return {read(p){if(p?.scope.scanId!==7||p.scope.generation!==4)return;
    ticket=p.evidenceReady?p.ticket:null;state=ticket?'ready':p.scanGaps.needsIndex?'needsIndex':'empty'},
    click(){if(ticket){ticket=null;requests++;state='running'}return [state,requests]}}};
const m=model();assert.deepEqual(m.click(),['pending',0]);ready=false;m.read(preview());assert.deepEqual(m.click(),['needsIndex',0]);
ready=true;m.read(preview());assert.deepEqual(m.click(),['running',1]);assert.deepEqual(m.click(),['running',1]);console.log('AFTER contract OK');
/* END-OFFLINE */
```
