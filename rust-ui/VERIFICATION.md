# 验收台账（Rust + GPUI 迁移）

本文件记录每一轮验收做了什么、用什么证据、还有什么没验证。证据（截图、日志、UIA 报告、打包产物）保存在本机 `dist/` 下，不提交到仓库；复现命令和文件名写在这里即可。

- 自动化：`rust-ui/check.ps1`（工具链、fmt、clippy `-D warnings`、测试、构建；`-Package` 顺带打包；日志写入 `dist/verify/logs/`）
- 便携发布：`rust-ui/release.ps1`（`check.ps1` → `package.ps1` → 白名单 zip + `SHA256SUMS.txt`，标签 `gpui-v<版本>`；输出到 `dist/release-gpui-v<版本>`）
- 无障碍探针：`rust-ui/verify/uia-probe.ps1`（默认 strict；`-Baseline` 对照接入无障碍前的旧包；报告写到 `dist/verify/a11y/`）
- 人工/管理员验收辅助：`rust-ui/verify/admin-scan-check.ps1`（自动请求管理员权限；`-AllowNonAdmin` 仅演练脚本与配置隔离）、`rust-ui/verify/manual-checklist.md`（逐步清单与回填表）
- AI 范围对照：`rust-ui/AI-EVIDENCE.md`（Rust 当前页单层采样 vs 原版虚拟分类/AI 报告，只读对照）
- 原版对照：`rust-ui/WPF-COMPARISON.md`（非管理员下 Rust 与原版 v4.2.0 的首次扫描耗时、扫描期 CPU/内存占用、C:/D: 桶与规则差异；证据在 `dist/wpf-*.txt`、`dist/rust-scan-*.log`、`dist/gpui-rustwpf-*.png`、`dist/perf-*`）

```powershell
pwsh -NoProfile -File rust-ui/check.ps1
pwsh -NoProfile -File rust-ui/verify/uia-probe.ps1 -ExePath dist/DashaoHuo-GPUI-A11y-win-x64/DashaoHuo.exe
pwsh -NoProfile -File rust-ui/release.ps1
```

UIA 探针需要交互桌面，只在本地或自托管机器执行，不放进 GitHub 工作流。

## 表 A：迁移核对表 ↔ 验收

