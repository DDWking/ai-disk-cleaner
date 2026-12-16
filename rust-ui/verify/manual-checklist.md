# 人工验收核对清单

配合 [VERIFICATION.md](VERIFICATION.md) 表 C 中尚未勾选的项使用：管理员实盘对照、真实 AI 服务商、多显示器、Narrator、分类三决策、正式发布签核。每完成一项，把截图/报告/命令输出放进 `dist/verify/manual/<主题>/`（**不提交**），再在 `VERIFICATION.md` 对应行补上日期、结论与证据文件名。

约定：

- Rust 便携包：`dist/DashaoHuo-GPUI-win-x64/DashaoHuo.exe`（`release.ps1` 的产物）；无障碍验收包：`dist/DashaoHuo-GPUI-A11y-win-x64/DashaoHuo.exe`。WPF 对照包：`dist/verified-v4.2.0/portable/AiDiskCleaner.exe`（v4.2.0 发布版，非管理员也可用 `--no-elevate` 运行，已用于 `WPF-COMPARISON.md` 的基线）；HEAD 源码构建（`dist/DashaoHuo-Motion-win-x64/AiDiskCleaner.exe` 等）会自行请求 UAC，且非管理员带 `--no-elevate` 直接退出，只能在管理员会话中运行。
- 用隔离配置目录，避免改动真实 `%APPDATA%\DashaoHuo`：

  ```powershell
  $env:DASHAOHUO_CONFIG_DIR = (Join-Path $PWD 'dist\verify\manual\example\config')
  ```

- 不要提交日志、截图、密钥、含个人路径的配置到仓库；截图里的密钥/路径注意打码。

## 1. 管理员权限实盘对照（MFT、首次耗时、后台更新、清理刷新/提醒）

### 1.1 冷启动 / 热启动计时与快照头

在管理员 PowerShell 中运行（非管理员启动会自动弹一次 UAC，被取消时退出码 3；`-AllowNonAdmin` 只用于演练脚本机制，结果无效）：

```powershell
pwsh -NoProfile -ExecutionPolicy Bypass -File rust-ui/verify/admin-scan-check.ps1
```

脚本做四件事：清空隔离配置目录 → 无参数启动（扫描固定盘）并计到**主窗口**出现 → 打开「扫描信息」抽屉截图、读取 `rust-index\*.bin` 文件头（格式版本、admin 位、扫描时间、目录数）→ 关闭后再次启动测快照复用。产物在 `dist/verify/admin/`：`report-latest.json`、`report-latest.txt`、`cold-main.png`、`cold-scan-info.png`、`warm-main.png`、`warm-scan-info.png`。

注意：扫描信息里的文字（扫描方式/耗时/项数等）不暴露给 UI Automation，脚本只能截屏；请从 `*-scan-info.png` 读取数字填入表 1。脚本以 `Set-Content -Encoding UTF8` 写快照头信息，`admin` 应为 `True`、`version` 为 4。首次运行会因 v3 到 v4 的快照升级重新建立索引。

非管理员干跑基线（`-AllowNonAdmin`，2026-12-15，旧版本结果，仅验证脚本与配置隔离，不代表本版性能）：隔离配置生效（白名单 0，快照写入隔离目录）；冷启动到主窗 81,689 ms，C: 目录扫描 62,978 ms、2,514,463 项、跳过或不可读 1,935，快照 `C.bin` v2 admin=False dirs=249,999；热启动到主窗 1,139 ms，磁盘快照 115 ms、复用子目录 18。证据：`dist/verify/admin/report-latest.txt` 与 `*-scan-info.png`。

| 项目 | 冷启动（无快照） | 热启动（复用快照） | 备注 |
| --- | --- | --- | --- |
| 启动到主窗口出现（ms，脚本报告） |  |  |  |
| 扫描方式（`cold-scan-info.png` / `warm-scan-info.png`） |  |  | 管理员下 C: 应为「NTFS 快速扫描」，热启动为「磁盘快照」 |
| 扫描耗时 |  |  |  |
| 扫描项数 |  |  |  |
| 跳过或不可读 |  |  |  |
| 复用子目录 |  |  |  |
| 当前权限 |  |  | 应为「管理员」 |
| 快照文件（name / version / admin / dirs / bytes） |  |  | 来自 `report-latest.txt` |

### 1.2 与 WPF 原版对照

非管理员下与原版 v4.2.0 的对照已经完成：耗时、C:/D: 桶、规则差异与证据见 [`WPF-COMPARISON.md`](../WPF-COMPARISON.md)。管理员会话需要补的是**原版 HEAD** 的实盘对照（v4.2.0 没有「建议整理」桶，且原版 HEAD 非管理员无法运行）：

