# 启动 Logo 动画「不协调感」根因定位与修复方案骨架｜142ca1c · 2026-12-29

**结论先行：新版 EXE（`142ca1c`）启动 Logo 的「不协调感」并非单一帧掉帧，而是由 5 组可量测的时序/运动学/几何断点叠加所致。** 最先被用户肉眼感知的两组根因存在于**每一次常规启动**中：① 扫圈段在不同速度档位上存在**角速度断层**（快照秒回叠乘双重缓动冲到 `656.55°/s` 后尾停 `200ms`；MFT 首包因 `36.053°` 盲区阶跃突冲 `314°/s`→急刹 `0°/s` 并伴随周期锯齿；`ready` 末段 8 帧暴力急拉至 `355–384°/s`）；② 变形进首页（`morph`）被改为平缓 `inOutSine` 导致半径比 Demo 金标落后 **`-55.05px`**（环心 `0.6 GB` 压出白盘边）、`open=0` 单帧堵死 135° 细缝、末尾僵直 `100ms` 后由 `home` 首帧单帧硬弹 **`20,009 px`** 气泡与标题栏。其余三组集中在字幕倒退、透明窗泄露、以及证据失败路径的 `-998°/s` 拨片倒转与 `-336°` 硬重置。

本次**只分析、不改产品代码、不改 Demo 金标与既有验证脚本**。全量 60fps 逐帧数据、断点表与 12 组截图已落盘：

- [角速度曲线与阶段占比总览图](startup-coordination/10-velocity-curves-overview.png) · [全量 60fps 逐帧数据 JSON](startup-coordination/measurements.json) · [离线复现与量测脚本](measure-startup-coordination.mjs)
- 分场景关键帧截图：[S1a 快照秒回](startup-coordination/01-snapshot-instant-strip.png) · [S1b 快照+证据延迟](startup-coordination/11a-s1b-snapshot-evidence-delay.png) · [S2a MFT 4s](startup-coordination/02-mft-4s-breakpoints-strip.png) · [S2b MFT 延迟首包冻结](startup-coordination/11b-s2b-mft-delayed-pop-freeze.png) · [S3 无总量目录扫描](startup-coordination/03-indeterminate-stall-and-flash.png) · [S4 证据延迟字幕倒退](startup-coordination/04-evidence-delay-caption-revert.png) · [S5a 自动补扫硬重置](startup-coordination/05-autorebuild-hard-reset.png) · [S5b partial morph 拨片倒转](startup-coordination/06-partial-morph-backwards-blade.png) · [Morph 细缝/AA缝/环心溢字对照](startup-coordination/07-morph-handoff-slit-and-compare.png) · [Morph→Home 气泡硬弹](startup-coordination/08-morph-to-home-pop.png) · [720×450 警告泄露与6px跳变](startup-coordination/09-smallwin-warn-leak-and-shift.png)

---

## 1. 结论总表（按用户可感知程度排序）

