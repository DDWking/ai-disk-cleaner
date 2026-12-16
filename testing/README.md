# 大扫货 Test Center

## 实盘复核与真实 AI

双击 `TestCenter.cmd` 默认回放 `dist/test-center/real-review/` 下的 `reference.json`、`inventory.jsonl` 和 `app.jsonl`。只读数据，不执行该目录的脚本。缺少输入、CI 或没有开发版追踪时对应阶段跳过。看板的「实盘复核」展示快照指纹、风险和用途命中数；检查通过仅表示完成比对。历史导出不代表本次构建。只有独立证据相同、导出指纹不同的记录才参与趋势比较。

需要重新采集时，在仓库根目录运行 `pwsh -NoProfile -File testing/run.ps1 -Collect sample01 -Drive X -Open`。也可运行 `testing\TestCenter.cmd -Collect sample01 -Drive X`。把 X 换成本机固定盘的单个字母，把 sample01 换成未使用的名称。采集结果存入 `dist/test-center/sample01/`，只在显式选择盘符和新名称时采集。CI、旧目录、与在线评测混用均拒绝。采集中断后请换新名称重试。

如需分步执行，可用以下三个命令代替上述一键采集（不要重复使用同名目录）。独立脚本先枚举目录元数据，跳过敏感区、链接和离线项。应用导出随后读取该快照的盘符，按首页和抽查子页导出，无清理或 AI 调用。两轮间大小变化、统计不全等会降低可比性。

```powershell
python -X utf8 testing/reference.py sample01 X
cargo run --manifest-path rust-ui/Cargo.toml --locked --offline --release --target x86_64-pc-windows-msvc --example review_export -- sample01
pwsh -NoProfile -File testing/run.ps1 -Review dist/test-center/sample01 -Open
```

同一证据跨版本复测：在 `dist/test-center/` 新建另一快照目录，仅复制上述两个独立证据文件，再用新目录名执行后两步。原导出不会覆盖。已有单独的产品导出时可用 `pwsh -NoProfile -File testing/run.ps1 -Review dist/test-center/real-review -Product dist/test-center/coverage-upgrade/app.jsonl -Open`，直接复用前一份独立证据。两份历史目录都是忽略的本机数据，不随仓库分发。参考项包括缓存、旧包与大项，缓存单列。首页覆盖分子为直列加父项覆盖，分母另含仅部分子项、仅子页和疑似遗漏；排除、不可比、未能核对不计。风险标记仅提示人工复核。

开发版 `Developer/DashaoHuo-Dev.exe` 在用户主动识别且未取消时记录 `Developer/traces/*.json`。报告默认读取最新一轮，也可传 `-Trace <追踪文件>`。普通发布版不编译追踪模块。不会为补数据触发识别。稳定标识为规范化小写 Windows 路径的 SHA-256 前 32 位十六进制；仅用于本机匹配，仍可被猜测，不要分享原始文件。开发版仅保存标识、固定词表命中、复用状态和失败数，无模型原文、路径或密钥。旧版导出可能含原始路径，留在忽略目录。

独立答案来自目录结构标记与缓存证据。按来源和标识去重，精判覆盖初判，用户纠正不参与。产品与用途词同时匹配算命中，明显矛盾算冲突，其余未达要求算过泛；分母为命中、冲突和过泛之和。无证据不计分，未返回的项不计入已识别项，零分母不报百分比。这是词表核对，不是人工语义裁决；同名目录可能变化，请使用时间相近的证据。合成回放、在线合成样本与真实追踪分开统计。

**查看已有结果**：双击 `dist/test-center/index.html`，可直接离线浏览。看板默认展示最新一轮，包含同模式（本机或 CI、是否启用在线评测）最近 20 次运行，含失败和本轮。切换运行可查看各轮指标、检查与失败详情。样本截图仅内嵌当前归档对应的一张；查看旧截图请打开 `dist/test-center/runs/<运行编号>/index.html`。

**只刷新看板**：在仓库根目录运行 `python -X utf8 testing/dashboard.py`。它读取 `dist/test-center/runs/*/report.json`，跳过损坏的归档，仅更新 `dist/test-center/index.html`。不重新测试，不修改 JSON、历史页面或原有基线。若没有可用归档，请先执行一次测试。

**运行新测试**：在 Windows x64 上双击 `testing/TestCenter.cmd`，或使用下列命令。每次生成报告时都会自动更新看板。默认不请求管理员权限、不清理用户数据、不发送 AI 请求。使用项目现有 Rust 工具链、Visual Studio C++ 和 Windows SDK，以及 PowerShell 7、Python 3.10+（标准库）。已配置的 `dist/rust-env.ps1` 会自动加载。首次编译 GPUI 测试依赖时可能较慢。请在仓库根目录运行：