| 模块 | 自动化验收 | 最近一次实窗 / 证据 | 结果 | 批次 |
| --- | --- | --- | --- | --- |
| 浏览 | 页面/排序/筛选/搜索/详情/定位/返回原面板单测；i18n 词典与源码 key 校验；UIA strict 探针 15/15 | 中文/English 即时切换与窗口标题（`gpui-language-*.png`）；设置与主题回退（`gpui-policy-settings.png`、`gpui-language-en-startup.png`）；键盘行光标、Tab 焦点环、抽屉 Enter/Esc、Alt+Enter 详情、方向键移动、返回上级（`gpui-a11y05-down3.png`、`gpui-pf5-*.png`、`gpui-pf6-*.png`、`gpui-calf2-*.png`、`gpui-calf3-*.png`）；UIA Invoke 设置开关抽屉（`dist/verify/a11y/uia-strict.txt`） | PASS（多显示器实测、屏幕阅读器人工验收待做） | 浏览批次、`ec8cce1`、本批 |
| 扫描 | 快照编解码/权限位/旧格式拒绝单测；启动提权与扫描权限单测；扫描窗口 check | 普通权限双盘快照复用（`gpui-snap-reuse-info.png`）；管理员位快照不匹配后重扫并写回（`gpui-mismatch-info-done.png`）；扫描信息显示当前权限（`gpui-policy-scaninfo.png`）；`--sample 100k` 样本浏览（`gpui-policy-final-smoke.png`）；非管理员实盘基线（`dist/verify/admin/report-latest.txt`：隔离配置生效，冷启动到主窗 81.7 s / C: 目录扫描 63.0 s / 2,514,463 项 / 跳过 1,935，热启动 1.14 s / 快照 115 ms / 复用子目录 18）；非管理员首扫耗时对照原版 v4.2.0：C: 62,978 ms vs 144,957 ms、D: 6.9 s vs 57.1–75.6 s（`WPF-COMPARISON.md`、`dist/wpf-c-qa.log`、`dist/wpf-d-filter.log`、`dist/gpui-rustwpf-c-02-scan.png`） | PASS（管理员 MFT 实盘对照待做；非管理员耗时已对照，见 `WPF-COMPARISON.md`） | `10ecd12`、本批 |
| 缓存 | 快照/索引/卷身份/后台刷新状态单测；前景/后台批量遍历结果一致单测 | 快照复用与重扫（同上）；后台更新状态随语言切换刷新（`gpui-policy-settings.png`、`gpui-qa14-gear-4.png`）；非管理员后台实盘更新：2 线程，C:（约 250 万项）约 100.5 s、D: 约 40 s、总约 141 s（原顺序遍历 162 s / 72 s / 234 s），期间界面响应正常、设置可停止，完成后显示「已更新 2 个磁盘快照」（`gpui-bg-06-reopen-updating.png`、`gpui-bg-07-after-done.png`） | PASS（管理员实盘对照待做） | `10ecd12`、`ec8cce1`、本批 |
| 本地建议 | 分类规则、重复校验、快捷方式、回收站统计单测 | 真实盘扫描列表与用途分类（`gpui-snap-reuse-open.png`、`gpui-language-en-main.png`）；本盘回收站统计（`gpui-policy-scaninfo.png`、`gpui-snap-reuse-info.png`）；回收站大列表实测 D: 125 项、80 项/页、16 页，翻页与禁用态正确（`gpui-bin-01-scaninfo.png`、`gpui-bin-02-page1.png`、`gpui-bin-04-last.png`）；非管理员与原版 v4.2.0 的 C:/D: 桶与规则对照：D: 可清理 0 B vs 3.0 G（Cache/tmp/__pycache__）、保护 35.2 GB vs 143 G（文档 108 G 含保护项）、待看 716 GB vs 680 G；C: 可清理 0 B vs 30.8 G（深层树节点）、保护 367 GB vs 343 G（`WPF-COMPARISON.md`、`dist/wpf-D-*.txt`、`dist/wpf-C-*.txt`）；1A 阈值实窗（RulesQA：`old-big.bin` 120 MB/最近修改 2026-05-29 → 建议整理；`young-big.bin` 120 MB/2026-09-06、`old-small.bin` 5 MB/2026-05-29、`fresh.txt` 7 B → 待看；侧栏 全部 245 MB / 建议整理 120 MB / 待看 125 MB；建议整理筛选仅 `old-big.bin`、可清理筛选为空；详情原因新文案「至少 180 天未修改且占用达到 100 MB…」；`gpui-rules-08-main.png`、`gpui-rules-09-oldbig-detail.png`、`gpui-rules-10-suggested.png`、`gpui-rules-11-clean.png`） | PASS（原版 HEAD 管理员实盘对照待做；分类规则 1A 已实施、2A/3A 记已知限制；v4.2.0 非管理员对照已完成） | 本地建议批次、`10ecd12`、本批 |
| 白名单 | 原子写入、并发竞争（4 进程压力测试）、损坏保留原文件、覆盖祖先、清空单测 | 写失败保留选择（`gpui-stab13-keep-error.png`、`gpui-stab17-keep-after-sweep.png`）；移除上级目录（`gpui-parity-r3-item.png`、`gpui-parity-r3-removed.png`）；清空二次确认（`gpui-parity-r3-keep-confirm.png`、`gpui-parity-r3-keep-cleared.png`）；清空确认态 Esc 回到清空按钮（`gpui-pf5-05-keep-esc.png`） | PASS | `653a348`、`f522ee7`、本批 |
| AI | 账号/密钥保护/协议/缓存/Token 单测；i18n key 校验 | 中英文 AI 设置与「默认 · 自定义」显示（`gpui-lang2i-*.png`、`gpui-lang2j-*.png`）；范围与证据对照 `AI-EVIDENCE.md`（Rust 当前页单层、枚举前 128 项、不含大小/年龄/计数/产品名/样例名；原版 3~6 层、5000 条、完整证据卡） | 自动化 PASS；范围/证据差异已记录为已知限制；真实服务商验证待做 | AI 批次、`ec8cce1`、本批 |
| 清理 | 检查/执行/取消/混合批/结果不确定/关窗保护/回收站调用 15+ 单测 | 混合批跳过未通过项（`gpui-parity-r1-preview.png`、`gpui-parity-r1-result2.png`）；敏感位置二次确认与 ack（`gpui-parity-r2-preview.png`、`gpui-parity-r2-acked.png`）；英文敏感预览（`gpui-parity-r4-en-preview.png`）；执行中关窗停止并自动关闭（`gpui-stab27-r3b-closing.png`）；键盘确认/完成（`gpui-pf6-07-preview-ready.png`、`gpui-pf6-08-done.png`、`gpui-pf6-09-after-done.png`）；非管理员实盘提醒三行齐备且按原版顺序：文件占用→运行程序→桌面快捷方式（`gpui-rem-03-preview.png`，400 ms 预算加 800 ms 收尾宽限） | PASS（管理员实盘对照待做） | `653a348`、`f522ee7`、本批 |
| 发布 | `check.ps1` 5 步 PASS；`release.ps1` 本地端到端 PASS；UIA strict 15/15、baseline 5/5 | 本地干跑：`dist/release-gpui-v0.1.0/`（zip 4 项：`DashaoHuo.exe`、`LICENSE`、`Lucide-LICENSE.txt`、`README.md`；`SHA256SUMS.txt`）；日志 `dist/release-local-dryrun.log`、`dist/verify/logs/check-*.log`、`dist/verify/a11y/uia-strict.txt` | 自动/本地 PASS；非管理员整机资源对照已完成（Rust 扫描峰值 96–112 MB / 原版 1.15–1.41 GB；CPU 累计 C: 150 vs 210 s、D: 42 vs 66 s；`WPF-COMPARISON.md` §5）。GitHub 工作流未在远端实跑；管理员场景整机性能与正式发布签核待做 | 本批 |