| 排序 | 编号 | 可感知现象 | 核心实测数字（60fps / 1:1 画布） | 根因文件:行号 | 证据截图 |
| --- | --- | --- | --- | --- | --- |
| **1（极高·必现）** | **P1-A** | 快照秒回先停顿、再「甩鞭」过快扫圈、最后僵直发呆进 morph | 峰值角速度 **`656.55°/s`**（Demo 金标 `264.69°/s` 的 **2.48×**），首帧加速度 `+8,047°/s²`；`0.95–1.15s`（**`200ms`/12 帧**）已达 `99.6%` 却僵停（`ω: 15→3→0°/s`） | `tauri-ui/js/flow.js:2853-2871`, `2490-2518`, `3455-3461` | [01](startup-coordination/01-snapshot-instant-strip.png) · [10](startup-coordination/10-velocity-curves-overview.png) |
| **2（极高·必现）** | **P2-A** | Morph 展开比 Demo 僵硬滞后、环心字压出白盘、末帧停顿后气泡/标题栏突兀硬弹 | `morph+0.40s` 时 `rOut=140.59px`（比 Demo `195.64px` 落后 **`-55.05px`**），`discR=46.6px`（需 `59.4px` 容纳 `0.6 GB` 三行字）；`1.00–1.10s` 环体僵直 **`100ms`**；`home` 首帧单帧突变 **`20,009 px`（1.95%）** | `tauri-ui/js/flow.js:35-44`, `1401-1403`, `2112-2150`, `2295-2312`, `2452`; `tauri-ui/style.css:41` | [07](startup-coordination/07-morph-handoff-slit-and-compare.png) · [08](startup-coordination/08-morph-to-home-pop.png) |
| **3（高·必现）** | **P1-B** | MFT 扫描起步猛冲一下就急刹、过程一顿一顿；冷启晚出首包时单帧弹 `%` 并卡住半秒 | 首包盲区突冲 **`314.3°/s`**→`0.40s` 急刹 **`0.02°/s`**；100ms 步进产生 **36 次 `59.5↔80.0°/s` 锯齿**；`S2b` 首包晚到时单帧 `190.9→0.0°/s`、`badgeAlpha: 0→0.999` 弹出 **`7%`**（与下方 `3,000/100,000` 矛盾）并冻结 **`0.50s`（30 帧）** | `tauri-ui/js/flow.js:2461-2465`, `2762-2765`, `3413-3428` | [02](startup-coordination/02-mft-4s-breakpoints-strip.png) · [11b](startup-coordination/11b-s2b-mft-delayed-pop-freeze.png) |
| **4（高·高频）** | **P1-C** | 证据 `ready` 后最后 5–10% 仅 8 帧猛抽一下进 morph；无总量目录扫描停死在 89% 且最后 8 帧突然闪出 `%` | `ready` 补满被压缩到 **`0.133s`（8 帧）**：`S3` `5.6→384.1→0°/s`（`Δω=+228.9/-147.6°/s`），`S2a` `79.7→355.3→0°/s`；无总量 `t=3.9s` 降至 **`5.6°/s`**（已非匀速绕圈），最后 8 帧突闪 `92%→100%` 徽章随即淡出 | `tauri-ui/js/flow.js:2522-2534`（死代码）, `2773-2776`, `2883-2887`, `3436-3440` | [03](startup-coordination/03-indeterminate-stall-and-flash.png) · [11a](startup-coordination/11a-s1b-snapshot-evidence-delay.png) |
| **5（高·常见）** | **P3-A** | 证据整理完一瞬间，下方字幕**倒退回「正在扫描」**并一直带进 morph 淡出；快照全程冻结已访问数 | `S4` 在 `5.03s` 显示「正在整理扫描证据」，`5.07s`（ready 后 1 帧）立刻跳回「正在扫描 C: · MFT 索引 / 100,000/100,000 项」并延续到 `morph+0.24s`；`S1b` 从整理证据跳回「正在扫描 C:」；`S1a` 读数从 `0.05s` 冻结到 `1.39s` | `tauri-ui/js/flow.js:2846`, `2906`, `2970`, `3083-3120`; `tauri-ui/js/stage.js:213-247` | [04](startup-coordination/04-evidence-delay-caption-revert.png) · [11a](startup-coordination/11a-s1b-snapshot-evidence-delay.png) |
| **6（中偏高·必现）** | **P2-B** | `morph` 首帧 Logo 135° 标志细缝与拨片内角瞬间堵黑；Logo 淡出时黑环露出多条发丝缝；小窗退出 morph 整环下跳 | `open=0` 单帧：135° 细缝深色像素 **`0/29 → 29/29`**、拨片内角 **`0/42 → 42/42`**；`open=0.14..0.25` 检出 **5–7 处 AA 透明发丝缝**（alpha `255→209..223`）；`720×450` 退出 morph 时 **`ΔstageY=+6px`、`Δscale=-0.0075`** | `tauri-ui/js/stage.js:504-531`, `840-908`; `tauri-ui/js/flow.js:2257-2276`; `tauri-ui/js/demo/ring.js:46-77` | [07](startup-coordination/07-morph-handoff-slit-and-compare.png) · [09](startup-coordination/09-smallwin-warn-leak-and-shift.png) |
| **7（高·条件触发）** | **P4-A** | 证据失败/截断进首页（`partial morph`）时，橙色拨片**逆时针倒转一整圈**且出现**双拨片分裂** | `S5b` 在 `91.7%` 退出，`exitBladeMidDeg=651°` 未做模 360 就近解，被 `lerp(651, 319)` 以最高 **`-997.73°/s`** 倒扫 **`-332°`**，同时顶层 `exitFrame` 滞留 `651°` 形成双拨片 | `tauri-ui/js/flow.js:2286`, `2910-2914`; `tauri-ui/js/stage.js:846`, `907` | [06](startup-coordination/06-partial-morph-backwards-blade.png) |
| **8（中偏高·条件触发）** | **P4-B** | 自动补扫触发瞬间，进度条与圆环**单帧归零瞬消**，底部停止条无过渡硬弹 | `S5a` 在 `2.767s` 单帧 `headDeg: 335.89° → 0°`（`ω=-20,153.6°/s`），`badgeAlpha: 1→0`，`#scan-stop-bar` 单帧显隐切换 | `tauri-ui/js/flow.js:2740-2747`; `tauri-ui/js/app.js:473-507` | [05](startup-coordination/05-autorebuild-hard-reset.png) |
| **9（中·条件触发）** | **P3-B** | 存在跳过/读不到项时，琥珀色「统计不完整」文字在**完全透明的 morph 首帧**凭空悬在左上角 | `backdropAlpha=0` 时 `warnVisible=true`（`S.rescan.a=S.ovA=1` 未受 `chromeAlpha` 遮罩） | `tauri-ui/js/flow.js:2000-2009`, `2312-2313` | [06](startup-coordination/06-partial-morph-backwards-blade.png) · [09](startup-coordination/09-smallwin-warn-leak-and-shift.png) |
| **10（中·常见）** | **P5-A/B** | 快照等证据时整段节奏严重失衡（急冲→漫长僵等）；阴影尺度未随 `viewScale/DPR` 缩放 | `S1b`：`0.93s` 急扫 `496°/s`（24.4%）+ **`1.57s` 无 `%` 无呼吸僵爬（41.1%）**；`stage.js` 零调用 `setPixelRatio`，`kit.js` `PR` 恒为 `1` 致 `960×600` 阴影相对放大 `1.33×` | `tauri-ui/js/flow.js:2814-2824`, `3468-3477`; `tauri-ui/js/stage.js`（缺 `setPixelRatio`）; `tauri-ui/js/demo/kit.js:11-15,148` | [10](startup-coordination/10-velocity-curves-overview.png) · [11a](startup-coordination/11a-s1b-snapshot-evidence-delay.png) |

---

## 2. 切面一：角速度连续性与五场景逐帧速度断点

测试口径：Headless Chrome 159 CDP + 软件 2D Canvas + 固定步长 `dt = 1/60s` 手动推进（`window.__dashao.tickManual(1/60)`），视口 `960×600`（DPR=1，与 Tauri 主窗默认尺寸一致）；Demo 金标直接只读加载外部 `AI_RUNNING_GOLD` 工程的 `src/scene.js` + `document.json`（`1280×800`, 60fps）。速度断点判定阈值：单帧 `|Δω| > 35°/s`（等效角加速度 `> 2,100°/s²`）、从 `> 25°/s` 骤停至 `< 2°/s`、`headDeg` 倒退、或 `morph` 拨片逆向/单帧速度跳变 `> 60°/s`。

### 2.1 五场景核心运动学指标对照（含变体与 Demo 金标）

