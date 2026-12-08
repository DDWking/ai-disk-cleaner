# 大扫货（AiDiskCleaner）v4.0.0

Windows 电脑上的磁盘空间扫描、垃圾清理与软件卸载工具。本地规则先帮你找出常见软件缓存，也可以按需接入自己的 AI 模型分析未知大目录；所有项目默认不勾选，确认后统一移入 Windows 回收站。

## 下载与运行前准备

在发布页（Releases）中提供两个 Windows x64 安装包（按需要二选一）：

- **`AiDiskCleaner-v4.0.0-win-x64-portable.zip`（推荐，便携版）**：内置全部运行环境，解压到任意文件夹后双击 `AiDiskCleaner.exe` 即可运行。
- **`AiDiskCleaner-v4.0.0-win-x64-fdd.zip`（轻量版）**：压缩包更小，适合系统里已经装过 `.NET 8 Windows Desktop Runtime` 的电脑，同样解压后运行 `AiDiskCleaner.exe`。

运行要求与提示：

- 仅支持 **Windows 10（18362 及以上）** 或 **Windows 11（64 位）**，需要以**管理员权限**运行（启动时系统弹窗请点「是」；若通过普通权限强制打开，界面会提示提权重开，无法直接扫盘）。
- 本程序目前没有购买商业数字签名，Windows Defender SmartScreen 弹出提示时点击「更多信息 -> 仍要运行」即可。
- 如需核对文件完整性，可在 PowerShell 中运行 `Get-FileHash 文件名 -Algorithm SHA256`，与发布页附带的 `SHA256SUMS.txt` 逐一对照。

## 具体怎么使用

### 1. 扫描磁盘（不配 AI 也能直接用）