## 表 B：批次记录

| 批次 | 提交 | 验证 | 产物 |
| --- | --- | --- | --- |
| 权限偏好与扫描权限位 | `10ecd12` | 90 lib + 12 bin；clippy/fmt 0；实窗 A/B/不匹配验收 | `DashaoHuo-GPUI-Policy-win-x64` |
| 语言切换与主题扩展位 | `ec8cce1` | 94 lib + 16 bin；clippy/fmt 0；中英双向切换、标题、主题回退 | `DashaoHuo-GPUI-Language-win-x64` |
| 白名单并发与关窗保护 | `653a348` | 96 lib（2 ignored）+ 31 bin；并发压力连跑 4 次无共享冲突；R1/R3 实窗 | `DashaoHuo-GPUI-Stability-win-x64` |
| 清理行为对齐 | `f522ee7` | 105 lib（2 ignored）+ 36 bin；混合批/敏感/白名单/英文实窗 | `DashaoHuo-GPUI-Parity-win-x64` |
| 无障碍与验证/发布基线 | 本批提交 | 105 lib（2 ignored）+ 36 bin；clippy/fmt 0；UIA strict 15/15、baseline 5/5；键盘走查；release 干跑 | `DashaoHuo-GPUI-A11y-win-x64`；`dist/release-gpui-v0.1.0`（exe 31,748,608 bytes；zip 11,766,364 bytes，SHA256 `20879d733b84f39502e07d72f76021881d33eb6184cff9345dafd816f8f3b3cb`） |
| 人工验收辅助与 AI 证据对照 | 本批提交 | `admin-scan-check.ps1 -AllowNonAdmin` 干跑通过（隔离配置生效；冷 81,689 ms / 扫描 62,978 ms / 2,514,463 项 / 跳过 1,935 / 热 1,139 ms / 快照 115 ms；C/D 快照 v2 admin=False 写入隔离目录）；`manual-checklist.md`；`AI-EVIDENCE.md` 对照；README/MIGRATION 校准（范围、字段、缓存、移除「SQLite 扫描库」表述） | `dist/verify/admin/report-latest.{txt,json}`、`cold/warm-scan-info.png`；`rust-ui/AI-EVIDENCE.md`；`rust-ui/verify/admin-scan-check.ps1`、`manual-checklist.md` |
| 非管理员实盘验证（后台更新/回收站大列表/提醒） | 本批提交 | 105 lib（2 ignored）+ 36 bin；clippy/fmt 0；后台 2 线程实测 C: 100.5 s / D: 40 s / 总 141 s；回收站 125 项分页 16 页；提醒三行按原版顺序；非管理员干跑隔离配置 | `DashaoHuo-GPUI-win-x64`（exe 31,815,168 bytes）；`gpui-bg-06/07`、`gpui-bin-01/02/04`、`gpui-rem-03` |
| 非管理员 WPF 对照（耗时/桶/规则） | 本批提交 | 仅文档：C: 冷 62,978 ms（2,514,463 项）/ 单参 44,869 ms（2,514,586 项）；D: 6.9 s（2,163,894 项、跳过 14,715）；原版 v4.2.0 C: 144,957 ms、D: 57.1–75.6 s；D: 桶 0/43.0/716/35.2 GB vs 3.0/—/680/143 GB；C: 桶 0/140 MB/19.3/367 GB vs 30.8/—/317/343 GB；规则差异（通用缓存名、`__pycache__`、含保护项父目录、平铺 vs 树） | `rust-ui/WPF-COMPARISON.md`；证据 `dist/wpf-C-*.txt`、`dist/wpf-D-*.txt`、`dist/wpf-rust-C/D-root.txt`、`dist/gpui-rustwpf-c-01/02.png`、`dist/gpui-rustwpf-01/02.png`、`dist/rust-scan-c/qa.log`、`dist/wpf-c-qa.log`、`dist/wpf-d-filter.log` |
| 整机资源占用对照（CPU/内存，非管理员同机采样） | 本批提交 | 仅文档：C: Rust 70.1 s / 150.4 CPU-s / 峰值 111.6 MB，原版 v4.2.0 148.0 s / 209.5 CPU-s / 1,407.9 MB；D: Rust 10.8 s / 41.5 CPU-s / 105.1 MB（另次 20.1 s / 48.1 CPU-s），原版 57.6 s / 66.1 CPU-s / 1,153.9 MB；原版内存在扫描中近似线性增长且结束后不回落；墙钟时间随后台负载波动，CPU 秒数与内存更稳定 | `rust-ui/WPF-COMPARISON.md` §5；`dist/perf-qa.ps1`、`dist/perf-qa-*.log`、`dist/perf-*.txt`、`dist/perf-*-samples.csv`、`dist/LocalQA-Perf-*` |
| 旧文件阈值 1A（180 天 / 100 MB）与分类规则决定记录 | 本批提交 | 105 lib（2 ignored）+ 36 bin；clippy/fmt 0；仅改规则阈值与原因文案（`rules.rs:469` `_ if old(180) && large(100)`、`lib.en.json` 新 key）；`decision.md`；RulesQA 实窗同表 A 本地建议行 | `DashaoHuo-GPUI-win-x64`（exe 31,815,168 bytes，2026-12-15 10:32:58）；`dist/verify/manual/rules/decision.md`；`gpui-rules-08/09/10/11-*.png` |

