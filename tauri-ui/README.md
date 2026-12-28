# 大扫货 Tauri v2 路线试水（`tauri-ui/`）

分支：`feat/tauri-frontend`（未提交、未推送；不改动 `rust-ui/` 任何文件，只读 demo 只读复用）。

## 目录结构

- `index.html` / `style.css` / `js/`：前端源文件（原生 ES Modules，无 npm 打包器）。
  - `js/app.js`：浏览器 / Tauri WebView 统一入口（`requestAnimationFrame` 时钟、自适应等比舞台、交互事件、`window.__dashao` 验收 API）。
  - `js/stage.js`：舞台渲染适配器。1280×800 逻辑画布等比缩放居中适配窗口（物理像素对齐），`prepareFrame` 绘制链与 `scene.js` 完全一致；含真实盘容量芯片行替换桥接。
  - `js/flow.js`：时间轴（replay）/ 静止验证帧（hold）/ 本地交互状态机（interactive）。所有帧均调用 demo 原 `computeState` / `computeAiBubble`，不改任何数值与时序。
  - `js/bridge.js`：`invoke('list_drives')` 调用与浏览器降级；把真实盘写入 `DISK` / `OTHER_DISK` 可变对象属性。
  - `js/demo/*.js`：从 `D:\dashaohuo-motion-lab\minimax-astra-fusion\src\` 逐字节复制的 9 个模块（SHA-256 完全一致，`logoSplash.js` 未改一个字节）。
- `dist/`：`tools/prepare-dist.mjs` 把 `index.html`、`style.css`、`js/` 复制到这里。
  - `src-tauri/tauri.conf.json` 的 `frontendDist` 指向 `"../dist"` 而不是 `".."`，避免 Tauri 资产嵌入器把 `src-tauri/target` 编译产物与 `verify/` 截图打进二进制。
  - **改完前端源文件后、执行 `cargo build` 前请先运行 `node tools/prepare-dist.mjs`**（debug 二进制也会在编译期嵌入 `dist/`）。
- `src-tauri/`：Tauri v2 后端。
  - `src/drives.rs`：`list_drives` 真实 Win32 枚举（`GetLogicalDrives` + `GetDriveTypeW` 过滤 `DRIVE_FIXED=3` + `GetVolumeInformationW` 卷标 + `GetDiskFreeSpaceExW` 总/剩余/可用字节）。
  - `src/lib.rs`：注册 `list_drives` Tauri command。
  - `capabilities/default.json`：只作用于窗口 `main`，`permissions` 仅 `["allow-list-drives"]`（`build.rs` 通过 `AppManifest.commands(&["list_drives"])` 显式生成该命令权限）。无 shell/fs/http 插件、无远程 URL、`app.security.csp` 开启。
  - 图标：`icons/icon.ico`（复用仓库 `src/AiDiskCleaner/Assets/app.ico`）与 `icons/logo-256.png`。

## 运行与验证方式

### 1) 普通浏览器验证（无需 Tauri 编译）

```powershell
cd D:\ssssswiztree\tauri-ui
node tools/serve.mjs 4173
# 浏览器打开 http://127.0.0.1:4173/
```

- 注意：原生 ES Modules 不能直接用 `file://` 打开（浏览器 CORS 限制模块脚本）；请用上述本地静态服务打开。在 Tauri WebView 中通过 Tauri 本地协议加载，ES Modules 正常工作。
- 普通浏览器没有 `window.__TAURI__` / `__TAURI_INTERNALS__`，前端自动降级为 `bridge.mode = "browser-fallback"`，保留 demo `C: 系统盘` / `D: 数据盘` 演示盘符，**不抛错、无 console.error**。
- 打开后先按真实时间播开场 Logo 扫圈 → 首页概览 → AI 入口段（停在发布衔接建议卡 `t=25.91s`，不进入下钻与文件浏览/回收记录页）。
- 点击气泡按钮即进入本地交互模式（使用系统鼠标光标）。键盘：`R` 重播开场时间轴，`H` 回首页未配置提醒，`Tab` 切换模型/密钥输入框，`Enter` 本地模拟测试连接，`Esc` 关闭配置栏。

可用 URL 参数定位确定帧（便于截图/回归）：
- `?frame=splash`（`t=1.2s` 扫圈中段）、`?frame=static`（`t=3.51s` 首页静止帧）、`?frame=config`、`?frame=ready`、`?frame=confirming`、`?frame=running`、`?frame=paused`、`?frame=incomplete`、`?frame=published`
- `?t=3.51`（绝对秒）或 `?trel=1.35`（相对 `t0` 秒）指定任意时刻；`?scale=1&dpr=1` 锁定 1 倍缩放便于像素对比。

### 2) 后端构建

严格按仓库环境脚本（会设 `CARGO_NET_OFFLINE='true'`）：

