# 大扫货（AiDiskCleaner）v4.0.0

Windows 下的本地磁盘空间分析、安全清理与软件卸载工具。

核心原则只有三条：本地规则先算清能安全处理的内容，可选接入你自己的单个大模型研判疑难缓存，最终勾选与删除始终由人确认。

## 功能特性

- **双层高速扫描**：管理员权限下优先直接读取 NTFS `$MFT`（`InMemoryVolumeScanService`）；非管理员会话、受限子目录以及 FAT32 或 exFAT 卷自动回退至 `NtQueryDirectoryFile`（`Tier2DirectoryScanner`）。
- **四区严格物理对账**：按系统与规则保护、已识别可处理、待 AI 确认、微碎片簇四区统计磁盘占用，并在同卷硬链接与稀疏或压缩文件上做去重换算。
- **零预选与句柄锁定执行**：所有清理候选项、目录节点和卸载残留项默认全不勾选。确认后生成进程内 HMAC 摘要锁定的执行单（`ReviewSignatureCodec`），并在删除或隔离全过程固定锚定句柄（`RetainedPathHandle`、`ExecutionPathFence`），拒绝重解析点、云占位符与跨卷逃逸。
- **同卷 7 天零拷贝隔离仓**：需人工复核的孤儿数据默认移入同卷隔离区（`QuarantineVaultService`），支持一键原位恢复与到期清理，不跨盘复制大文件。
- **单模型 AI 复核与出站防火墙**：支持接入单个自备模型端点（OpenAI Chat Completions、OpenAI Responses、Anthropic Messages、Gemini GenerateContent），由 `GatewayProtocolProbe` 自动识别协议。发送前经 `OutboundContentFirewall` 过滤敏感路径（`.env`、`.ssh`、浏览器与凭据目录），剥离隐藏 Unicode 控制符并脱敏密钥与本机用户名；结果须再经独立的无历史红队复核（`BatchedRedTeamReviewer`）才进入展示列表。
- **内置软件卸载页**：集成 [Bulk Crap Uninstaller](https://github.com/Klocman/Bulk-Crap-Uninstaller) `UninstallTools` 引擎，调用软件官方卸载程序，卸载后按需扫描残留并由用户手动确认删除。

## 运行要求

- Windows 10（内部版本 18362 及以上）或 Windows 11，x64 架构。
- [.NET 8 SDK](https://dotnet.microsoft.com/download/dotnet/8.0) 或 .NET 8 Windows Desktop Runtime（用于开发编译与非自包含运行）。
- 程序通过 `src/AiDiskCleaner/app.manifest` 声明 `requireAdministrator`，启动时请求 UAC 管理员权限以启用原始 `$MFT` 扫描与系统级维护；拒绝提权或以普通权限宿主启动时将回退到 Tier-2 目录扫描。

## 从源码构建与验证

克隆仓库时必须拉取卸载引擎子模块：

```powershell
git clone --recurse-submodules https://github.com/DDWking/ai-disk-cleaner.git
cd ai-disk-cleaner
```

如果此前已克隆但未初始化子模块，执行：

```powershell
git submodule update --init --recursive
```

顺序构建与运行离线测试（由于多个测试和主工程共享引用 `UninstallTools.dll`，不要并发执行多个 `dotnet build` 或 `dotnet test` 进程）：

```powershell
dotnet build AiDiskCleaner.sln -c Debug --nologo
dotnet build AiDiskCleaner.sln -c Release --nologo
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --nologo
```

在以管理员身份启动的终端里运行真实 `C:` 盘 `$MFT` 与四区聚合基准测试：

```powershell
$env:DASHAOHUO_RUN_REAL_C_BENCH="1"
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --filter "FullyQualifiedName~RealCDriveMftBenchmark|FullyQualifiedName~RealCDriveAggregationBenchmark" --logger "console;verbosity=detailed"
```

生成 Release 发布包（需配合目标机器上的 .NET 8 Windows Desktop Runtime 运行；如需离线免环境分发，可将 `--self-contained` 改为 `true`）：

```powershell
dotnet publish src/AiDiskCleaner/AiDiskCleaner.csproj -c Release -r win-x64 --self-contained false -o dist\win-x64 --nologo
```

## 仓库结构

```text
AiDiskCleaner.sln                      解决方案入口
.github/workflows/build.yml            Release 构建与 xUnit 回归 CI
rules/                                 声明式本地清理规则包与 JSON Schema
scripts/sync-base.ps1                  上游基线同步脚本
src/AiDiskCleaner/
  app.manifest                         UAC 管理员清单（requireAdministrator）
  Core/
    Agent/                             快速并发探索代理、重叠路径索引、批量红队复核
    Contracts/                         不可变领域契约与审批签名编解码
    Execution/                         路径围栏、保留句柄删改、同卷隔离仓、本地命令校验
    Firewall/                          五级出站内容采样与脱敏防火墙
    Graph/                             规则加载、依赖边提取、环境变量与 CLI 路径解析、四区聚合
    Llm/                               四协议统一客户端、网关探测、自适应限流与 SSE 读取
    Scan/                              NTFS $MFT 扫描、Tier-2 NtQueryDirectoryFile 扫描与内存树
    Storage/                           SQLite 目录/隔离/审计库与长期保留记忆
    V4ModelConfigStore.cs              DPAPI 加密凭据与单模型配置存储
  Native/                              Win32 与 NT 内核 API P/Invoke 封装
  Services/                            BCU 卸载封装、崩溃首现场记录与脱敏日志
  ViewModels/                          主工作台、隔离仓抽屉、设置与目录浏览视图模型
tests/AiDiskCleaner.Tests/             xUnit 单元测试、UI 安全测试、视觉冒烟与实机基准
vendor/Bulk-Crap-Uninstaller/          卸载引擎与辅助进程子模块（Apache 2.0）
```

## 模型与隐私配置说明

1. 点击右上角**模型设置**或**配置模型**即可填写单一接口地址、密钥、模型名称并选择协议格式（支持自动识别）。
2. 接口密钥通过 Windows DPAPI 与本机当前用户绑定加密保存，不以明文写入普通配置文件，也不进入程序日志（`%LocalAppData%\DashaoHuo\app.log` 与 `first-crash.log`）。
3. 未配置模型时，所有本地规则清理、四区占比统计、内存目录浏览、同卷隔离仓与软件卸载功能均可独立使用，不会发出任何外部网络请求。

## 许可协议

- 本仓库代码采用 [MIT License](LICENSE)。
- 卸载功能依赖 Bulk Crap Uninstaller `UninstallTools` 及其辅助可执行文件，采用 Apache License 2.0，详见 [THIRD-PARTY.md](THIRD-PARTY.md) 及发布目录下的 `THIRD-PARTY/BCUninstaller/`。
