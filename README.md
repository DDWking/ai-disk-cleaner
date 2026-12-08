# 大扫货（AiDiskCleaner）v4.1.0

Windows 磁盘空间分析、本地规则清理、虚拟目录分类与 AI 深度研判工具。v4.1.0 保留完整的 8 类本地清理规则、重复文件检测、目录缓存与秒开恢复、右键菜单与右侧可折叠项目详情面板，并融合多协议大语言模型引擎与清理前只读提醒。

## 下载与运行环境

发布页仅提供单一完整便携压缩包 `AiDiskCleaner-v4.1.0-win-x64-portable.zip`（已内置全部 `.NET 8` 运行环境，无需额外安装运行库，解压到任意目录后运行 `AiDiskCleaner.exe` 即可）。

1. **权限兼容（普通权限直接可用，管理员更快更全）**：非管理员权限可直接打开主界面、切换磁盘与设置、查看缓存和执行常规扫盘，仅弹出可勾选「不再提醒」的建议以管理员身份运行提示窗，并可通过顶栏状态芯片随时一键提权；管理员权限下优先走 NTFS `$MFT` 高速扫描。
2. **系统要求**：仅支持 **Windows 10（18362 及以上版本）** 或 **Windows 11（64 位）**。
3. **SmartScreen 安全提示**：本程序未购买商业代码签名，若首次打开出现 SmartScreen 拦截提示，点击「更多信息 -> 仍要运行」即可。
4. **校验压缩包完整性（可选）**：在 PowerShell 运行 `Get-FileHash AiDiskCleaner-v4.1.0-win-x64-portable.zip -Algorithm SHA256`，与 `SHA256SUMS.txt` 核对一致即可。

## 主要功能与使用流程

### 1. 本地扫盘与秒开缓存

- 启动时自动恢复上次磁盘目录快照与虚拟分类结果，切换分区保留已有分析结果不丢失。
- 本地引擎覆盖临时缓存、大文件、长期未动旧文件、重复文件、空文件夹、超长路径、失效快捷方式与回收站 8 类规则，并内置现代开发与 AI 工具缓存特征库。
- 游戏（Steam / Epic / WeGame / Minecraft 等）、Adobe 与本地模型目录默认放入「待确认」或可自行决定，不会被规则锁死隐藏。

### 2. 配置 AI 模型（预设或自定义多协议）

1. 在顶部「设置」打开 AI 配置，可保存多个服务商并一键切换。
2. **预设服务商（50% 快捷模式）**：内置 **DeepSeek** 与 **Gemini** 官方预设，自动锁定官方接口地址与通讯协议。
3. **自定义服务商（50% 自由模式）**：支持填写任意兼容接口地址，并手动选择 4 种标准通讯协议（`OpenAI Chat Completions`、`OpenAI Responses`、`Anthropic Messages`、`Gemini GenerateContent`）。
4. API 密钥经 Windows DPAPI 加密保存在本机，未配置 AI 时点击「AI 深度分析」会直接引导至 AI 配置页而不会卡顿或阻塞界面。

### 3. 并发 AI 深度分析、目录详情与记住保留

- 并发按组提交未知大目录证据，对 `>= 500 MB` 的未知或低置信目录自动补充 1 轮子目录细化，并用确定性仅降级安全护栏兜底。
- 在「按文件夹删除」列表点击行右侧 **详情** 或右键菜单 **查看项目详情**，可在右侧可拖拽面板中查看目录构成、在资源管理器中打开或复制路径。
- 在右键菜单、详情面板或 AI 报告卡片点击 **记住并保留**，目录会被记录到本地 JSON 保留列表，后续扫盘、虚拟分类与 AI 分析自动跳过；随时可在「常规设置 -> 已记住保留的目录」管理或取消。

### 4. 清理前非阻塞提醒与回收站保护

- 勾选目标后点「移入回收站」弹出确认窗口，所有条目默认不自动勾选，也不强制拦截删除按钮。
- 后台限时只读检测占用句柄、待删目录内运行中的进程以及桌面快捷方式指向，仅以黄色提醒横幅提示用户确认。

## 数据安全与隐私边界

- **只读扫描目录元数据**：仅读取路径层级、容量、文件数与修改时间，不读取文档、图片或代码文件内容。
- **发送前 JSON 安全脱敏**：自动过滤当前 Windows 用户名、微信号（`wxid_`）、QQ 号、邮箱、IP、手机号与常见密钥 Token，并保持结构化 JSON 字段完整。
- **不引入第三方软件卸载或重型数据库依赖**：精简独立，保留清单与设置均以本地轻量化 JSON + DPAPI 存储。

## 从源码构建、检查与打包

所有构建、测试与打包命令请在仓库根目录**串行执行**：

```powershell
dotnet build AiDiskCleaner.sln -c Release --nologo
dotnet test tests/AiDiskCleaner.Tests/AiDiskCleaner.Tests.csproj -c Release --no-build --nologo
pwsh -NoProfile -ExecutionPolicy Bypass -File tools/run-all-checks.ps1
```

打包自包含便携版（生成 `AiDiskCleaner-v4.1.0-win-x64-portable.zip` 与 `SHA256SUMS.txt`）：

```powershell
pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/release.ps1 -OutDir dist/release-v4.1.0
```

## 开源协议

本项目基于 [MIT License](LICENSE) 开源。