| 场景 | 总启动耗时 (s) | 扫圈峰值 ω (°/s) | 相对 Demo 峰值 | 扫圈期停顿帧 (`t>0.2s, ω<5°/s`) | 速度断点数 | 最严重单帧突变（时刻 / 前后 ω / 原因） |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| **Demo 金标** (`hold 0.16 + sweep 2.0 + wake 1.0`) | `3.160` | **`264.69`** | `1.00×` | `0` | **`0`** | 全程 C¹ 平滑，最大加速度 `3,562°/s²` 仅在起步拐点 |
| **S1a 快照秒回** (`0.05s complete+ready`) | `2.267` | **`656.55`** | **`2.48×`** | `6`（尾段 12 帧 `<15°/s`） | `8` | `t=0.167s`: `58.5 → 192.6°/s`（`Δ=+134.1°/s`），`vt` 速率与 `u^0.74` 叠乘 |
| **S1b 快照+证据延迟 2.5s** (`0.05s` 容量 / `2.55s` ready) | `3.817` | **`496.40`** | `1.88×` | `3`（另 `preparing` 94 帧均 `<16°/s`） | `19` | `t=2.583s`: `44.1 → 178.5°/s`（`Δ=+134.4°/s`），`ready` 8 帧急拉 |
| **S1c 快照半途 ready** (`0.05s` 容量 / `0.45s` ready) | `2.267` | **`496.39`** | `1.88×` | `0` | `14` | `t=0.467s`: `cap(496°/s)` 半途切 `angle` 计划强行中段减速至 `~340°/s` |
| **S2a MFT 中速 4s** (`100ms` 均匀步进 + `4.10s` ready) | `5.367` | **`355.33`** | `1.34×` | `1`（首包后急刹 `0.02°/s`） | `17` | `t=4.133s`: `110.7 → 289.5°/s`（`Δ=+178.8°/s`）；首包 `0.117s`: `0→109.8→314.3→0.0°/s` |
| **S2b MFT 晚首包+不均匀** (`0.55s` 首包 3% + `250-400ms` 抖动) | `5.333` | **`359.57`** | `1.36×` | **`116`**（47.5% 扫圈帧僵停！） | **`53`** | `t=0.567s`: **`190.9 → 0.0°/s`**（`Δ=-190.9°/s`）+ 冻结 `0.50s` |
| **S3 无总量目录扫描 4s** (`mftTotal=0`, `4.00s` ready) | `5.267` | **`384.06`** | `1.45×` | `0`（末段 `5.6°/s` 近乎停死） | `10` | `t=4.033s`: `71.0 → 299.9 → 384.0°/s`（`Δ=+228.9°/s`），随后 `4.133s` `Δ=-147.6°/s` |
| **S4 证据延迟 3s** (`2.0s` MFT + `3.0s preparing`) | `6.317` | **`378.29`** | `1.43×` | **`56`**（`preparing` 后半段 `<5°/s`） | `16` | `t=0.117s` 首包 `Δ=+109.8°/s`；`t=2.15s` `cap→prep` `78.7→15.7°/s`；`t=5.083s` `ready` `30.9→125.7°/s` |
| **S5a 证据失败自动补扫** (`2.75s missing_index` 重扫) | `5.700` | **`397.96`** | `1.50×` | `0` | **`46`** | `t=2.767s`: **`6.6 → -20,153.6°/s`**（`headDeg: 335.9° → 0°` 单帧硬重置） |
| **S5b 证据失败 partial morph** (`2.05s truncated`) | `3.167` | **`404.57`** | `1.53×` | `2` | **`52`** | `t=2.07–2.57s`（`morph` 拨片）：`651° → 319°` 逆时针倒转，峰值 **`-997.73°/s`** |

### 2.2 全部速度断点分类与精确代码根因

1. **断点类 A · `mode: 'sweep'` 双重缓动叠乘（`S1a` 快照秒回）**
   - **发生时刻与量级**：`t=0.15–0.25s` 连续 7 帧单帧 `Δω > +46°/s`（最大 `+134.1°/s`，峰值 `656.55°/s`）；随后 `t=0.95–1.15s` 提前到达 `99.6–100%` 僵停 `200ms`（`ω: 15 → 3 → 0.2 → 0°/s`）。
   - **代码根因**：`flow.js:2853-2871`（`prepareReadyCatchup`）把虚拟时间推进做成 `makeSmoothRatePlan(remV=2.11, duration=1.10, v0=1.0)`（加速至 `clockRate=2.48 vt/s`，末段 `b=0.38s` 经 smoothstep 减至 `0`），而 `flow.js:3455-3461` 又把该 `s.vt` 送入 `computeSplashFrame(s.vt)`（内部再做一次 `smoothstep(pow(u, 0.74))`）。两套 S 曲线复合：中段斜率相乘放大 **2.48 倍**，尾段两套零斜率相乘把最后 `0.20s` 压成肉眼可见的停顿。
2. **断点类 B · `turnDegFromProgress(0+)` 36.053° 阶跃 + 硬截断急刹 + 离散事件锯齿（`S2a / S2b / S4 / S5a`）**
   - **发生时刻与量级**：
     - `S2a` 首包（`t=0.10s`, `mftDone=2,500/100,000`）：`targetDeg = turnDegFromProgress(0.0225) = 36.053 + 7.29 = 43.34°`，因 `mftTrackTau=0.08s` 计算 `desiredOmega = 43.34/0.08 = 542°/s`（限幅 `420°/s`），拨片在盲区里猛冲到 **`314.3°/s`**，追平目标后在 `t=0.383→0.400s` 被 `Math.min(targetDeg, ...)` 强行顶死，单帧从 `44.5°/s` 骤停至 **`0.0°/s`**。
     - `S2a` 中段（`t=1.0–4.0s`）：每 `100ms` MFT 包形成清晰锯齿 **`59.5 → 73.5 → 79.8 → 80.0 → 75.9 → 68.7 → 59.6°/s`**（峰谷波动 `±15%`）。
     - `S2b`（真实冷启 `0.55s` 才来首包 MFT 3%）：前 `0.55s` 无总量推进已走到 `headDeg = 61.4°`（`7.8%`），首包 MFT `targetDeg = 44.8° < 61.4°`，单帧 `ω: 190.9°/s → 0.0°/s` 并锁死 `30 帧（0.50s）`，随后每包再从 `0°/s` 脉冲到 `180°/s` 再归零。
   - **代码根因**：`flow.js:2461-2465`（`p > 0` 即跳 `+36.053°`）、`flow.js:3413-3428`（`mftTrackTau=0.08s` 过短且命中 `targetDeg` 时硬 clamp 归零）。
3. **断点类 C · `cap → preparing` 减速落底与 `preparing → ready catchup` 8 帧猛抽（`S1b / S2a / S3 / S4`）**
   - **发生时刻与量级**：`S4` 在 `t=2.15s` 完成 `cap` 切入 `preparing` 时 `78.7 → 15.7°/s`（`Δ=-63.0°/s`）；`ready` 到达时因 `evidenceReadyCatchupMin=0.14s` 仅够 `8 帧`，`S3` 在 `4.017–4.150s` 从 **`5.6°/s` 飙到 `384.0°/s` 再急刹至 `0°/s`**（单帧 `+228.9°/s`、`-147.6°/s`），`S2a` 从 `79.7 → 355.3 → 0°/s`（`+178.8°/s`、`-136.6°/s`），`S1b` 从 `3.8 → 205.9 → 0°/s`（`+134.4°/s`）。
   - **代码根因**：`flow.js:2434-2435, 2883-2887`（`dAng / 260` 仅 `0.06–0.13s`，全部被夹死在 `0.14s` 下限）；`flow.js:3043-3052`（`capDone` 强清 `s.orbitOmega = 0`）。
4. **断点类 D · 自动补扫单帧 `-336°` 硬重置 & `partial morph` 拨片 `-998°/s` 倒转（`S5a / S5b`）**
   - **发生时刻与量级**：`S5a` `t=2.767s` 单帧 `headDeg: 335.89° → 0°`（`Δ=-335.89°`，等效 `-20,153.6°/s`）；`S5b` `t=2.07–2.57s` `bladeMidDeg: 650.98° → 319.0°`（`0.5s` 内逆时针倒扫 `-332°`，峰值 `-997.73°/s`，10 帧连续单帧位移 `> 15°`）。
   - **代码根因**：`flow.js:2740-2747`（`resetStartupForAutoRebuild` 直接重建初始对象）；`flow.js:2286`（`lerp(exitBladeMidDeg, BLADE_REST, ...)` 未对 `BLADE_REST` 做模 360 最近角 unwrap）。