```powershell
pwsh -NoProfile -File testing/run.ps1 -Open
pwsh -NoProfile -File testing/run.ps1 -Visual -Open
pwsh -NoProfile -File testing/run.ps1 -Baseline dist/test-center/report.json
```

`dist/test-center/index.html` 为最新报告，`runs/<运行编号>/` 留存 HTML、JSON 和各阶段日志。页面可按编号、场景、失败或未运行筛选。报告不加载外部资源。通过文件哈希核对 `Release/DashaoHuo.exe` 和 `Developer/DashaoHuo-Dev.exe`，这两个目录只存最近一次成功产物，旧报告不保证对应当前文件。工作区尚未提交时，报告的提交号仅标识其基础版本。

`-Open` 只会在本次报告成功写出后打开本轮归档页。失败项按优先级列出复现方法，P0 为清理安全（包括误删、受保护项和默认选择），P1 为功能或构建，P2 为截图。离线回放特意提供错误回复，当前 8 项样本中 50% 关键词命中、62.5% 具体用途覆盖和 2 项无有效回复均为预期结果，不能用来判断真实模型质量。详见[评测口径](ai/README.md)。

## 执行与判定

1. 先验证错误结果拦截、历史基线和报告安全，再单独编译 `automation` 功能。随后执行原有 `rust-ui/check.ps1`（固定工具链、格式、Clippy、测试、正式构建），确认两种二进制内的入口标记符合预期。打包流程仍只走默认功能。测试程序与样本不进入正式包。
2. `rust-ui/examples/disk_qa.rs` 用真实引擎跑隔离样本。包含 14 GiB 子目录建议回流（内存元数据）、隐藏日志、软件运行环境、白名单、保护、查重及保留最后一份。只清除本轮自建样本。性能记录为 1,024 个文件的 20 轮完整枚举及索引复用，P95 取第 19 个顺序值，内存为样本进程的峰值工作集。这些指标不等于整盘、MFT、启动或真实桌面帧率。
3. `rust-ui/examples/ai_qa.rs` 离线检查脱敏样本和固定回放；回放 Token 不产生实际费用。若要单独对比已配置的模型，显式传 `-LiveAI`，只向所选服务发送合成样本，可能产生费用。API 密钥不要写进参数、仓库或报告。CI 禁止开启。实时模型分数用于观察，不把离线结果当成线上效果。
4. 开发版只接受预定义的 GPUI 场景入口，不开网络端口。可单独运行 `dist/test-center/Developer/DashaoHuo-Dev.exe --automation-smoke <新的绝对路径.json>`。场景用模拟数据和界面状态做判断。另加 `-Visual` 时在本机桌面启动正式版的 `--sample` 隔离窗口，通过 PrintWindow 获取该窗口的图像；不截整个桌面。空白结果会报错。截图用于人工排版验收，不等价于通过视觉回归测试。
5. 任何必要步骤失败均返回非零退出码。构建失败、场景中断、空结果和跳过分开记录。回退表示与最近同模式成功报告中相同编号的通过结果相比，本次变为失败。指标增减仅供参考，注意比较机型、数据量和进程负载。指定 `-Baseline` 时请用历史 `report.json`。失败运行不会替代历史成功基线。

GPUI 的 11 项检查包括逐个点击 4 种清理建议和 8 种用途分类，核对列表与侧栏容量。切盘测试在两个已加载的模拟盘间往返 100 次，每次检查页面、行数和搜索状态。总耗时与单次 P95（第 95 个顺序值）以毫秒计，包含模拟输入和重绘。切盘前后各采样一次进程工作集（JSON 原始字节，网页显示 MiB），不代表峰值或内存泄漏判定。

GitHub 的 `rust-build.yml` 在匹配的 PR、main 推送运行离线检查，留存 HTML 与 JSON（14 天）。仓库设置中的必需检查由维护者配置。个人报告、截图和 EXE 保留在被忽略的 `dist/`，不要提交。已有管理员实盘、WPF 对照和人工验收仍通过 `rust-ui/verify/` 单独进行。

开发版只构建 `--features automation --example gpui_qa`，写入 `release/examples/gpui_qa.exe`，即使中途退出也不会覆盖正式版 `release/dashao-huo.exe`。

新增场景时给稳定的 `id`、中文 `name`、布尔 `passed` 和 `detail`（复现步骤、预期与实际），指标只用数值并在键名中标明单位。必需场景在 `run.py` 的 `REQUIRED` 中登记，缺少任何一项均报失败。可单独运行 `python testing/test_runner.py` 自检，不依赖网络或 Rust 构建。
