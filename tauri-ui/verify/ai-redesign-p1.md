# Tauri AI P1 接线与复核

依据 [P0 契约](ai-redesign-p0-contract.md)。本阶段提供 Rust 命令和本地预备数据。首页仍使用原有前端；没有批任务、建议预览、发布或删除入口。

## 固定来源

`src-tauri/Cargo.toml` 只依赖 `frozen-engine` 中一个 `dashao-huo 0.1.0-b.a408a05`。其 [构建脚本](../src-tauri/frozen-engine/build.rs) 从本地 Git 对象 `a408a0582b7f3a295522d1227a246477e4172cac:rust-ui/src` 提取到 `OUT_DIR`，禁用替换对象、按需联网抓取和工作区回退。离线构建需要 Git、tar 及该对象；仅导出工作目录或浅克隆遗漏该提交时会构建失败。`cargo tree --offline -p dashao-huo-tauri --depth 1` 可核对来源。

适配仅在构建目录生效：将 `i18n.rs:122–130` 宏改为库内可见以适应 `include!`；在 `mft/mod.rs:236–277`、`scan.rs:45–60,726–733` 把已读记录数和总记录数经 `Stats` 传给原进度适配器（与存活条目数分开）；在 B 证据模块追加 [只读接口](../src-tauri/frozen-engine/src/bridge.rs)。扫描与证据只使用这一个版本的 `Index`、`Entry`、分类、身份、白名单和 Privacy。未调用 `run_drive`，未接 W 的 `collect_files` 或 `Update::Work`。

## 扫描与命令

`start_scan` 废止旧句柄及票据。容量 `Complete` 可先到，只有同次 `Done` 才登记 [ScanSnapshot](../src-tauri/src/scan/snapshot.rs)，在 `scan-enhanced` 报告 `generation` 和 `evidenceReady`。保存根目录卷序列号、文件 ID、创建时间、共享 `Arc<Index>`、直接目录、必要的身份/保护/提示和缺口。取消、失败、重扫、换盘废止旧代；准备前后重读根身份及白名单、人工纠正，读失败或变化中止。根和候选句柄均只取元数据，不打开文件内容。B 只提供 `skipped` 计数和 `truncated` 标志，无截断条目数。

`invoke('ai_prepare', { scanId })` 在工作线程只读执行。返回 `scope.{scanId,generation,total,byBucket}`、`provider/model/endpoint/configured`、`evidenceReady`、`evidenceTypes`、`billingNotice`、`scanGaps.{skipped,incomplete,truncated,needsIndex}`、`exclusions`、`ticket`。排除数按已访问的目录边界记录，不代表被剪枝子树中所有后代的数量。无本轮快照时报错；缺索引或截断时 `needsIndex=true`、无票据，不能把此时的 0 当作已核对的空结果。确认后的 `recognition_index` 核对/补建和一次性消费留给 `ai_start`；P1 不触发补扫。空候选或未配置也不签票。

有效票据为随机 UUID。后端只保留最新一次准备，绑定代次、范围、策略、配置摘要（含账号、密钥、端点和模型）和候选对象；新预览或保存配置废止旧票。对象 ID、最近候选父项、路径、原始大小、分类、保护、身份戳、证据摘要和卡片均留在本地。确认前生成的卡号只是占位，后续请求须逐批重新分配和绑定，且重新核对对象、保护和证据。

## 筛选对照

以下行号均为 B 的 `rust-ui/src/`。

| 接线 | 来源及边界 |
|---|---|
| [目录遍历](../src-tauri/src/evidence/policy.rs) | `ai/evidence/indexed.rs:18–21,177–281,312–439`。严格后代；私有、保留、纠正、链接不穿透。常规 ≥10 MiB，深度 1–3，集合/独立边界等可到 6。根下小目录需非空、完整、Other、无 primary，按大小降序再按路径取 24。 |
| 准入与排除 | `ai/evidence.rs:220–228`、`ai/evidence/indexed.rs:284–301,420–439,492–496,590–642`、`recognition.rs:578–590,620`。过滤不完整、基础或索引保护、确定身份及 Windows 产品探测命中；子项受保护的父项仍可检查其他合格分支。 |
| 隐私 | 直接调用 `ai/evidence.rs:26–128,155–183,216–218`。拒绝账号、设备、密钥或敏感词、长数字/长串/长 hex、多点；只有数字括号组可剥离后整段复验。不使用原值兜底。 |
| [白名单卡](../src-tauri/src/evidence/card.rs) | `ai/evidence/indexed.rs:23–91,498–515,536–565,643–716`、`insight.rs:356–372`、`ai/evidence.rs:22–24,250–372`。每卡 5,000 次访问，最多 5 个子目录，每支 3 个子层，必要时各再取 1 个。浅采样最多 128 项，最多 8 类许可扩展。无安全线索不靠 context 造卡。 |

## 本机密钥

[存储](../src-tauri/src/ai_config/storage.rs) 按 B `ai_config.rs:479–543` 使用当前 Windows 用户 DPAPI，独立熵标识，封装整个配置，磁盘外层仅 `version:2` 与 `protected`。常规读取旧配置时先加密，同目录独占新建临时文件、同步、回读解密比较、原子替换；失败只清理自己的临时文件，并保留原件。`ai_prepare` 专用读取不触发迁移。配置保存和连接探测仅在服务商、`accountId` 和规范化完整请求地址都相同时允许 `keepExistingKey`。现有单账号 UI 缺省账号为空。非 Windows 不降级写明文。

`cargo test --lib` 使用临时目录实扫、[P0 字段金样](ai-p0-fixture/evidence-cards.json)、未连接的回环监听器及 Windows 拒绝替换文件锁，分别验证筛选、就绪时序、无请求预览和迁移恢复；不依赖模型服务或管理员盘扫。
