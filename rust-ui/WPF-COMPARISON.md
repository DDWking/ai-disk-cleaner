# 与原版 WPF 的实盘对照（非管理员）

2026-12-15，同一台机器、同一用户、同一 C: / D: 内容，在非管理员会话中对照 Rust 版与原版 WPF 的首次全盘扫描耗时、当前层项目与清理建议桶，以及扫描期间的 CPU 与内存占用。证据全部保存在本机 `dist/`（已被 git 忽略），本文记录数值、结论与复现入口。

- Rust：`dist/DashaoHuo-GPUI-win-x64/DashaoHuo.exe`（31,815,168 bytes，含后台刷新与提醒修复），隔离配置目录，无旧快照。
- 原版：`dist/verified-v4.2.0/portable/AiDiskCleaner.exe`（FileVersion 4.2.0，对应 git `93fee71` 的 v4.2.0 发布版），隔离配置目录，无旧配置。

## 1. 方法与限制

- **原版工作区 HEAD 无法在非管理员下实盘运行**：`src/AiDiskCleaner/App.xaml.cs:63-70` 在非管理员启动时请求提权并退出，带 `--no-elevate` 也会直接退出。本会话没有管理员权限，也无法自动点 UAC，因此「原版实盘」只能用 v4.2.0；HEAD 的规则用源码核对（`Models/OrganizeNode.cs`、`Services/ProtectedPaths.cs`、`Services/FolderDeleteGuard.cs` 等）。管理员下对 HEAD 的实盘对照仍待做（`verify/manual-checklist.md` §1）。
- **视图模型不同**：原版是树视图，`Services/FolderOrganize.cs:65` 的 `MaxRoots=40` 只把最大的 40 个根/入口节点放进初始树，深层节点按需展开或按预算物化；Rust 是当前目录的平铺列表，显示当前层全部项目（25 行/页）。因此根层项目数不能直接比较，本文对照的是「桶」、根层内容和规则。
- **桶的统计口径不同**：原版侧栏按树节点聚合，数值可重叠（C: 30.8 + 317 + 343 > 386 G）；Rust 按当前层各项的建议互斥合计（C: 0 + 0.14 + 19.3 + 367 ≈ 386 GB）。
- **版本差异**：v4.2.0 没有「建议整理」桶（原版实际只有 可清理 / 待看 / 保护 / 含保护项 等标记）；Rust 的「建议整理」对应 HEAD 新模型里的「建议整理」建议。
- 扫描方式：两者在非管理员下都是用户态目录遍历；Rust 的 MFT 快速扫描需要管理员（当前显示「快扫未启用」）。耗时取整机同条件下的观测值，只作数量级对照。

## 2. 首次全盘遍历耗时