---

## 3. 切面二：字幕与读数节奏错位审计

| 场景 | 字幕时间线（逐段实测） | 检测到的错位 / 冲突 | 根因文件:行号 |
| --- | --- | --- | --- |
| **S1a 快照秒回** | `0.00–2.25s` 全程：`正在扫描 C:` / `已访问 158,420 项`（仅 `t=0..0.05s` 为 `0 项`）→ `2.27s` 进首页弹 `scanComplete` 气泡 | ① `0.05s` 起**计数已冻结在终值 `158,420 项`**，圆环却还在 `0% → 100%` 扫圈（数字不动、弧在狂奔）；② 到达 `100%` 进入 `morph` 后 `0.24s` 内**仍显示「正在扫描 C:」**（`doneMix` 恒为 `0`），与 Demo 在 `t0-0.3s` 切「扫描完成」对比强烈 | `flow.js:2970`, `3083-3120` |
| **S1b 快照+证据延迟** | `0.00–1.00s`：`正在扫描 C: / 已访问 158,420 项`（无 `%`）→ `1.00–2.55s`：`正在整理扫描证据 / 核对索引完成后进入首页`（无 `%`）→ **`2.57–2.94s`（ready+morph 前段）：倒退回 `正在扫描 C: / 已访问 158,420 项`（突然闪出 `94%→100%`）** | **状态时光倒流**：用户刚看到「正在整理扫描证据 / 核对索引完成后进入首页」，证据一就绪文案反而**倒退回「正在扫描 C:」**，同时圆心 `%` 徽章在消失 2.55s 后突然闪现 8 帧（`94%→100%`）又立刻淡出 | `flow.js:2846`（`s.phase='sweep'`）, `2773-2776`, `3086` |
| **S2b MFT 晚首包** | `0.00–0.55s`：`正在扫描 C: / 已访问 120 项`（无 `%`）→ **`0.567s`：`正在扫描 C: · MFT 索引 / 已读取 3,000 / 100,000 项` + 圆心硬弹 `7%`** | **读数自相矛盾**：圆心白盘 1 帧硬弹出 **`7%`**（`badgeAlpha: 0→0.999`），正下方两行字却写着 **`已读取 3,000 / 100,000 项`（3%）**，且随后圆环冻结 `0.50s` | `flow.js:2764`, `2970-2979`, `3413-3428` |
| **S3 无总量目录扫描** | `0.00–4.00s`：`正在扫描 C: / 已访问 1,450..29,000 项`（无 `%`）→ `4.02–4.39s`（ready+morph）：文案不变，但 `4.02–4.15s` **突然闪出 `92%→100%`** | 持续 `4.0s` 无百分比的圆环，在结束前 `0.133s`（8 帧）突然弹出白盘 `92%→100%` 再马上在 morph 淡出，形成明显「闪白一下」；且 morph 前 `0.24s` 仍显示「正在扫描 C:」 | `flow.js:2773-2776`, `3086-3115` |
| **S4 证据延迟 3s** | `0.12–2.13s`：`正在扫描 C: · MFT 索引 / 5,000..100,000` → `2.15–5.05s`：`正在整理扫描证据 / 核对索引完成后进入首页`（`90%→95%`）→ **`5.07–5.44s`（ready+morph）：倒退回 `正在扫描 C: · MFT 索引 / 100,000/100,000 项`** | ① **最直观的文案倒退**：`5.03s` 是「正在整理扫描证据」，`5.07s` 倒退为「正在扫描 C: · MFT 索引」（见截图 [04](startup-coordination/04-evidence-delay-caption-revert.png)）；② `preparing` 持续 `2.92s`（175 帧）期间**已访问项数彻底静止**，且字幕白底胶囊宽随文案切换硬跳（`stage.js:201-205`） | `flow.js:2846`, `2906`, `3086`; `stage.js:201-205` |
| **S5a/S5b 证据失败** | `S5a` `2.75s` 从「正在整理扫描证据」瞬切「容量出来啦，目录还没理齐，我再理一遍 / 已访问 0 项」；`S5b` `2.07s` 进 morph 从「正在整理扫描证据」**倒退回「正在扫描 C: · MFT 索引」**，且透明首帧左上泄露 `! 统计不完整` 警告 | `S5b` 即使以 `truncated` 失败退出进入 morph，因 `s.phase` 变为 `'morph'`（不再等于 `'preparing'`），字幕仍错误倒退回「正在扫描」；同时 `S.rescan.a=1` 在 `backdropAlpha=0` 上直接画警告 | `flow.js:2000-2009`, `3086`, `2312` |

---

## 4. 切面三：Morph 交接逐帧核对（对比 Demo 金标 `wake 1.0s`）

### 4.1 运动曲线逐刻对照（Real `alignStartupRing` vs Demo Gold `computeState`）

| 相对 morph 时刻 | Real `rOut` (px) | Demo `rOut` (px) | **`ΔrOut`** | Real `discR` (px) | Demo `discR` (px) | Real `centerA` | Real `logoA` | Real `bgA` | Real `pipA` vs Demo `pipA` |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| `t+0.00s` | `105.00` | `105.00` | `0.00` | `31.88` | `31.88` | `0.00` | `1.00` | `0.00` | `0.00` vs `0.00` |
| `t+0.05s` | `105.63` | `105.00` | `+0.63` | `32.07` | `31.88` | `0.00` | `0.81` | `0.00` | `0.00` vs `0.00` |
| `t+0.15s` | `110.61` | `116.80` | `-6.19` | `33.58` | `35.46` | `0.00` | `0.42` | `0.02` | `0.00` vs `0.00` |
| `t+0.26s` | `122.04` | `147.48` | **`-25.44`** | `37.10` | `44.80` | `0.17` | `0.00` | `0.17` | `0.00` vs `0.00` |
| `t+0.40s` | **`140.59`** | **`195.64`** | **`-55.05`** | **`46.60`** | **`62.75`** | **`0.81`** | `0.00` | `0.66` | `0.00` vs `0.00` |
| `t+0.44s` | **`145.79`** | **`202.86`** | **`-57.07`** | **`51.20`** | **`66.86`** | **`0.97`** | `0.00` | `0.79` | `0.00` vs `0.00` |
| `t+0.55s` | `164.56` | **`214.90`** | **`-50.34`** | `72.70` | `83.70` | `1.00` | `0.00` | `0.97` | `0.00` vs `0.00` |
| `t+0.70s` | `186.77` | `211.86` | `-25.09` | `104.10` | `106.38` | `1.00` | `0.00` | `1.00` | `0.00` vs `0.66` |
| `t+0.98s` | `207.93` | `208.00` | `-0.07` | `116.00` | `116.00` | `1.00` | `0.00` | `1.00` | `0.99` vs `1.00` |
| `t+1.00–1.08s` | **`208.00`（冻结）** | `208.00`（呼吸中） | `0.00` | `116.00` | `116.00` | `1.00` | `0.00` | `1.00` | `1.00` vs `1.00` |

