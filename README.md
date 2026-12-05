# ARAMGG Lite

英雄联盟极地大乱斗（ARAM / 海克斯大乱斗）的海克斯 OCR 提示工具，用 Rust 重写的极简版本。

只保留原项目最核心的一条链路：

```text
LCU gameflow(InProgress) -> 截屏 -> 卡框/标题门禁 -> PaddleOCR rec -> 名称模糊匹配 -> 顶部浮窗(名称 + 胜率)
```

相比 Electron 版本，去掉了选人推荐、英雄详情、战绩、出装、赛后海报、多语言、自动更新等外围功能，体积从 150MB+ 降到约 58MB（单 exe 41MB + 模型 17MB + 数据 0.4MB）。

## 功能

- 自动发现 LCU（进程命令行 → `lockfile` → Riot 安装清单 → `LeagueClientUx.log` 兜底），兼容 WeGame / 中文安装路径，只在 `InProgress` 阶段工作。
- 支持游戏进行中再启动；启动后会读取当前阶段并直接开始识别。
- 屏幕中央三/四张海克斯卡识别，卡位顺序固定为左、中、右。
- PaddleOCR `PP-OCRv5_mobile_rec` ONNX 模型，仅使用识别模型，不跑检测模型。
- 识别结果按编辑距离匹配海克斯名称，兼容 1 个字的识别误差。
- 顶部透明置顶浮窗按游戏卡位比例对齐到每张卡上方，显示名称、胜率、选取率、梯队、稀有度颜色。
- 推荐逻辑对齐原版客户端：优先使用当前英雄的专属 shard（`rank/total`），否则按 tier → 选取率 → 加权分降级。
- 每张卡显示 0～100 推荐分和 `必选 / 强 / 推荐 / 可选 / 冷门` 标签；最高分卡片金色高亮。
- 点击穿透，不抢游戏焦点；选卡界面关闭立即隐藏，reroll/切换动画期间短暂保留上一轮结果。
- 全局热键：`Ctrl+Alt+H` 显示/隐藏，`Ctrl+Alt+Q` 退出。

## 构建

需要 Rust 1.92+（使用 `edition = "2024"`）。

```powershell
cargo build --release
```

产物：`target/release/aramgg-lite.exe`。运行时需要同目录下的 `resources/`：

```text
aramgg-lite.exe
resources/
  augments.json
  ocr/
    rec.onnx
    rec.yml
```

打包脚本会自动组装 `dist/aramgg-lite/`：

```powershell
powershell -ExecutionPolicy Bypass -File scripts/package.ps1
```

## 运行

```powershell
# 正常启动：LCU + 截屏 + OCR + 浮窗
.\aramgg-lite.exe

# 检查 LCU 发现与当前阶段（排查用）
.\aramgg-lite.exe lcu

# 只截一张图并打印门禁结果（调试用）
.\aramgg-lite.exe capture screen.png

# 对单张图片跑完整识别
.\aramgg-lite.exe analyze path\to\image.png

# 用自带 fixtures 做回归
.\aramgg-lite.exe bench tests\fixtures

# 预览浮窗样式（不需要游戏）
.\aramgg-lite.exe preview
```

## 测试

```powershell
cargo test
.\target\release\aramgg-lite.exe bench tests\fixtures
```

`bench` 使用原项目的 5 张真实截图，覆盖三卡、四卡、部分识别、无匹配文本，以及 1024x576 缩放和 640x360 门禁帧。

> `tests/fixtures/` 和 `resources/augments.json` 来自原项目，仅用于本地回归和个人使用；如果要公开分发这个精简版，请先确认原项目的数据/截图使用条款，或替换成自己的素材。

## 数据自动更新

启动时先加载本地数据，保证秒开；随后后台请求 ARAMGG 公开数据接口：

```text
GET https://data.dtodo.cn/api/client/v1/config
GET <manifest> -> augments.json
```

发现 `dataVersion` 比本地新时：

1. 下载 `augments.json`；
2. 校验文件大小和 SHA-256；
3. 写入 `%LOCALAPPDATA%\aramgg-lite\versions\<dataVersion>\augments.json`；
4. 在当前进程内热切换到新数据。

不需要 API Key。网络失败时继续使用本地/内置数据，下次启动再重试。

```powershell
# 查看当前生效的数据版本
.\aramgg-lite.exe data-info

# 手动检查并更新一次
.\aramgg-lite.exe update-data

# 临时关闭自动更新
$env:ARAMGG_DISABLE_DATA_UPDATE = '1'
```

同时会缓存 `champions.json` 和 `champion-shards/index.json`；对局中检测到当前英雄后，按需下载该英雄的 shard（约 300～400KB）并用于英雄维度推荐。

```powershell
# 查看某个英雄的 shard 排名（调试）
.\aramgg-lite.exe champion-data 1

# 查看当前 Live Client Data 识别到的英雄（游戏运行时）
.\aramgg-lite.exe live-champion
```

装备和出装数据还没有接入推荐链路。

## 数据与模型

- `resources/ocr/rec.onnx`、`rec.yml`：来自 PaddleOCR `PP-OCRv5_mobile_rec`，Apache-2.0。
- `resources/augments.json`：ARAMGG 客户端数据快照（16.23.3，234 条海克斯，含胜率/选取率/梯队）。

数据是内置快照，不会自动更新。需要更新时，用新版本客户端的数据替换 `resources/augments.json`，保持顶层 `data` 数组结构即可。原客户端的用户数据通常在：

```text
<安装目录>/aramgg_client-data/data/versions/<dataVersion>/augments.json
```

## 结构

```text
src/
  main.rs              CLI / 启动入口
  lcu.rs               LCU 凭据发现与 gameflow 轮询（只读）
  capture.rs           xcap 主显示器截图
  worker.rs            阶段 -> 截屏 -> OCR -> 浮窗 状态机
  analyze.rs           识别编排、结果结构、fixture bench
  image_raw.rs         RGB 图像裁剪/缩放/锐化
  overlay.rs           egui 透明置顶点击穿透浮窗 + 全局热键
  ocr/
    layout.rs          3/4 卡布局比例
    frame_gate.rs      卡片边框像素门禁
    activity.rs        标题活跃度 / reroll 按钮门禁
    preprocess.rs      标题裁剪与 rec 张量预处理
    engine.rs          ort + CTC 解码
    matcher.rs         名称归一化与模糊匹配
```

## 已知限制

- 浮窗只能覆盖**无边框全屏**（游戏内容铺满整个显示器）；独占全屏下 Windows 不允许其他窗口覆盖，窗口化游戏会截到桌面背景，卡位比例也会失准。
- 截屏取主显示器。卡位比例按 16:9 设计，超宽屏或非 16:9 需要重新校准 `src/ocr/layout.rs`。
- 启动时会后台检查数据更新；离线时使用最近缓存或内置快照。
- 当前英雄依赖 Live Client Data（仅对局中可用）；拿不到英雄时回退到全局海克斯统计。
- 只读 LCU，不注入游戏、不读取内存、不模拟操作。

## 致谢

布局比例、门禁阈值、匹配算法和 fixtures 来自 [aramgg_client](https://github.com/valkia/aramgg_client)，本项目只是把它最核心的海克斯识别链路用 Rust 重新实现。
