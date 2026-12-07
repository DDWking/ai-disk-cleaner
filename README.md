# 大扫货（AiDiskCleaner）v4.0.0

Windows 本地磁盘空间分析、清理与软件卸载工具。本地规则先识别候选项，可选使用自备模型分析；最终勾选与清理由用户确认。

## 清理与保护

- **默认移入 Windows 回收站**：T1/T2 清理卡片与目录树手动清理统一使用 `IFileOperation` + `FOFX_RECYCLEONDELETE`。无法回收时停止并报告失败，不会静默转为永久删除。
- **零预选**：清理候选项、目录节点与卸载残留默认不勾选。确认弹窗提供“跳过回收站直接永久删除（仅当文件过大超出回收站上限时使用）”，每次打开均重置为未勾选；主动勾选后才执行不可从回收站恢复的永久删除。
- **实时子树保护**：`LiveTreeProtectionFence`、`ExecutionPathFence` 与 `RetainedPathHandle` 配合，在句柄固定路径的同时重新核对实时子树规则、应用锚点与用户 Keep。清理卡片和目录树操作均检查扫描后新增的受保护资产；路径身份变化、重解析点或无法安全核对时拒绝执行。
- **本地应用保护**：通过 Registry、Processes、Services、开始菜单/桌面 `.lnk` 和 `System32\Tasks` 等 OS 锚点识别已安装及便携应用，在本机参与保护判断。
- **软件卸载**：集成 [Bulk Crap Uninstaller](https://github.com/Klocman/Bulk-Crap-Uninstaller) 的 `UninstallTools` 引擎，调用软件卸载程序；卸载残留由用户另行选择、确认处理。

## 扫描与使用流程

1. 以管理员身份启动并选择磁盘。NTFS 整卷读取 `$MFT`，进度显示“磁盘文件索引”；整卷扫描仅非 NTFS 卷（如 FAT32/exFAT）使用内部目录扫描，NTFS 索引读取失败会报错。
2. 查看本地规则结果和目录树；按需点击“AI 深度分析”。通过“影响说明”和“查看判断依据”检查清理建议，在“已保留”中查看保留项。
3. 手动勾选后点击“移入回收站”，核对确认弹窗。目录树同样提供“移入回收站”；“软件卸载”页面处理应用卸载。

`app.manifest` 声明 `requireAdministrator`，正常启动请求 UAC 提权；若通过非提权宿主启动，界面显示阻断式“需要管理员权限运行”，必须提权重启才能扫描和分析。

## AI 与隐私

AI 分析只使用目录/文件元数据，不读取待分析文件正文，也不提供 `sample_safe_content` 工具。发往模型的磁盘元数据经 `OutboundSanitizer` 处理：脱敏用户名、用户路径、密钥、令牌、邮箱、IP、电话，并清理提示词分隔符和隐藏控制字符。本地 OS 锚点采集会解析快捷方式和计划任务以获取应用关联信息；这些文件的字节不会发送给模型。

全盘分析由 `DiskPartitionPlanner` 规划分区，`FastDiskAiAnalyzer` 分批研判，`BatchedRedTeamReviewer` 复核，`LlmRateGate` 统一控制模型请求并发与限流。未配置模型时仍可使用本地扫描、规则清理、目录树和软件卸载。

模型设置直接选择一个协议：`OpenAI Chat Completions`、`OpenAI Responses`、`Anthropic Messages` 或 `Gemini`。六个一键预设为 `DeepSeek`、`OpenAI`、`Anthropic`、`Gemini`、`Ollama 本地`、`自定义`；切换预设保留已有 `ApiKey`，“自定义”保留当前地址、协议与模型供编辑。连接测试使用所选协议。密钥通过 Windows DPAPI 按当前用户加密保存。

## 运行要求

- Windows 10（内部版本 18362 及以上）或 Windows 11，x64，管理员权限。
- 自包含 portable 包无需另装 .NET；fdd 包需要 .NET 8 Windows Desktop Runtime。
- 源码构建使用 .NET 8 SDK；发布脚本使用 PowerShell 7（`pwsh`）。

## 构建、测试与发布

```powershell
git clone --recurse-submodules https://github.com/DDWking/ai-disk-cleaner.git
cd ai-disk-cleaner
# 已克隆的仓库补齐子模块：
git submodule update --init --recursive
```

BCU 子项目共享 `UninstallTools.dll`，以下命令必须串行执行，不要同时运行其他构建、测试或发布：

```powershell
dotnet build AiDiskCleaner.sln -c Debug --nologo
dotnet build AiDiskCleaner.sln -c Release --nologo
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --nologo
pwsh -NoProfile -File scripts/release.ps1
```

发布脚本读取项目 `<Version>`，依次执行 Release 构建、测试和两个 `win-x64` 发布，检查主程序、规则、BCU 许可及辅助程序后生成压缩包，并写入、重新验证 SHA-256 清单。v4.0.0 输出为：

```text
dist/release/AiDiskCleaner-v4.0.0-win-x64-portable.zip
dist/release/AiDiskCleaner-v4.0.0-win-x64-fdd.zip
dist/release/SHA256SUMS.txt
```

两个 zip 均以 `AiDiskCleaner.exe` 为根目录文件，解压后运行。`-OutDir` 可指定新的或空的输出目录，相对路径以仓库根目录为基准；临时发布目录在退出时删除。`-SkipTests` 仅跳过测试，仍会构建和发布。`SHA256SUMS.txt` 使用小写十六进制、两个空格分隔文件名、LF 换行和无 BOM UTF-8。CI 在 `windows-latest` 拉取递归子模块，检查发布脚本语法并串行执行 Release 构建、测试。

真实 C: 盘基准为显式启用项，在管理员终端执行：

```powershell
$env:DASHAOHUO_RUN_REAL_C_BENCH="1"
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --filter "FullyQualifiedName~RealCDriveMftBenchmark|FullyQualifiedName~RealCDriveAggregationBenchmark" --logger "console;verbosity=detailed"
```

## 主要目录

```text
rules/                         本地规则与 JSON Schema
scripts/release.ps1             双发行包与校验清单
src/AiDiskCleaner/Core/
  Agent/                       全盘分区、分析与复核
  Execution/                   回收站执行、路径围栏与实时子树保护
  Firewall/                    出站元数据脱敏
  Graph/                       规则、依赖与磁盘聚合
  Llm/                         四协议客户端与限流
  Scan/                        磁盘索引、目录扫描与本地应用锚点
  Storage/                     SQLite 目录、审计与 Keep 记录
src/AiDiskCleaner/ViewModels/   工作台、目录浏览与模型设置
tests/AiDiskCleaner.Tests/      单元测试、WPF 冒烟与实机基准
vendor/Bulk-Crap-Uninstaller/   卸载引擎子模块
```

## 许可

本仓库采用 [MIT License](LICENSE)。BCU 组件采用 Apache License 2.0，详见 [THIRD-PARTY.md](THIRD-PARTY.md) 和发布包中的 `THIRD-PARTY/BCUninstaller/Licence.txt`。
