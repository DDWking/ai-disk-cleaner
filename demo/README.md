# 大扫货 DashaoHuo · GPUI 交互 Demo（v8）

> **方向 A · 精密工业仪器风** — 大扫货新一代 GPUI 界面的交互演示分支。
> 纯离线模拟数据：不读写、不删除任何真实磁盘文件，放心点、放心试。

这个分支（`ddw-demo`）专门用来展示大扫货最新一版 GPUI 交互设计：
圆形启动小窗 → MFT 空间环 → 六批次 AI 整理舞台（精密仪器风 v8）。
下面先看图和视频，再选一种方式亲手体验。

## 先看效果

🎬 [全流程实机演示视频](media/precision-instrument-v8.mp4)（30fps，约 1.6 MB，从启动动画到六批次收尾走完一遍）

![启动小窗特写动图](media/splash-real-capture.gif)

![MFT 空间环表盘](media/01-mft-dial.png)
*01 · MFT 目标表盘：磁盘占用像精密仪表一样读数，给朋友的第一印象。*

![批次 1 · 缓存复查](media/02-batch1-caches.png)
*02 · 批次 1：缓存与临时文件复查。*

![批次 2 · 残留清理](media/03-batch2-residue.png)
*03 · 批次 2：卸载残留清理。*

![批次 3 · 安装包](media/04-batch3-installers.png)
*04 · 批次 3：安装包归档。*

![批次 4 · 重复文件](media/05-batch4-duplicates.png)
*05 · 批次 4：重复文件比对。*

![批次 5 · 大文件夹](media/06-batch5-folders.png)
*06 · 批次 5：大文件夹盘点。*

## 体验方式一：直接双击 exe（推荐，不用装任何环境）

拉下这个分支后，双击即可运行（Windows x64，约 29 MB）：

```
demo/bin/DashaoHuo-Demo.exe
```

| 启动方式 | 打开的画面 |
|---|---|
| 双击（无参数） | 完整启动动画：圆形小窗 → 展开成 MFT 空间环 → 进入主舞台 |
| `DashaoHuo-Demo.exe --mft` | 直达 MFT 目标表盘视图 |
| `DashaoHuo-Demo.exe --ai` | 直达 AI 整理舞台视图 |
| `DashaoHuo-Demo.exe --list` | 直达清单视图 |

> 全部为内置模拟数据，界面里的文件、路径、容量都是演示用的假数据，
> 不会扫描你的电脑，也不会动任何真实文件。

## 体验方式二：自己编译源码

源码在 `rust-ui/examples/spatial_flow_demo.rs`（配套模块在
`rust-ui/examples/spatial_flow/`），在仓库的 `rust-ui/` 目录下执行：

```bash
cargo run --release --example spatial_flow_demo
```

编译参数与无参 exe 相同：直接运行看完整启动动画，加 `--mft` / `--ai` / `--list`
可直达对应视图。

## 这个 Demo 在演示什么

- **启动仪式感**：260×260 圆形品牌小窗，短暂的 MorphBridge 动画后
  精确展开成主界面的 MFT 空间环，而不是普通的加载转圈。
- **精密仪器风主舞台**：暖白底、炭黑与品牌橙黄点缀，表盘、读数、批次进度
  都按工业仪器仪表的视觉语言设计，信息密度高但层级清楚。
- **六批次整理流**：缓存复查 → 残留清理 → 安装包归档 → 重复文件 →
  大文件夹盘点……每批次都是先复查、再确认、最后收尾的完整闭环。
- **纯离线可点**：所有界面都可以真实点击交互（勾选、切换批次、展开详情），
  但底层是模拟数据，演示翻车也不伤机器。

## 目录速览

| 路径 | 内容 |
|---|---|
| `demo/bin/DashaoHuo-Demo.exe` | 可直接运行的 Demo（Windows x64） |
| `demo/media/precision-instrument-v8.mp4` | 30fps 全流程实机演示视频 |
| `demo/media/01-*.png` ~ `06-*.png` | 六张实机截图（MFT 表盘 + 五个批次） |
| `demo/media/splash-real-capture.gif` | 启动小窗特写动图 |
| `rust-ui/examples/spatial_flow_demo.rs` | Demo 入口源码 |
| `rust-ui/examples/spatial_flow/` | Demo 的场景、绘制与审查舞台模块 |