1. 在管理员 PowerShell 中运行（非管理员启动会自动弹一次 UAC；`-AllowNonAdmin` 只用于演练失败提示，结果无效）：

   ```powershell
   pwsh -NoProfile -ExecutionPolicy Bypass -File rust-ui/verify/admin-wpf-check.ps1
   ```

   脚本默认用干净 HEAD 构建 `dist/DashaoHuo-HEAD-win-x64/AiDiskCleaner.exe`（188,159,427 bytes，2026-12-15 从 `e8cc64d` 构建，WPF 源码与 `c581b84` 相同，sha256 `8CC916095017CBD31E1870891A4A3F1C84C69BBE08A70F8E68037FEF9AAD04A3`）；`dist/DashaoHuo-Motion-*` 是含未提交 WPF 改动的工作树构建，只作后备。也可用 `-ExePath` 指定别的构建。脚本以隔离配置（`dist/verify/manual/admin/wpf-config`，与 Rust 的 `dist/verify/admin/config` 分开）启动 WPF HEAD：计到主窗口出现的时间 → 等 C: 首次扫描结束并转储 UIA 树、截图 → 点 `D:` 驱动按钮 → 等第二次扫描结束并转储。产物在 `dist/verify/manual/admin/`：`wpf-report-latest.json`、`wpf-report-latest.txt`、`wpf-C-uia.txt`、`wpf-D-uia.txt`、`wpf-C.png`、`wpf-D.png`。主窗口未出现时（例如非管理员运行），报告会写明退出码，脚本以退出码 2 结束。

   重建干净 HEAD 基线（worktree 已存在则跳过 `git worktree add`；本机 PATH 上的 `dotnet` 没有 SDK，要用 `~/.dotnet` 的 SDK）：

   ```powershell
   git worktree add --detach dist/wpf-head-src e8cc64d
   & "$env:USERPROFILE\.dotnet\dotnet.exe" publish dist/wpf-head-src/src/AiDiskCleaner/AiDiskCleaner.csproj -c Release -r win-x64 --self-contained true -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:DebugType=None -p:DebugSymbols=false -o dist/DashaoHuo-HEAD-win-x64
   ```

2. 对照要点：
   - C: 总大小、顶层/几个常见目录（如 `C:\Users\<你>`、`C:\Program Files`、`C:\Windows\System32`）的项数与大小是否在合理范围；MFT 与目录遍历在重解析点/跳过规则上允许有差异，但应能解释。
   - 「跳过或不可读」的数值与原因（受保护系统目录、云占位、链接等）。
   - 扫描期间启动窗是否可响应「停止扫描」/关闭。
3. 把差异（数值、目录、原因）记录在 `dist/verify/manual/admin/diff.md`。

### 1.3 后台快照更新耗时与干扰

1. 在设置抽屉确认「后台更新磁盘快照」为开启（首次启动会开始后台更新；也可关闭再开启触发新一轮）。
2. 观察设置面板的更新状态（「等待更新 N 个磁盘快照」→「正在更新…」→「已更新 N 个磁盘快照」，失败/跳过会附在文案里），记录开始/结束时间与用时；同时滚动列表、切换筛选、打开详情，确认主窗口不卡顿。
3. 观察 `rust-index\*.bin` 的 mtime/scanTime 是否随更新刷新；以及后台更新取消/关闭开关后的状态。
4. 记录到 `dist/verify/manual/admin/background.md`（开始/结束时间、用时、是否卡顿、快照 mtime 前后）。非管理员基线（已测，见 `VERIFICATION.md` 表 A）：每盘 2 个后台线程，C:（约 250 万项）约 100.5 s、D: 约 40 s、总约 141 s；更新期间设置可打开、可停止。管理员环境用于对照 MFT 结果与干扰。

### 1.4 清理实盘刷新与提醒对照

1. 选一个真实小目录（几 MB、可还原），里面混合普通项与「待看」项；Rust 与 WPF 各做一遍清理预览→确认→完成。
2. 核对：提醒文案出现的时机与顺序（Rust 在预览面板中先展示提醒，按文件占用→运行程序→桌面快捷方式分批补齐，最多约 1.2 秒，桌面快捷方式很多时可能只显示先返回的部分；WPF 在确认弹窗内展示并在点确认时检查）；确认后列表、父目录大小、本盘回收站统计是否刷新；大致耗时。
3. 结论：是否接受 `MIGRATION.md` 已知限制里的差异（提醒展示位置/顺序），或需要另开批次对齐；记录到 `dist/verify/manual/admin/cleanup.md`。

