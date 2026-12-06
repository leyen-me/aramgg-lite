# ARAMGG Lite

英雄联盟极地大乱斗（ARAM / 海克斯大乱斗）的海克斯 OCR 提示工具，Rust + egui 重写，Windows x64。

[下载最新版](https://github.com/leyen-me/aramgg-lite/releases/latest)

![screenshot](docs/screenshot.png)

## 功能

- 自动连接 LCU，只在 `InProgress` 阶段工作
- 屏幕中央 3/4 张海克斯卡识别，标签与游戏卡边对齐
- PaddleOCR PP-OCRv5 rec ONNX + 本地名称匹配
- 当前英雄识别 + 英雄专属 shard 推荐
- 每张卡显示推荐分：必选 / 强 / 推荐 / 可选 / 冷门
- 透明置顶、点击穿透、Alt+Tab 自动隐藏
- 可选自动接受对局（默认关闭，只调用 LCU 的 ready-check accept）
- 数据后台自动更新（SHA-256 校验，热切换）

## 使用

1. 下载 `aramgg-lite-windows-x64.zip`
2. 解压后双击 `aramgg-lite.exe`
3. 进游戏，海克斯界面出现时浮窗自动显示
4. 热键：`Ctrl+Alt+H` 显隐，`Ctrl+Alt+A` 开关自动接受，`Ctrl+Alt+Q` 退出

需要**无边框全屏**；独占全屏下 Windows 不允许其他窗口覆盖。

### 自动接受对局

默认关闭。按 `Ctrl+Alt+A` 开启一次即可，设置会保存到
`%LOCALAPPDATA%\aramgg-lite\settings.json`，之后启动保持开启。
也可以在命令行中设置：

```powershell
.\aramgg-lite.exe auto-accept on
.\aramgg-lite.exe auto-accept off
```

环境变量 `ARAMGG_AUTO_ACCEPT=1/0` 可以临时覆盖本次运行的设置。
该功能只调用客户端本地的 ready-check accept 接口，不注入游戏、不修改内存、
不自动选人或操作对局；仍属于第三方自动化，是否使用请自行评估风险。

## 构建

```powershell
cargo build --release
powershell -ExecutionPolicy Bypass -File scripts/package.ps1
```

产物在 `dist/aramgg-lite/`，运行时需要同目录的 `resources/`。

## 数据

启动时先用本地/内置数据，后台请求 `data.dtodo.cn` 检查新版本；校验后写入
`%LOCALAPPDATA%\aramgg-lite` 并在当前进程内热切换。

```powershell
.\aramgg-lite.exe data-info
.\aramgg-lite.exe update-data
```

## 测试

```powershell
cargo test
cargo run --release -- bench tests/fixtures
```

## 许可

代码使用 MIT。模型、数据和截图等第三方资源见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