## 表 C：`gpui-v0.1.0` 发布门槛

- [x] `check.ps1`：toolchain、fmt、clippy `-D warnings`、测试（105 lib / 2 ignored + 36 bin）、构建全部通过。
- [x] `release.ps1` 本地试跑通过：tag 与 Cargo 版本一致（`gpui-v0.1.0`，`Cargo.toml` 0.1.0）；zip 仅含 exe/README/LICENSE/Lucide 许可（不含 MIGRATION.md）；`SHA256SUMS.txt` 为小写 LF、无 BOM，sha256 已校验；输出目录非空时拒绝覆盖。
- [x] UIA 探针：strict（A11y 包）15/15 PASS；baseline（Parity 旧包）5/5 PASS，证明角色/名称/可调用性来自本批改造。
- [x] 键盘主流程人工走查：Tab/Shift+Tab 聚焦并显示橙色描边；Enter/空格激活；根焦点 ↑/↓ 行光标、Enter 打开、← 返回、F5 刷新、Esc 分层；抽屉焦点落在关闭按钮；按钮被替换后焦点交给替代按钮（清空确认、用途编辑取消、预览确认/完成）；Alt+Enter 打开项目详情；右键菜单键盘触发、拖拽调宽、输入框内回车提交不在本版范围。
- [ ] 管理员权限实盘对照：MFT 扫描结果、首次全盘耗时、后台更新耗时/干扰、清理实盘刷新与提醒对照（需要用户 UAC 协助；按 `rust-ui/verify/manual-checklist.md` §1 执行。非管理员干跑基线：冷启动到主窗 81.7 s、C: 目录扫描 63.0 s、2,514,463 项、跳过 1,935；热启动 1.14 s、快照 115 ms、复用 18）。
- [ ] 真实 AI 服务商（DeepSeek / Gemini 等）连接与批量识别对照（需要密钥与网络）。
- [ ] 多显示器与屏幕阅读器（Narrator）人工验收。
- [x] 分类规则三个待确认决策（久未改动阈值、目录用途提示、白名单父目录交互）已由用户于 2026-12-15 拍板：1A 久未改动 ≥180 天且 ≥100 MB 才归建议整理（已实施）；2A 目录用途提示保持简化、3A 白名单父目录保持现状，均记入已知限制（`MIGRATION.md`、`README.md` 第 62 条、`dist/verify/manual/rules/decision.md`）。
- [ ] 正式发布：在 `main` 上打 `gpui-v0.1.0` 标签并运行 `gpui-release.yml`（或人工 `gh release create`），由用户签核后执行；WPF 的 `v*` 发布流程不受影响。