**回填**：`VERIFICATION.md` 表 C「管理员权限实盘对照」；表 A 的扫描、缓存、清理行。

## 2. 真实 AI 服务商连接与批量识别

需要你自己的 DeepSeek / Gemini 等密钥与网络。不要截图或提交完整密钥。

1. 用隔离配置启动 Rust 包，打开「AI 用途识别」→「AI 服务设置」：填写服务商、协议、地址、模型、密钥，保存并启用。
2. 在盘根、子目录、折叠分组、分类筛选和无匹配搜索下检查「全盘识别」均显示同一盘根。点击「识别用途与建议」，确认其他分支中符合条件的目录也会被识别；检查「重新识别」的范围一致。记录连接成功/失败文案、耗时、识别条目数、本次/累计 Token 统计；再测一次无效密钥、断网/错误地址、取消运行、重试，观察提示与状态恢复。
3. 切换语言后检查 AI 状态/识别结果文案是否跟随（已做重载；如实记录）。
4. 测试超过 120 个候选、识别中切到其他磁盘再返回、停止后换到原盘其他目录再启动。确认任务、结果和 Token 统计归属启动盘。确认高置信结果不二次请求；有新证据的未知大目录最多补查一轮；保护、白名单及人工纠正不被覆盖。
5. 记录到 `dist/verify/manual/ai/report.md`（服务商/模型、用例、结果、截图文件名，密钥打码）。

**回填**：`VERIFICATION.md` 表 C「真实 AI 服务商」；表 A 的 AI 行。

## 3. 多显示器

至少两台显示器（不同分辨率/缩放更好）。

1. 跨屏与记忆：把主窗拖到副屏，调整尺寸/最大化/还原，关闭重开 → 应回到副屏原位置与尺寸；再试抽屉宽度记忆（`rust-window.json` 位于配置目录）。
2. 布局变化：拔掉副屏（或改主屏/分辨率）后重开 → 窗口应回退到主屏居中，不出现屏幕外窗口；恢复副屏后若显示器 UUID 一致，原位置应恢复（见 `placement.rs` 的 `fit`/`restore` 与单测）。
3. 混合 DPI（如 100% + 150%）：跨屏拖动、打开抽屉/菜单、滚动列表，文字与控件不应错位或截断；检查「扫描信息」抽屉与预览列表。
4. 记录显示器布局（`Get-CimInstance Win32_VideoController`、显示设置截图）与 `multi-*.png` 到 `dist/verify/manual/multi/`。

**回填**：`VERIFICATION.md` 表 C「多显示器与屏幕阅读器」。

## 4. 屏幕阅读器（Narrator）人工验收

启动 Narrator（Win+Ctrl+Enter）走主流程：Tab 到侧栏筛选、磁盘标签、搜索、重新扫描/停止、返回、检查/重复、行操作、设置齿轮、AI、白名单、扫描信息；Enter/空格激活；检查行 CheckBox 状态；预览/结果/完成；Esc 分层关闭。

- 已实现：AccessKit 角色/名称/状态，`uia-probe.ps1` strict 15/15（Button/CheckBox/TabItem/Edit/Invoke/Toggle/SelectionItem，含设置抽屉 Invoke 开关）。
- 已知限制：静态说明文字/状态栏/扫描信息数值不进入 UIA 树，Narrator 不会自动朗读；无实时播报（aria-live）；无高对比度主题；右键菜单无键盘触发；输入框内回车提交未做（`MIGRATION.md` 已知限制）。
- 验收重点：所有交互控件可到达、有可读名称、可操作；键盘焦点可见（橙色描边）。把每个问题记为「阻断/非阻断」并记录到 `dist/verify/manual/a11y/narrator.md`。

**回填**：`VERIFICATION.md` 表 C「多显示器与屏幕阅读器」。

## 5. 分类规则三决策（已拍板：1A / 2A / 3A）

2026-12-15 用户拍板 **1A / 2A / 3A**：1A 已实施（`rules.rs` 通用旧文件阈值改为 ≥180 天且 ≥100 MB，同步文案/测试/文档）；2A、3A 保持现状、仅记入 `MIGRATION.md` 已知限制。记录见 `dist/verify/manual/rules/decision.md`。

