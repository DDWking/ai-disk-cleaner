# 启动扫圈角速度修复 · 棒 1（P1-A / P1-B / P1-C）

基线 `1c0886a`，2026-12-29。在相同的本地 Chrome、模拟 Tauri 事件及 60 Hz 手动时钟下，先保存改前 `measure-startup-coordination.mjs` 的结果，改后执行 `npm run prepare:frontend` 并用原脚本复测。这里量的是前端逐帧运动，不是磁盘吞吐或真实硬件帧率。快照采用用户拍板的预算 B：从启动到 morph 目标 **1.45 s**，峰值 ≤360°/s；无分母采用方案 A 的免闪部分。`minAnimDuration=1.0 s`、容量上限 0.90、整理上限 0.99 和同轮 ready 才能补满的条件保持原值。

## 同场景前后对照

每格为改前 → 改后。速度单位 °/s，时间单位 s。峰值取量测脚本 `peakSplashOmegaDegPerSec`（正向、只含 splash）。角速度断点是原脚本 `velocityBreakpoints` 中包含 `omega_jump` 或 `sudden_stall` 的帧数，每帧只计一次。总断点按脚本原值，另含虚拟时钟、morph、首页交接和失败重置。S5a 的速率上限只评正向扫圈，不把跨轮重置当作正向扫圈。

| 场景 | 扫圈峰值 | 角速度断点 | 总断点 | morph 起点 |
| --- | ---: | ---: | ---: | ---: |
| S1a 快照秒回 | 656.55 → 311.05 | 7 → 0 | 8 → 2 | 1.150 → 1.450 |
| S1b 快照等证据 | 496.40 → 321.99 | 12 → 0 | 17 → 2 | 2.700 → 2.867 |
| S1c 容量补圈中途 ready | 496.39 → 321.97 | 7 → 0 | 12 → 2 | 1.150 → 1.450 |
| S2a MFT 4 s | 355.33 → 218.86 | 14 → 0 | 17 → 4 | 4.250 → 4.450 |
| S2b MFT 首包延迟 | 359.57 → 232.37 | 48 → 1 | 51 → 4 | 4.217 → 4.417 |
| S3 无分母目录 | 384.06 → 192.41 | 7 → 1 | 10 → 4 | 4.150 → 4.350 |
| S4 MFT 等证据 | 378.29 → 295.76 | 11 → 0 | 14 → 4 | 5.200 → 5.367 |
| S5a 证据失败后自动补扫 | 392.51 → 347.85 | 45 → 3 | 50 → 9 | 4.583 → 4.767 |
| S5b 失败后部分弧退出 | 404.57 → 356.72 | 19 → 0 | 52 → 34 | 2.067 → 2.067 |

- **快照尾停**：原定位报告把约 99.6% 起至 morph 的 0.20 s（约 12 帧）标作尾停。按原 JSON 的 `arc >= 0.996` 严格计数，进入该区间的 splash 帧为 11 → 3；其中 `actualOmega < 5` 的停滞帧为 **6 → 0**。新版最后三帧仍在推进：48.18、26.11、10.13°/s。1.45 s 满圈直接交接。
- **MFT 首包与齿数**：`turnDegFromProgress` 在 0 处的左右落差 36.053° → 0°；S2a 首包后第一帧实际位移 1.830° → **0.065°**，起步峰值 314.32 → 218.86°/s。取第 5 至 40 个包的 36 个 100 ms 窗口，窗口包含两端，即 `actualOmega[6j..6j+6]`。仅当窗内峰值比左、右两端均高至少 8°/s 时算一齿，单向减速不计。**36 → 0 次**；1.5 s 至 4 s 前稳态范围 59.57–80.04 → **72.86–72.92°/s**。同步回归最大跟随误差 3.77 个百分点，低于原 6 个百分点限制。
- **迟到首包**：S2b 从 190.95 → 0.03°/s 的单帧硬停，改成 190.95 → 164.12 → 141.04 → 121.17°/s。已显示的弧不倒退，等记录追上再淡入徽章，首个可见帧 1.367 s。S2b 和 S3 各剩一个历史角速度断点，均在 0.183 s 的无分母起步处，早于 MFT 首包和 ready。

## ready 补满

时长沿用量测脚本的阶段帧数除以 60，不含满圈交接的 morph 首帧；因此与连续计划时长可能相差一帧。无分母可见帧按 `showPercent` 统计，包含尚可见的 morph 淡出期；另查改后所有 `indeterminate` 帧的 `badgeAlpha` 均为 0。