| 场景 | Rust GPUI | 原版 WPF v4.2.0 |
| --- | --- | --- |
| C: 冷扫描（无快照） | 默认无参数启动（先扫全部固定盘）：到主窗 81,689 ms；C: 目录扫描 62,978 ms，2,514,463 项，跳过或不可读 1,935 | 小启动窗约 2.5 s；C: 扫描 144,957 ms；扫描结束即进入工作区 |
| C: 冷扫描（单参数 `--no-elevate C:\`） | 主窗 1,018 ms；扫描 44,869 ms，2,514,586 项，跳过或不可读 1,935（可能受到前次扫描的文件系统缓存影响） | —（原版没有按单目录直达的启动方式） |
| C: 热启动（复用快照） | 到主窗 1,139 ms；磁盘快照 115 ms，复用子目录 18 | 未测（v4.2.0 每次启动重新扫描） |
| D: 冷扫描（切盘/直达） | 6,903 ms，2,163,894 项，跳过或不可读 14,715，当前层 193 项 | 57.1 s（`wpf-drive-d.log`）/ 75.6 s（`wpf-d-filter.log`，切盘后） |

说明：

- 两边的「项数」定义不同：Rust「扫描项数」含目录和文件（C: 2,514,463），原版进度计数为「个文件」（约 2.1M），不能直接相减，只用于耗时对照。
- 原版 D: 两次相差约 18.5 s（57.1 s vs 75.6 s），受系统缓存与后台活动影响；Rust 的 6.9 s 与 C: 的 44.9 s 同样有缓存因素，不宜当作稳定基准。
- 默认冷启动的交互不同：Rust 无参数启动先显示启动扫描窗，逐盘扫描完成后才进入主窗（C: 约 63 s + D: 约 7 s，共约 82 s）；带单个文件夹参数时直接进入主窗、只扫指定盘。原版 v4.2.0 先开小启动窗（约 2.5 s），当前盘扫完进入工作区（C: 约 145 s），切到 D: 另行扫描（57–76 s）。
- 在这台机器上 Rust 两个盘都比 v4.2.0 快（C: 约 63 s vs 145 s；D: 约 7 s vs 57–76 s）；管理员下 Rust 的 MFT 快速扫描预计更快，待实盘确认（`manual-checklist.md` §1）。

## 3. 当前层项目与清理建议桶

### 3.1 D:\

| 指标 | Rust GPUI（当前层 193 项） | 原版 WPF v4.2.0（树视图） |
| --- | --- | --- |
| 全部 | 794 GB / 193 项（190 目录 + 3 文件） | 794 G / 40 项（`目录树 40 项 · 746 G`，首屏 18 个可见行） |
| 可清理 | 0 B | 3.0 G / 3 项（Cache、tmp、__pycache__，均为树中深层节点） |
| 建议整理 | 43.0 GB | 无此桶 |
| 待看 | 716 GB | 680 G / 159 项 |
| 保护 | 35.2 GB（$RECYCLE.BIN 35.0 GB） | 143 G / 2 项（文档 108 G「含保护项」、$RECYCLE.BIN 35 G） |

- **根层视图**：Rust 按大小降序列出数据盘全部 193 项，原版首屏可见 18 行。
- **可清理差异**：原版把树里深层的 Cache / tmp / __pycache__ 汇总为 D:\ 的 3.0 G；Rust 当前层没有这些目录，且通用缓存名（cache/temp/tmp/logs 等）在 Rust 归「建议整理」而非「可清理」（见 §4）。这是保守的有意差异。
- **保护差异**：原版把含受保护子项的「文档」也放进保护桶；Rust 的「文档」按自身建议归「待看」，但选中后预检会遍历全部后代，遇到受保护内容会整项拒绝（`preflight.rs` 的 inspect/probe），不会误删；桶归属不同。
- Rust 用途分类（当前层）：游戏娱乐 302 GB、影音动漫 122 GB、下载与安装包 1.3 GB、开发与工具 16.1 GB、文档与资料 113 GB、未归类 239 GB。

### 3.2 C:\

| 指标 | Rust GPUI（当前层 24 项） | 原版 WPF v4.2.0（树视图） |
| --- | --- | --- |
| 全部 | 386 GB / 24 项（含 pagefile.sys、hiberfil.sys、swapfile.sys 等根级文件） | 386 G / 21 项（`目录树 21 项 · 362 G`，首屏 20 行） |
| 可清理 | 0 B | 30.8 G / 191 项（深层树节点：cache、DXCache、npm-cache、Cache、Temp、Caches、GLCache、Logs、Crashpad…） |
| 建议整理 | 140 MB | 无此桶 |
| 待看 | 19.3 GB | 317 G / 847 项 |
| 保护 | 367 GB | 343 G / 9 项（Users 下的用户目录、Program Files、Windows、Program Files (x86)、ProgramData「含保护项」；$Recycle.Bin、Recovery、PerfLogs、System Volume Information 为「保护」） |

- **根层视图**：Rust 在系统盘根目录列出 24 项，包含根级系统文件；原版首屏 20 行含树展开节点，不列根级系统文件。
- **可清理差异**：原版的 30.8 G 全部来自 AppData/Windows 等深层缓存（树节点被提上来）；Rust 只看当前层，大容器目录按其自身建议归桶（Windows 等受保护），进入子目录后才显示其中的缓存目录。Rust 当前层没有可清理项目。
- **保护差异**：Rust 把 Windows、Users、Program Files、Program Files (x86)、ProgramData、$Recycle.Bin、Recovery、PerfLogs、System Volume Information 以及根级系统文件（pagefile.sys 等）都归保护，合计 367 GB；原版 343 G / 9 项的覆盖范围相近。两者都不会允许清理这些位置。
- **用途分类**：Rust 当前层为 游戏娱乐 12.8 GB、影音动漫 140 MB、下载与安装包 0 B、开发与工具 408 MB、文档与资料 19.4 KB、未归类 373 GB（Windows、Users、Program Files 等大容器自身的用途多为未归类）。原版用途分类按树节点计数（游戏娱乐 35、影音动漫 17、下载与安装包 16、开发与工具 89、文档与资料 4、未归类 17），口径不同，不做逐项比较。

## 4. 规则差异（源码级）

| 场景 | 原版 WPF | Rust | 说明 |
| --- | --- | --- | --- |
| 通用缓存/临时目录名 `cache`、`caches`、`temp`、`tmp`、`logs` | HEAD `OrganizeNode.cs` 的 `SafeCacheDirNames` → 可清理（`IsCacheDiscovery` 时为待考虑）；v4.2.0 同样把 Cache/tmp 归可清理 | `rules.rs` → 建议整理（「仅目录名与缓存或日志匹配，请核对具体内容，优先在所属软件内清理。」） | Rust 有意保守：仅凭目录名不直接判「可清理」 |
| `__pycache__` 等开发缓存 | v4.2.0 把 `D:\\__pycache__` 归可清理；HEAD 把 `__pycache__` 列入 `CautionDirNames` → 待考虑 | `rules.rs` → 可清理（与 `.pytest_cache` 等一起，开发与工具） | 介于两版之间；保留现状，见 `MIGRATION.md` 已知限制 |
| 含受保护子项的上层目录 | 作为「含保护项」并入保护桶（原版另有 `IncludeParents` 的勾选保护） | 按自身建议归桶；选中/预检时遍历全部后代，受保护即整项拒绝；白名单由 `KeepList::covers` 覆盖自身、后代和祖先 | 安全边界一致，只是桶归属与展示不同 |
| 通用久未改动文件 | 1 年且 ≥500 MB → 待考虑/建议 | 决定 1A（2026-12-15）：≥180 天且 ≥100 MB → 建议整理；其余按默认待看 | 用户拍板的折中阈值，比原版更早提示、比原 Rust（365 天无大小门槛）更聚焦大文件 |
| 根层项目数量 | 树视图 40 节点预算，深层按需 | 当前层平铺全部项目 | 架构差异，不要求逐项一致 |
| 可清理桶口径 | 树节点聚合，数值可重叠 | 当前层各项建议互斥合计 | 两侧桶数值不可直接相加比较 |

## 5. 整机资源占用（同时段采样）

2026-12-15 09:27–09:33 依次运行（`dist/perf-qa.ps1`，每 200 ms 采样进程 `WorkingSet64` / `PrivateMemorySize64` / `TotalProcessorTime` / 句柄 / 线程；扫描完成由 UIA 判定：Rust 的「重新扫描/停止」按钮、原版的「停止」按钮消失且行出现；完成后继续采样 3 s 取空闲值）。该时段系统自身有负载（CPU 平均约 26%，DSH 等进程），墙钟耗时比 §2 偏长，CPU 秒数与内存占用基本不受调度影响。C: 原版用默认启动；D: 原版在启动后用 UIA 调用 D: 标签（约 2.5 s 时）切盘。

| 指标 | Rust C: | 原版 WPF C: | Rust D: | 原版 WPF D: |
| --- | --- | --- | --- | --- |
| 主窗出现 | 790 ms | 小启动窗 2,590 ms | 1,043 ms | 小启动窗 1,613 ms（2,469 ms 切 D:） |
| 扫描完成 | 70,062 ms | 148,005 ms | 10,795 ms（另一次 20,110 ms） | 57,626 ms |
| 进程 CPU 累计（到扫描完成） | 150.4 s（约 2.1 核） | 209.5 s（约 1.4 核） | 41.5 s（另一次 48.1 s） | 66.1 s（约 1.2 核） |
| 扫描期峰值工作集 | 111.6 MB | 1,407.9 MB | 105.1 MB | 1,153.9 MB |
| 扫描期峰值私有内存 | 129.6 MB | 1,369.0 MB | 115.3 MB | 1,091.5 MB |
| 扫描后空闲工作集 / 私有 | 106.0 / 116.5 MB | 1,408.2 / 1,369.2 MB | 93.7 / 103.5 MB | 1,154.0 / 1,091.5 MB |
| 线程 / 句柄 | 64 / 622 | 21 / 755 | 67 / 624 | 25 / 788 |

- **内存**：Rust 全程在约 80–130 MB；原版 v4.2.0 在扫描过程中近似线性增长（C: 从启动时的 23 MB 涨到 1.41 GB，D: 涨到 1.15 GB），扫描结束后不回落，约为 Rust 的 10–12 倍。两者都是整机可感知的差异，低内存机器上原版更容易触发换页。
- **CPU**：Rust 累计 CPU 时间更少（C: 150 s vs 210 s，D: 42 s vs 66 s），且扫描并行度更高（平均约 2.1 / 3.8 核，原版约 1.4 / 1.2 核），所以墙钟更快。
- **波动**：同一台机器上有其它后台活动时墙钟时间波动明显（Rust D: 6.9 s / 10.8 s / 20.1 s，Rust C: 44.9 s / 63.0 s / 70.1 s）；原版 C: 145–148 s、D: 57.1–75.6 s 相对稳定。CPU 秒数（Rust D: 41.5–48.1 s）与峰值内存是更稳定的对照量。
- **限制**：采样间隔 200 ms，峰值可能略低于真实瞬时峰值；非管理员、原版 v4.2.0（无「建议整理」）、同一台机器；管理员下 Rust MFT 快扫的内存/CPU 未测。

## 6. 证据与复现

- Rust D:：`dist/rust-scan-qa.log`、`dist/gpui-rustwpf-01-root.png`、`dist/gpui-rustwpf-02-scan.png`、`dist/wpf-rust-D-root.txt`、`dist/wpf-rust-D-scan.txt`
- Rust C:：`dist/rust-scan-c.log`、`dist/gpui-rustwpf-c-01-root.png`、`dist/gpui-rustwpf-c-02-scan.png`、`dist/wpf-rust-C-root.txt`、`dist/wpf-rust-C-scan.txt`
- 原版 D:：`dist/wpf-drive-d.log`、`dist/wpf-d-filter.log`、`dist/wpf-D-root.txt`、`dist/wpf-D-可清理.txt`、`dist/wpf-D-待看.txt`、`dist/wpf-D-保护.txt`
- 原版 C:：`dist/wpf-c-qa.log`、`dist/wpf-c-filter.log`、`dist/wpf-C-root.txt`、`dist/wpf-C-可清理.txt`、`dist/wpf-C-待看.txt`、`dist/wpf-C-保护.txt`
- 管理员干跑基线（非管理员 `-AllowNonAdmin`）：`dist/verify/admin/report-latest.txt`、`cold-scan-info.png`、`warm-scan-info.png`
- 整机资源占用（§5）：`dist/perf-qa.ps1`（`-Mode rust-c|rust-d|wpf-c|wpf-d`）、日志 `dist/perf-qa-*.log`、汇总 `dist/perf-*.txt`、采样 `dist/perf-*-samples.csv`、隔离配置 `dist/LocalQA-Perf-*`
- 复现脚本：`dist/rust-scan-qa.ps1`（D:）、`dist/rust-scan-c.ps1`（C:）、`dist/wpf-c-qa.ps1`、`dist/wpf-c-filter.ps1`、`dist/wpf-d-filter.ps1`、`dist/wpf-qa.ps1`。均使用隔离的 `DASHAOHUO_CONFIG_DIR`，不改动真实配置；原版以 `--no-elevate` 启动；Rust 用 `--no-elevate`。

管理员会话下对原版 HEAD 的逐项对照（MFT 扫描、桶与规则、清理刷新与提醒）仍按 `verify/manual-checklist.md` §1 执行，完成后在此补一节并更新 `VERIFICATION.md` 表 A/C。