| # | 决策点 | 现状（拍板前） | 可选方案 | 你的决定 |
| --- | --- | --- | --- | --- |
| 1 | 久未改动阈值 | Rust 通用旧文件 365 天、无大小门槛；另有 180 天/1 GB 大视频、90 天/256 MB 旧镜像压缩包、30 天未完成下载、下载目录 90 天/8 MB 安装包。WPF 为 1 年且 500 MB | A. 放宽到 180 天 / 100 MB（旧讨论提案，推荐）；B. 保持 365 天；C. 对齐 WPF 1 年 + 500 MB | **1A**（已实施，2026-12-15） |
| 2 | 目录用途提示 | Rust 仅目录名/容量/类型规则 + 文件级阈值；WPF 有目录级 hint 引擎（同名解压目录、疑似下载副本、旧压缩包/镜像/大视频、30 天未完成下载、开发依赖、多版本并存） | A. 保持简化并记为已知限制（推荐）；B. 移植完整 hint 引擎（后续批次） | **2A**（保持简化并记为已知限制） |
| 3 | 白名单父目录语义 | Rust：含白名单子项的父目录仍显示建议整理，但不能整体勾选回收；WPF：`CanSuggest` 排除白名单/保护，不出建议 | A. 保持现状（推荐）；B. 含白名单子项改为显示建议整理；C. 对齐 WPF 不出建议 | **3A**（保持现状） |

拍板后：在 `dist/verify/manual/rules/decision.md` 记录，按决定改 `rules.rs`/测试/README/MIGRATION，重跑 `check.ps1` 与实窗抽查后提交。**回填**：`VERIFICATION.md` 表 C 对应项。

## 6. 正式发布签核（`gpui-v0.1.0`）

前置：表 C 其余项已完成或在 VERIFICATION 中明确记录为已知限制；工作区只剩不相关的 WPF 遗留改动；版本号保持 `rust-ui/Cargo.toml` 的 0.1.0（tag 必须一致）。

```powershell
pwsh -NoProfile -File rust-ui/check.ps1
pwsh -NoProfile -File rust-ui/release.ps1
pwsh -NoProfile -File rust-ui/verify/uia-probe.ps1 -ExePath dist/DashaoHuo-GPUI-A11y-win-x64/DashaoHuo.exe
Get-FileHash dist/release-gpui-v0.1.0/DashaoHuo-GPUI-v0.1.0-win-x64-portable.zip -Algorithm SHA256
```

- 自动：在 `main` 上打标签并推送 → `.github/workflows/gpui-release.yml` 会校验 tag 与 Cargo 版本、tag 是 origin/main 祖先，运行 `check.ps1` → `release.ps1 -SkipChecks` → 上传 artifact → `gh release create --verify-tag --prerelease`：

  ```powershell
  git tag -a gpui-v0.1.0 -m "DashaoHuo GPUI migration preview 0.1.0"
  git push origin gpui-v0.1.0
  ```

- 手动（工作流未在远端实跑时的兜底）：把 zip 与 `SHA256SUMS.txt` 用 `gh release create gpui-v0.1.0 --prerelease --title "大扫货 GPUI 迁移预览 0.1.0" dist/release-gpui-v0.1.0/DashaoHuo-GPUI-v0.1.0-win-x64-portable.zip dist/release-gpui-v0.1.0/SHA256SUMS.txt` 发布。
- 不要改动 WPF 的 `v*` 标签与 `release.yml`；发布后用下载的 zip 校验 SHA256、解压运行 `DashaoHuo.exe --sample 100k --no-elevate` 做冒烟。

| 签核项 | 结果 / 证据 | 日期 | 签核人 |
| --- | --- | --- | --- |
| check.ps1 五步 PASS |  |  |  |
| release.ps1 产物与 SHA256 |  |  |  |
| UIA strict 探针 PASS |  |  |  |
| 管理员实盘对照 |  |  |  |
| 真实 AI 服务商 |  |  |  |
| 多显示器 / Narrator |  |  |  |
| 分类三决策 |  |  |  |
| tag 与发布页 |  |  |  |

**回填**：`VERIFICATION.md` 表 C「正式发布」；表 A 的发布行。

## 7. 证据归档

- 目录：`dist/verify/manual/<admin|ai|multi|a11y|rules|release>/`；脚本产物默认在 `dist/verify/admin/`。
- 所有 `dist/` 内容不入库；`VERIFICATION.md` 只写文件名、命令、数值与结论。
- 相关文档：[AI-EVIDENCE.md](AI-EVIDENCE.md)、[VERIFICATION.md](VERIFICATION.md)、[MIGRATION.md](MIGRATION.md)、[README.md](README.md)。