| 场景 | 尾段峰值 °/s | 尾段时长 s | 改后帧数 | 无分母可见 % 帧 |
| --- | ---: | ---: | ---: | ---: |
| S1b 快照等证据 | 227.96 → 121.38 | 0.133 → 0.300 | 18 | 24 → 0 |
| S2a MFT | 355.33 → 169.01 | 0.133 → 0.333 | 20 | — |
| S2b MFT 首包延迟 | 359.57 → 232.37 | 0.150 → 0.350 | 21 | — |
| S3 无分母目录 | 384.06 → 174.59 | 0.133 → 0.333 | 20 | 24 → 0 |
| S4 MFT 等证据 | 160.50 → 85.73 | 0.133 → 0.300 | 18 | — |
| S5a 补扫成功 | 350.89 → 222.06 | 0.167 → 0.350 | 21 | — |

S1a 在 0.05 s 已 ready，需播完整圈；S1c 在 0.45 s 中途 ready，还剩 271.46°。二者适用整圈 1.45 s 预算，不能压成末段的 0.28–0.36 s。对应 ready 区间峰值分别为 656.55 → 311.05、495.17 → 321.90°/s；无分母可见帧分别为 70 → 0、57 → 0。S5b 无成功 ready 段。

## 实现与常量

- `js/flow.js`：`STARTUP_MOTION`、`makeSmoothRatePlan`、`planStartupSweep`、`prepareCapacityCapCatchup`、`prepareReadyCatchup`、`update`、`syncStartup`。扫圈、补到容量上限、ready 共用一层 `evalSmoothRatePlan`，不再用虚拟时钟驱动第二层 `smoothstep(u^0.74)`。角速度以 `S(x)=3x²−2x³` 从当前速度 v₀ 过渡到巡航速度 v꜀，匀速后按 `1−S(x)` 减至 0。位置用 `x³−x⁴/2` 精确积分。设缺口 d、预算 B；`v₀B ≥ 0.4d` 时加减速比例为 0.33/0.50，否则 0.38/0.43；a、b 各受 0.25、0.235 s 限制，a 还不超过 `d/max(v₀,0.001)`。`T=max(B,(d−v₀a/2)/360+(a+b)/2)`，`v꜀=(d−v₀a/2)/(T−(a+b)/2)`，在规划时就保证限速，避免末端裁切。
- 容量补圈 `B=max(0.24,d/260,1.45×0.90−age)`。ready 尾段 `R=0.30+0.06×clamp((d−15)/30,0,1)`，即 ≤15° 为 0.30 s，15–45° 线性插值，≥45° 为 0.36 s；`B=max(R,1.45−age,1.0−age)`。证据等待、补扫逻辑和 morph 曲线不变。
- `turnDegFromProgress`、`createStartupState`、`syncStartup`、`advanceMftSweep`：保留 Demo 的 `SPLASH_START_TURN=ARC_BOTTOM_RIGHT.startOutDeg−303.5°≈36.053°`。0% 和 0+ 连续，实际拨片仍从 0° 出发，0.35 s 以 S 平滑走过显弧前的空行程。只把最近已收到的真实记录增量在包间隔内插值（最多 0.20 s）。目标角速度由 `gap/0.10` 求得，低速收口 15°/s，按 0.055 s 时间常数滤波；若迟到首包落在旧弧后，按两倍时间常数减速。每步限加速度 A=1800°/s²、限速 360°/s，并按 `v·dt+v²/(2A)≤剩余角` 预留制动距离。仅 `headDeg` 驱动弧、数字与拨片。
- `buildStartupFrame`、`enterStartupMorph`：确定性徽章淡入 0.18 s；无分母始终隐藏。满圈时沿用真实退出帧，防止 Demo 默认 100% 徽章在交接时重新出现。
- `verify/verify-startup-sync.mjs`、`verify/verify-evidence-tail.mjs`：两处旧上限 1.35 s 同步为 1.45 s ± 1 帧；保留 1.0 s 下限、弧与数字偏差为 0 的断言，隐藏时也核对数值。补查首包、峰值、尾停和徽章交接。`js/demo/` 与后端未改。

## 串行实跑

`npm run prepare:frontend` 已通过，`dist/js/flow.js` 与源文件逐字节一致。`node verify/measure-startup-coordination.mjs` 改前、改后均退出 0。脚本图片中有写死的旧根因标签，以上数字取实际帧数据。复现时在 `tauri-ui/` 下先同步 dist，再量测并备份 `verify/startup-coordination/measurements.json`，每次运行都会覆盖输出。

| 命令 | 结果 |
| --- | --- |
| `node verify/verify-startup-sync.mjs` | 通过 |
| `node verify/verify-evidence-tail.mjs` | 通过 |
| `node verify/verify-evidence-gate.mjs` | 通过 |
| `node verify/verify-ai-real.mjs` | 通过 |
| `node verify/verify-drive-switch.mjs` | 通过 |
| `node verify/verify-drive-scan-demo.mjs` | 通过 |
| `npm run check:js` | 通过 |

本棒以外：无分母初始起步仍有上述一个断点；证据 ready 后的字幕切换、失败重置及部分弧退出仍归后续处理。