1. 打开软件后，在顶部「本地磁盘」栏点选你要清理的盘符（例如 `C:\` 或 `D:\`）。
2. 点击右上角 **开始扫描**。NTFS 分区会直接读取磁盘索引（`$MFT`），通常几秒内出结果；FAT32/exFAT 等分区会自动按目录遍历统计。
3. 扫完后，左侧会立刻列出本地规则识别出的常见缓存和临时文件，分为 **安全清理** 和 **待确认** 两类，并标出精确到数字的「独占可释放」空间。点开任意一条可以查看占用大小、具体路径，点击「查看判断依据」可展开详细说明。

### 2. 配置 AI 模型（可选，不配置不影响本地清理与卸载）

如果你想让 AI 帮你研判本地规则认不出来的陌生大目录：

1. 点击右上角 **AI 模型配置**，从 6 个预设里选一个：`DeepSeek`、`OpenAI`、`Anthropic`、`Gemini`、`Ollama 本地`、`自定义`。
2. 确认接口协议（`OpenAI Chat Completions`、`OpenAI Responses`、`Anthropic Messages` 或 `Gemini`），填入你的接口地址、模型名称和 API Key（本地跑 Ollama 可以留空密钥）。
3. 点击 **测试连接**，提示成功后点保存。API Key 只会用当前 Windows 用户的 DPAPI 加密存在你自己的电脑里。

### 3. 运行 AI 深度分析（可选）

1. 扫盘完成后，右上角提示有多少个未知目录可分析时，点击 **AI 深度分析**。
2. 软件只会把本地规则没有覆盖到、且不在系统保护区里的未知目录汇总发送给你配置的模型，随后在列表里陆续给出清理建议。
3. 所有 AI 建议同样需要经过本地安全检查，出现不确定或高风险项时默认直接保留，不盲目推荐删除。

### 4. 勾选并执行清理（默认进入 Windows 回收站）

1. 列表默认 **不勾选任何项目**。你可以单条勾选，也可以点击底部 **勾选全部安全项**（仅勾选安全性最高的可再生缓存，需要人工确认的大项目不会自动勾选）。
2. 点击右下角 **移入回收站**，弹出「确认清理操作」窗口核对清理明细。
3. 点击弹窗里的 **移入回收站** 开始执行。清错文件时可以直接打开 Windows 桌面回收站原样还原。
4. 只有当单个大文件超过系统回收站容量上限时，才需要在确认弹窗里临时勾选「跳过回收站直接永久删除（仅当文件过大超出回收站上限时使用）」。该开关每次打开确认弹窗都会自动恢复为未勾选，防止误操作。

### 5. 目录树浏览、记住并保留与软件卸载

- **目录树手动清理**：把右侧详情栏切到 **目录树** 标签，按从大到小的顺序逐层打开任意文件夹。选中文件或目录并完成保护核对后，可以直接点 **打开所在位置** 或 **移入回收站**。
- **记住并保留**：不想让某个项目以后再被推荐清理，选中它后点 **记住并保留**，后续每次扫描和 AI 分析都会自动绕开。点击顶部的 **已保留** 按钮可以查看系统自动保护的目录清单，或者取消你之前手动保留的记录。
- **软件卸载与残留清理**：切换到左侧顶部的 **软件卸载** 页面，可以查看已安装的程序，勾选后调用软件自带的官方卸载程序；卸载完成后可以扫描相关残留文件和注册表项，由你手动勾选再清理。卸载残留删除同样只走回收站并受保护规则拦截。

## 安全与隐私说明

- **默认只进回收站**：磁盘清理、目录树手动清理与卸载后文件残留统一走 Windows 回收站接口（`IFileOperation` + `FOFX_RECYCLEONDELETE`）。遇到回收站拒收或空间不足时会直接报错停止，绝不会在后台静默改成永久删除。
- **删前实时核对在用软件**：每次点击清理后、真正动文件之前，程序都会在 5 秒超时保护内重新读取一次本机正在运行的程序、系统服务、Win32/商店安装项、计划任务、桌面/开始菜单快捷方式以及 `OLLAMA_MODELS`、`HF_HOME` 等环境变量路径，并钉住目标目录句柄。只要发现目录正被软件占用、属于系统/环境变量保护路径，或目标存在软链接篡改与权限异常，立刻阻止操作。
- **AI 阶段严格脱敏且不读文件内容**：启用 AI 分析时，程序只发送目录路径、字节数、时间跨度、扩展名分布和少量大文件名字，**不读取任何文件内部正文**。所有发给模型的文本都会先在本地过滤用户名、用户目录、常见密钥/Token、邮箱、IP、手机号和座机号。

## 从源码构建与打包（开发者）

构建环境需要 `.NET 8 SDK`（Windows x64）和 `PowerShell 7`（`pwsh`）。仓库内置了 `Bulk-Crap-Uninstaller` 子模块，克隆时请带 `--recurse-submodules`：

```powershell
git clone --recurse-submodules https://github.com/DDWking/ai-disk-cleaner.git
cd ai-disk-cleaner
# 如果已经普通克隆，运行下面这句补齐子模块：
git submodule update --init --recursive
```

由于卸载子模块共享 `UninstallTools.dll` 输出，请按顺序串行执行命令，不要同时开多个终端构建或测试：

```powershell
dotnet build AiDiskCleaner.sln -c Release --nologo
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --nologo
pwsh -NoProfile -File scripts/release.ps1
```

打包脚本 `scripts/release.ps1` 会先跑一遍 Release 构建与全套单元测试，再输出 `AiDiskCleaner-v4.0.0-win-x64-portable.zip`、`AiDiskCleaner-v4.0.0-win-x64-fdd.zip` 和 `SHA256SUMS.txt` 到 `dist/release/` 目录。

## 开源许可

本项目采用 [MIT License](LICENSE) 开源；内置软件卸载模块来自 [Bulk Crap Uninstaller](https://github.com/Klocman/Bulk-Crap-Uninstaller)（Apache License 2.0），完整第三方声明见 [THIRD-PARTY.md](THIRD-PARTY.md)。