### 4.2 逐项交接核对结论

1. **位置 / 半径**：
   - `960×600` / `1280×800` 下 `poseC = (640, 400)` 全程 `Δcx=Δcy=0`，但 **`720×450` 小窗**在 `morph → home` 切 `isTauriHome=true`（`stage.js:504-531`），`headerTopY` 从 `0` 跳为 `6px`，导致整环单帧下跳 **`ΔstageY = +6.0px`、`ΔviewScale = -0.0075`**（见 [09](startup-coordination/09-smallwin-warn-leak-and-shift.png)）。
   - `alignStartupRing`（`flow.js:35-44`）用纯 `inOutSine(0..1)` 取代 Demo 的 `outBack(inOutSine(0.06..0.98), 1.4)`，不仅丢失了 `60ms` 蓄力与 `+7.26px`（`rOut=215.26px`）的舒展弹性，更在 `t+0.26..0.55s` 造成 `-25` 到 **`-57.07px`** 的半径滞后，而 `center` 读数淡入窗口仍沿用 Demo 的 `t+0.23..0.44s`（`flow.js:2295`），导致 `0.6 GB` 三行字（`demo/ui.js:2018-2026`，外包圆需 `r ≥ 59.4px`）在白盘仅 `discR=46.6–51.2px` 时便全不透明压出白盘边缘（见 [07](startup-coordination/07-morph-handoff-slit-and-compare.png) 底排左图 vs 右图）。
2. **颜色 / 扇区比例**：
   - 正常完成态：`partM` 在 `t+0.26..0.98s` 将 5 类扇区从 `#181817` 经 `[SEAM=339.5°, SRC_END=659.4°]` 连续过渡至 `360°` 真实字节跨度与五色，到 `t+0.98s` 已与 `home` 逐度一致（`cache[339.95..406.48]` 等零跳变）。
   - **但 `t+0.00..0.26s`（`partM=0`）**：底环按 5 个紧贴扇区从 `339.5°` 连画到 `659.4°`，一方面在 `open=0` **瞬间填满 Logo 的 135° 细缝与拨片平行内角**，另一方面随着 `logoAlpha` 淡出露出 **5–7 处 Canvas 2D 多边形拼缝的 AA 透明发丝缝**（见第 6 节像素证据）。
   - 异常 `partial` 退出（`S5b`）：`open=0` 瞬间把未扫完的弧缺口直接补成完整黑环，未做渐进补齐。
3. **拨片归位与 `exitFrame`**：
   - 正常 100% 满圈：`headDeg = 360°` 对应 `bladeMid = 679° ≡ 319° (BLADE_REST)`，与 `morph` 的 `out.bladeAng = 319°` 模 360 同位，无角跳变（反而比 Demo 金标 `t0` 处 `1.6·sin(2.16×2.2)=-1.6°` 的轻微重影更准）。
   - **异常 `partial = true`（`S5b`）**：`exitFrame` 保留在 `651°` 随 `logoAlpha` 淡出，而 `flow.js:2286` 写死 `lerp(651, 319, smoothstep(u))`（未 unwrap 至 `679°`），造成 **双拨片分裂 + 逆时针 `-332°` 高速倒转（`-997.73°/s`）**（见 [06](startup-coordination/06-partial-morph-backwards-blade.png)）。
4. **`morph → home` 末帧交接**：
   - `rOut` 在 `t+1.00s` 收敛、`partM/holeM` 在 `t+0.98s` 收敛、`chromeAlpha` 在 `t+1.056s` 收敛，但 `STARTUP_MOTION.morph = 1.10s`，造成 **`100ms` 无动画僵直**；随后在 `t+1.10s` 进入 `home` 首帧，`scanComplete` 气泡（`alpha: 1, pop: 1`）与自定义标题栏三按钮无过渡硬弹，实测单帧翻转 **`20,009 px`（占 1280×800 画布 `1.95%`，bbox `[828, 8, 1260, 309]`）**（见 [08](startup-coordination/08-morph-to-home-pop.png)）。

---

## 5. 切面四：五场景阶段耗时占比与节奏失衡分析

| 场景 | 总耗时 (s) | 扫圈 / 追踪 | 容量补完 (`cap`) | 整理等待 (`preparing`) | `ready` 补满 (`angle`/`sweep`) | `morph` / `wake` | 相对 Demo 节奏的失衡诊断 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| **Demo 金标** | `3.160` | `0.16s hold + 2.00s` (**68.4%**) | — | — | — | `1.00s` (**31.6%**) | 黄金比例 2:1，主体运动清晰舒展 |
| **S1a 快照秒回** | `2.267` | `0.067s` (3.0%) | — | — | `1.083s` (**47.8%**) | `1.117s` (**49.3%**) | 表面 1:1，实则扫圈头停 `0.14s`+尾僵 `0.20s`，**真正有效扫圈仅 `~0.75s`（33%）**，反而比 `morph (49.3%)` 更短，且全挤在中段 `657°/s` 猛甩 |
| **S1b 快照+证据延迟 2.5s** | `3.817` | `0.067s` (1.8%) | `0.933s` (**24.4%**) | **`1.567s` (41.1%)** | `0.133s` (**3.5%**) | `1.117s` (29.3%) | **严重失衡**：`0.93s` 内以 `496°/s` 猛冲到 90% 后急停，紧接着 **41.1% 全程时长停在 90→93.6% 无 `%` 无呼吸僵爬**，最后 `0.133s` 猛抽进 morph |
| **S2a MFT 中速 4s** | `5.367` | `4.117s` (76.7%) | — | — | `0.133s` (**2.5%**) | `1.117s` (20.8%) | 主体与真实扫描对齐良好，但最后 `10%` 仅占 `2.5%`（8 帧）形成刺眼「收尾抽搐」 |
| **S3 无总量目录 4s** | `5.267` | `4.017s` (76.3%) | — | — | `0.133s` (**2.5%**) | `1.117s` (21.2%) | 前 `1.5s` 走完 65%，后 `2.5s`（47% 全程）在 70–89% 衰减到停死，再被 8 帧猛抽收尾 |
| **S4 证据延迟 3s** | `6.317` | `2.067s` (32.7%) | `0.083s` (1.3%) | **`2.917s` (46.2%)** | `0.133s` (**2.1%**) | `1.117s` (17.7%) | 近一半时间在静态黑环微爬（无呼吸脉冲），且 `ready` 后文案倒退放大了违和感 |
| **S5a 证据失败自动补扫** | `5.700` | R1 `1.567s` + R2 `1.65s` (56.4%) | `0.083s` (1.5%) | `1.117s` (19.6%) | `0.167s` (2.9%) | `1.117s` (19.6%) | 两次 MFT 均重复首包盲区突冲+锯齿，中间夹一次 `-336°` 单帧硬清零 |