## 复现与证据位置

- 单元/集成测试：`cd rust-ui; cargo test --locked --release --target x86_64-pc-windows-msvc`（先加载 `dist/rust-env.ps1`；MSVC 与 Windows SDK 路径、`GPUI_FXC_PATH` 见 `check.ps1`）。
- UIA：`rust-ui/verify/uia-probe.ps1 -ExePath <A11y exe>`（strict）与 `-Baseline`（旧包）；`-Attach`、`-InventoryOnly`、`-NoClickFallback` 见脚本头注释。
- 实窗截图与临时夹具：`dist/gpui-*.png`、`dist/LocalQA-*`（均不入库；`dist/release-gpui-v0.1.0/`、`dist/verify/` 同样不入库）。
- 本轮 A11y 包：`dist/DashaoHuo-GPUI-A11y-win-x64`（`package.ps1 -A11y`；历史包 `-Policy` / `-Language` / `-Stability` / `-Parity` 保留在 `dist/`）。
- 分类规则决定与 1A 实窗：`dist/verify/manual/rules/decision.md`（决定/实施/未做）；`gpui-rules-08-main.png`、`gpui-rules-09-oldbig-detail.png`、`gpui-rules-10-suggested.png`、`gpui-rules-11-clean.png`；夹具 `D:\RulesQA`、隔离配置 `dist/LocalQA-Rules/Config`（临时，可清理）；打包产物 `dist/DashaoHuo-GPUI-win-x64`（exe 31,815,168 bytes）。