```powershell
. D:\ssssswiztree\dist\rust-env.ps1
Set-Location D:\ssssswiztree\tauri-ui\src-tauri
cargo build
```

- 首次在本机全新环境离线构建时，本地 cargo 缓存没有 `tauri` crates，会直接报 `error: no matching package named 'tauri' found`（日志见 `verify/cargo-build-offline.log`）。
- 因此本次先用 `CARGO_NET_OFFLINE='false' cargo fetch` 在线把 crates 拉入本机 cargo 缓存（不改 `dist/rust-env.ps1`、不改系统配置），随后**原样加载 `dist/rust-env.ps1` 直接 `cargo build` 离线构建成功**（2m46s 全量完成，后续增量 14.77s；退出码 0）。见 `verify/cargo-build.log` 与 `verify/cargo-build-final.log`。

## 数据口径与示例数据标注

- **真实数据**（`list_drives` 成功返回后）：
  - 右上另一盘芯片首行：`OTHER_DISK.letter` + `OTHER_DISK.name`（真实卷标，如 `D: 新加卷`）；主盘芯片首行同理为 `DISK`（如 `C: OS`）。
  - 右上盘芯片第二行：无「当前文件夹大小」真实扫描数据，按任务允许显示**总/剩余容量口径**：`共 X GB · 余 Y GB`（`X = round(totalBytes / 1024^3)`，`Y = round(freeBytes / 1024^3)`，1024³ 字节折 GiB 取整并以 `GB` 单位显示以匹配版式；`freeBytes` 取 `GetDiskFreeSpaceExW` 的 `lpTotalNumberOfFreeBytes`，另返回 `availableBytes` 表示当前用户可用口径）。
  - 环心副标题（第三行）：`C: <真实卷标> · 5 类`（`C: OS · 5 类`），盘符与名称来自真实 `list_drives`。
- **示例数据，非真实扫描**：
  - 圆环 5 个扇区的角度/容量（145 / 253.9 / 95.4 / 214.4 / 53.3 GB）与标签旁数字；
  - 环心大数字 `762 GB`（当前文件夹示例总量）；
  - 未配置提醒/分析进度文案里引用的 `762 GB` 等 demo 常量；
  - 气泡内 AI 分析进度条百分比与候选清理建议项：均为 demo `data.js` / `state.js` 固定时间轴示例数据，不是对本机 C: 盘的扫描结果。
- **【试水桩】本地模拟（不接真实 AI 后端）**：
  - 配置栏模型名 / API 密钥输入：仅存于前端内存 `flow.state.localConfig`（密钥最长 16 字符以匹配圆点绘制上限）；
  - 「测试连接」：点击后本地显示 `测试中…`，550ms 后模拟变为 `连接成功`（不发任何网络请求，代码 `flow.js` 注释已标明）；
  - 「保存并启用」：仅写内存标记 `saved = true` 并播放原 demo 收回变形动画，不写磁盘、不调用真实 AI 配置保存接口；
  - 服务商 chips：仅本地记录；demo 绘制器只对 DeepSeek chip 有选中配色样式（原样保留）。

## 验收产物（`tauri-ui/verify/`）

- 逐字节一致性：`logoSplash.js` SHA-256 `97e234eb645c319fe2033094181fc0df02ae2135d9edaa7b8d2a82a551b5428a` 与原件相同，9 个复制模块全部逐字节一致。
- `node-check.log`：全部 JS 文件 `node --check` 通过。
- `browser-verify-report.json` / `verify-browser.mjs`：17 项断言全过、零异常零 `console.error`；**与 demo 原版 `scene.js` 在 `t = 1.2 / 3.51 / 5.6 / 8.9 / 25.91` 五帧逐像素 diff = 0**（1280×800，`--disable-accelerated-2d-canvas` 软件栅格精确比较）。
- `real-tauri-verify-report.json` / `verify-tauri-webview.mjs`：真实启动 `dashao-huo-tauri.exe`（WebView2），通过真实 Tauri IPC `window.__TAURI__.core.invoke("list_drives")` 返回本机 2 块固定盘真实数据，最小 capabilities `allow-list-drives` 放行成功、`plugin:shell|open` 被拒绝，零异常。
- 截图：
  - `02-home-static-3.51s.png`（普通浏览器、demo 原参数首页静止帧）
  - `01-splash-1.2s.png`（开场 Logo 扫圈）
  - `03-config-local-stub.png` ~ `09-published-suggestion.png`（本地交互气泡链各阶段）
  - `11-real-tauri-webview-home.png`（**真实 Tauri WebView2 首页**：右上 `D: 新加卷 / 共 931 GB · 余 32 GB`、环心 `C: OS · 5 类`）
  - `12-real-tauri-webview-config.png`（真实 Tauri WebView2 配置栏）