**快照场景「等证据」专项结论**：真实后端 `scan.rs:1528-1565` 中，磁盘快照命中可在 `~10–50ms` 内发出 `scan-complete`，但随后仍需执行 `Insights / Suggestions / Identities / Protections::read()` 才于 `Update::Done` 发出 `scan-enhanced`。因此真实用户冷/热启触发 `S1b`（快照+证据延迟）的概率远高于理想化的 `S1a`。在当前 `prepareCapacityCapCatchup`（`duration` 上限 `0.95s`、`flow.js:2814`）下，**动画会在第 1 秒内把 0–90% 一次性急促演完，再让用户面对一个无百分比、无呼吸脉冲、近乎静止的缺口黑环干等数秒**——这是快照场景最核心的节奏失衡。

---

## 6. 切面五：可证视觉细节审计（全项均由像素/帧数据证实）

1. **扫圈起止角与 135° 细缝 / 拨片平行缝（已由像素采样证实）**
   - `splash` 内部起止角与 Demo `logoSplash.js` 严格一致：`SPLASH_START_TURN = 36.053°`、`revealStart = 339.553°`、`revealEnd = 658.447°`。在 `splash` 末帧（`arc=99.6%`）实测 135° 细缝中心线深色像素 **`0/29`**，拨片两侧内角平行缝深色像素 **`0/42`**（见 [07](startup-coordination/07-morph-handoff-slit-and-compare.png) 格 1）。
   - 切入 `morph open=0` 的同一帧（`+16.7ms`），`stage.js:858-907` 先画实心径向切口的 `paintOverview`（`SEAM=339.5° → SRC_END=659.4°`，无 135° 细缝、无平行切口），再叠画透明缝隙的 `paintLogoSplash`，导致 135° 细缝深色像素瞬间变为 **`29/29`**（`rgba=[24,24,23,255]`），拨片内角变为 **`42/42`**（格 2）。
2. **扇区边界 AA 抗锯齿发丝缝（已由像素采样证实）**
   - `morph` `t+0.00..0.26s` 期间 `partM=0`、`rc=0`、`effGap=0`，但 `morphRealArcs`（`flow.js:2257-2276`）仍用 5 个独立 `sectorPath` 紧邻拼接（接缝位于 `399.42° / 519.59° / 559.54° / 634.43°`）。随着顶层 `logoAlpha` 从 `1` 降到 `0.42`（`0.15s`）再到 `0`（`0.27s`），像素探针在精确的扇区接缝角 `399.25–399.50°`、`519.75–520.00°`、`633.75–634.25°` 检出 **5–7 处 alpha 跌落（`255 → 209..223`）**，在实黑环上透出可见的细灰放射线（见 [03](startup-coordination/03-indeterminate-stall-and-flash.png) 格 6 与 [07](startup-coordination/07-morph-handoff-slit-and-compare.png) 格 4、格 6）。
3. **拨片余光（`scanTrail`）与等待期反馈衔接（已由代码与帧数据证实）**
   - 核查结论：`splash`（`paintLogoSplash`）、`morph` 及已落定 `home`（`flow.js:1957`）全程 `scanTrail === 0`，**启动段→首页稳态之间不存在余光突然开关的断裂**。
   - 但存在**跨场景语言割裂**：首页/切盘的 `preparing` 期启用了呼吸余光 `S.scanTrail = 0.25 * pulse` + `bladeGlow` + 环心暖晕 `disc.warm = 0.32 * pulse`（`flow.js:1866-1889`）；而启动 `preparing` 期（`stage.js:815-837`）仅复用静态 `paintLogoSplash`，零脉冲、零暖晕、零呼吸，放大了 `S1b / S4` 等待时的「假死感」。
4. **阴影类型与 `setPixelRatio` 尺度一致性（已由代码核查与渲染路径证实）**
   - `splash`（`logoSplash.js:194-213`）对黑环与橙拨片绘制的是**无模糊几何偏移阴影**（`dy=4.5 / 2.0 * logoScale`，随 `ctx.setTransform(pixelRatio)` 等比缩放，在 `960×600` 下实际位移 `4.2px`）；进入 `morph` 后（`demo/ring.js:95-107, 176, 222`）切换为 `ctx.shadowBlur / shadowOffsetY`（暖棕模糊阴影 `blur=28, dy=13`）。
   - `demo/scene.js:40` 通过 `setPixelRatio(pixelRatio)` 校正 `kit.js:148` 的 `setShadow`（因 Canvas 2D `shadowBlur/Offset` 不受 `setTransform` 缩放）；但 **`tauri-ui/js/stage.js` 全文件零调用 `setPixelRatio`**，导致 `PR` 恒等于 `1`——在 `960×600`（`viewScale=0.75, dpr=1`）下 `morph/home` 阴影相对环体放大了 **`1.33×`**，而在 150%–200% 高 DPI 屏上则反向偏小。
5. **透明启动字幕白底胶囊宽度跳变**
   - `stage.js:201-205` 每帧按当前文案直接计算 `pw = clamp(max(w1, w2) + 34, 186, 340)`，无宽度缓动；每当文案从「正在扫描 C:」→「正在扫描 C: · MFT 索引」→「正在整理扫描证据」→「容量出来啦，目录还没理齐，我再理一遍」切换时，胶囊左右边缘单帧硬跳（见 [04](startup-coordination/04-evidence-delay-caption-revert.png) 格 3→4 与 [05](startup-coordination/05-autorebuild-hard-reset.png) 格 1→2）。

---

## 7. 修复方案骨架（一个问题一棒，严守全部已拍板约束）

全部棒次严格遵守：**弧与百分比同源（单一 `headDeg → progress`）、100% 仅在同轮证据 `ready` 后出现、容量封顶 90% / 整理段 `< 100%`、`minAnimDuration = 1.0s` 下限、无分母不编百分比、不动 `js/demo/` 原型与后端冻结引擎**。

### 棒 1 · 扫圈角速度引擎统一与平顺化（解决 P1-A / P1-B / P1-C）

- **目标行为可量测标准**：
  1. 快照秒回（`S1a`）：扫圈峰值角速度 **`≤ 440°/s`**（现 `656.55°/s`），扫圈至 `morph` 总时长保持 `1.15–1.30s`（严守 `minAnimDuration=1.0s` 且兼容 `verify-startup-sync.mjs` 的 `≤ 1.35s`），尾段 `99%` 以上停滞 **`≤ 2 帧（33ms）`**（现 12 帧/200ms）。
  2. MFT 中速（`S2a / S2b`）：消除首包 36° 盲区突冲与急刹（`S2a` 首包后不再出现 `ω < 20°/s` 骤停；100ms 步进锯齿峰谷差 `< 8°/s`）；`S2b` 无总量→MFT 切换单帧 `|Δω| ≤ 35°/s`，`badgeAlpha` 在 `0.16–0.20s` 内渐变淡入（零单帧 `0→1` 硬弹），且 `percent` 与真实 `mftDone/mftTotal * 0.90` 偏差收敛在 `≤ 1pp` 内不发生长时僵死。
  3. `ready` 尾段补满（`S1b / S2a / S3 / S4`）：最短补满时长由 `0.14s` 调至 `0.28–0.36s`，单帧 `|Δω| ≤ 35°/s`，峰值 `≤ 260°/s`；无分母模式在 `ready` 短补满期按拍板项 1 消除 8 帧 `%` 闪烁。
  4. 弧与 `%` 偏差全场景恒为 **`0`**。
- **改动面**：`tauri-ui/js/flow.js`（`STARTUP_MOTION`、`turnDegFromProgress`、`prepareReadyCatchup`、`prepareCapacityCapCatchup`、`update` 的 MFT 追踪滤波器与无总量/快照曲线、清理死代码 `orbitAngleFromExtraVt`）。
- **风险**：调整 MFT 追踪时间常数过大会导致 `verify-startup-sync.mjs` 速率 2 的动态滞后超 `< 6%` 断言；需用「速度前馈 + 阻尼追赶（估计 MFT 推进速率而非纯比例误差）」兼顾零锯齿与低滞后（目标 `< 3.5%`）。
- **验证方法**：串行运行 `verify/verify-startup-sync.mjs`、`verify/verify-evidence-gate.mjs`、`verify/verify-evidence-tail.mjs` 及本报告脚本 `verify/measure-startup-coordination.mjs` 核验五场景断点清零。

### 棒 2 · 启动字幕状态机与等待期活态反馈（解决 P3-A / P3-B / P5-A）

- **目标行为可量测标准**：
  1. 字幕阶段单调推进（`scanning → preparing → finishing`），`S1b / S4 / S5b` 在出现「正在整理扫描证据」后**0 帧倒退回「正在扫描」**；`morph` 前 `0.24s` 淡出文案不再自称「正在扫描」；`S1a` 快照在 `0.05s` 后不再以「正在扫描」配冻结终值计数。
  2. `preparing` 等待期与快照 `cap` 阶段：延长快照 `cap` 预算（如 `1.3–1.6s` 柔和推进至 90% 而非 `0.95s` 急冲急停），并在 `preparing` / 无分母高占比等待期增加克制的拨片微呼吸光晕（复用首页 `preparing` 视觉语言，不改 90–99% 弧线）；字幕白底胶囊宽度平滑插值无单帧跳宽。
  3. `incomplete` 扫描进入 `morph`：`backdropAlpha < 0.68` 期间 `warnVisible === false`（随 `chromeAlpha` 同窗淡入，零透明窗泄露）。
- **改动面**：`tauri-ui/js/flow.js`（`createStartupState` 增单调 `captionStage`、`getStartupView`、`applyOverrides` 遮罩 `rescan.a`）、`tauri-ui/js/stage.js`（`paintStartupCaption` 胶囊宽平滑、可选微光晕传递）。
- **风险**：文案改动需严格避开既有禁词「补建索引」，且保持 `verify-startup-sync.mjs` 对无总量字幕不含 `%`、以及 `verify-evidence-gate/tail.mjs` 对 `preparing` 含「整理」文案的断言兼容。
- **验证方法**：复跑 `verify-evidence-gate.mjs`、`verify-evidence-tail.mjs`、`verify-startup-sync.mjs` + 核对 `measurements.json` 的 `captionEvents` 单调性与 `09` 透明窗零泄露截图。

### 棒 3 · Morph 舒展曲线对齐 Demo 与首页平滑落定（解决 P2-A）

- **目标行为可量测标准**：
  1. `morph` 期间 `rOut` 恢复 Demo 弹性节奏（或同步校正 `center` 淡入窗口至 `discR ≥ 58px`）：`morph+0.40s` 时环心三行字外接半径严格 **`≤ discR - 4px`**，零文字压边溢出。
  2. `STARTUP_MOTION.morph` 与 `grow/partM/chromeAlpha` 收敛时刻对齐（如 `1.00s`），`morph` 末段环体僵直时长 **`≤ 17ms`（≤ 1 帧）**（现 `100ms`）。
  3. 进入 `home` 时，`scanComplete / evidenceFailed` 气泡与顶部标题栏做 `0.20–0.22s` `outCubic` 渐入微弹，`morph 末帧 → home 首帧` 单帧突变像素从 `20,009 px` 降至 **`< 1,500 px`**。
- **改动面**：`tauri-ui/js/flow.js`（`alignStartupRing`、`STARTUP_MOTION.morph`、`finishStartupToHome` 气泡入场时钟、`applyOverridesBase` 气泡 alpha/pop 包络）、`tauri-ui/js/stage.js`（`chromeAlpha` 窗口对齐）、`tauri-ui/style.css`（`.titlebar` 渐显过渡）。
- **风险**：`verify-startup-demo-match.mjs`（虽为存量失败）等脚本曾按 `1.1s` 校验 morph 时长，需同步检查既有通过脚本（`verify-startup-sync.mjs`、`verify-evidence-tail.mjs`、`verify-ai-real.mjs`）是否有写死 `1.1s` tick 次数；若有，保留 `1.1s` 总长并将 `grow/partM` 伸展至 `1.05s` 同样可消除僵直。
- **验证方法**：复跑 `verify-startup-sync.mjs`、`verify-evidence-tail.mjs`、`verify-resize-layout.mjs` 及 `measure-startup-coordination.mjs` 对照 `07 / 08` 截图与 `morphToHomePop` 像素差。

### 棒 4 · Morph 首帧缝隙、AA 发丝缝、小窗 `6px` 跳变与阴影 DPR 统一（解决 P2-B / P5-B）

- **目标行为可量测标准**：
  1. `splash 末帧 → morph open=0`：135° 细缝与拨片平行缝不再单帧堵黑（随 `partM` 启动平滑闭合，而非 `open=0` 从 `0/29` 瞬跳 `29/29`）。
  2. `morph` `t+0.00..0.26s`（`partM = 0`）：扇区边界 AA 透明发丝缝探针检出数为 **`0`**（现 `5–7` 处 `alpha=209..223`）。
  3. `720×450` 小窗 `morph → home`：**`ΔstageY = 0 px`、`ΔviewScale = 0`**（现 `+6px`、`-0.0075`）。
  4. `stage.js:resize()` 同步 `setPixelRatio(pixelRatio)`，`960×600`（`0.75×`）与 `1280×800`（`1.0×`）阴影相对环径比例一致。
- **改动面**：`tauri-ui/js/flow.js`（`morph` `partM===0` 阶段统一单环或微重叠角抗 AA 缝）、`tauri-ui/js/stage.js`（`logoAlpha` 与底环错峰/透明遮罩策略、`headerTopY` 对 `morph/home` 统一、`resize()` 接入 `setPixelRatio`）。
- **风险**：调用 `setPixelRatio` 会轻微改变 `960×600` 与非 1:1 视口下阴影像素，需确认不影响任何锁 `scale=1&dpr=1` 的 Demo 逐像素对比脚本（`scale=1&dpr=1` 时 `pixelRatio===1`，零影响）。
- **验证方法**：复跑 `verify-resize-layout.mjs`、`verify-hover-motion.mjs` 及 `measure-startup-coordination.mjs` 复核 `07 / 09` 像素探针全绿。

### 棒 5 · 证据失败 `partial morph` 最近角归位与自动补扫柔和过渡（解决 P4-A / P4-B）

- **目标行为可量测标准**：
  1. `S5b`（`truncated` / 二次失败 / `stopped`）进入 `partial morph`：拨片走模 360 最近角（如 `651° → 679°`，仅顺时针 `+28°`，角速度 **`≤ 120°/s`**，零逆向旋转），且顶层 `exitFrame` 与底环拨片严格同角/单拨片显示（**零双拨片分裂**）；未满弧段经 `0.25s` 平滑补齐而非 `open=0` 瞬填。
  2. `S5a` 自动补扫触发：`0.20–0.25s` 柔和淡出旧弧后启动第 2 轮（无单帧 `-336°` 硬闪），底部 `#scan-stop-bar` 带 `0.18s` 滑入/淡入过渡。
- **改动面**：`tauri-ui/js/flow.js`（`applyOverrides` 补 `BLADE_REST` 最近角 unwrap、`partial` 退出弧与拨片同步、`resetStartupForAutoRebuild` 淡出过渡状态）、`tauri-ui/js/stage.js`（`exitFrame` 淡出协同）、`tauri-ui/style.css`（`.scan-stop-bar` 入场过渡）。
- **风险**：自动补扫增加 `0.22s` 过渡时，需确保在过渡期间立即触发 `beginScan` 并保持 `autoRebuild.active === true` 与防循环标记 `attempted === true`，防止 `verify-evidence-tail.mjs` 场景 ④⑥⑦ 竞态。
- **验证方法**：复跑 `verify-evidence-tail.mjs`、`verify-evidence-gate.mjs` 与 `measure-startup-coordination.mjs` 复核 `05 / 06` 截图零倒转、零双拨片。

---

## 8. 需用户拍板项（共 3 项，均涉及与既有拍板约束的取舍）

1. **无分母目录扫描（`S3`）长时等待与 `ready` 收尾表现（涉及约束：「无分母不编百分比」×「容量封顶 90%」）**
   - **冲突点**：棒 2 为统一「容量封顶 90%」把无分母改为渐近逼近 90%，导致原设计「无分母匀速绕圈报已访问项数」失效（`2.5s` 后近乎停死），且 `ready` 时 8 帧突然闪出 `92%→100%` 徽章又立刻淡出。
   - **推荐**：保持弧线 0–90% 封顶不破、**无分母在 `ready` 补满期也不突然闪出 `%` 徽章**（全程零 `%`，弧补满 360° 直接进 morph），并在高占比等待区加轻呼吸光晕消除假死感。
   - **备选**：无分母恢复原版匀速绕圈（不封顶 90% 弧线，仅隐藏 `%`），但与棒 2 弧线 0–90% 统一约束冲突。
2. **快照秒回（`S1a`）的扫圈时长预算（涉及约束：`fastAnimTarget = 1.15s` 与 `verify-startup-sync.mjs` 的 `≤ 1.35s` 断言）**
   - **冲突点**：去掉双重缓动叠乘后，在 `1.15–1.25s` 内播完 360° 峰值角速度可由 `656.6°/s` 降至 `~430°/s`（仍为 Demo `264.7°/s` 的 `1.6×`）；若想更贴近 Demo 优雅节奏（`≤ 360°/s`）并还原 60:40 扫圈/morph 占比，需把快照扫圈放宽至 `1.45s`（会突破现有 `1.35s` 测试上限）。
   - **推荐**：**先不破 `1.0–1.3s` 既有约束**，在棒 1 压缩 `initialHold` 至 `0.08s` + 单层无叠乘曲线控在 `1.22s` 内（峰值降 35%、尾僵清零且兼容全部现有测试）；实机观感若仍觉偏快再单开拍板放宽上限。
3. **首页完成气泡（`scanComplete`）的入场时机（涉及约束：`flow.js:2311`「morph 展开中不提前弹出完成气泡」）**
   - **冲突点**：当前为守约束在 `morph` 期间硬置 `out.aiBubble = null`，导致 `home` 首帧 `alpha=1` 硬弹 `20,009 px`；若在 `morph` 末段（`open=0.78..1.0`）随导航同步淡入最连贯，但微调了既有「morph 内不现气泡」口径。
   - **推荐**：**严守既有约束**，保持 `morph` 全程无气泡，在进入 `home` 首帧起给气泡与标题栏加 `0.22s` `outCubic` 淡入微弹，零冲突消除硬弹。

---

## 9. 复核方式

在 `tauri-ui/` 目录下串行执行（只读加载 `AI_RUNNING_GOLD`，不改产品代码与既有验证脚本）：

```powershell
node verify/measure-startup-coordination.mjs
```

所有量化结论均可直接在 [measurements.json](startup-coordination/measurements.json) 中按帧索引复核；`runtimeErrors` 为 `[]`，零产品文件修改。
