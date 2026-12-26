<div align="center">

<img src="ui/logo.svg" width="88" alt="StarDesk 星轨图标" />

# StarDesk

**让壁纸、组件和常用应用共用一张桌面。**

用 StarDesk 在 Windows 桌面上循环播放本地视频，随手查看便签、日历和分好类的应用。无需安装 Wallpaper Engine。

[![最新正式版](https://img.shields.io/github/v/release/65658dsf/StarDeskTop?style=flat-square&color=7974dc&label=Release)](https://github.com/65658dsf/StarDeskTop/releases/latest)
[![下载量](https://img.shields.io/github/downloads/65658dsf/StarDeskTop/total?style=flat-square&color=508bcc&label=Downloads&cacheSeconds=1800)](https://github.com/65658dsf/StarDeskTop/releases)
[![发布构建](https://img.shields.io/github/actions/workflow/status/65658dsf/StarDeskTop/release.yml?style=flat-square&color=3f9984&label=Build)](https://github.com/65658dsf/StarDeskTop/actions/workflows/release.yml)
[![Stars](https://img.shields.io/github/stars/65658dsf/StarDeskTop?style=flat-square&color=d09845&label=Stars)](https://github.com/65658dsf/StarDeskTop/stargazers)

[**📥 下载 Windows 版**](https://github.com/65658dsf/StarDeskTop/releases/latest) · [**📖 使用指南**](docs/usage.md) · [**💬 反馈**](https://github.com/65658dsf/StarDeskTop/issues)

开发者 **[NingMeng123](https://github.com/65658dsf)**

</div>

## ✨ 功能亮点

| 功能 | 你可以做什么 |
| --- | --- |
| 🍋 内置壁纸 | 在「动态」中预览 4K 壁纸「柠柠 · 星光花嫁」，也可以从五张静态壁纸中挑选一张。 |
| 🌌 独立播放器 | 导入本地视频、动图或图片，也能直接播放 Wallpaper Engine 视频项目。 |
| 🧩 可选扩展 | 读取已运行的 Wallpaper Engine 和本地创意工坊项目，使用它打开场景或网页壁纸。 |
| 🫧 液态玻璃 | 管理窗口和桌面组件共用壁纸取色、柔光高光和边缘折射。移动鼠标即可看到高光变化。 |
| 🕒 桌面组件 | 添加时钟、日历、便签和多个图标分组。卡片能拖动、缩放和收起，重新打开时保留布局。 |
| 📊 系统状态 | 查看 CPU、内存、各个盘符的容量和实时网速。磁盘较多时可用箭头或滚轮翻页。 |
| 🧱 自定义卡片 | 从组件库挑选监控项、时钟、日历、便签或图标分组，拖动排版。可以和「系统状态」同时使用。 |
| 🗂️ 图标整理 | Word、Excel、PowerPoint 和对应的办公文件归入「办公学习」。可以按应用或文件筛选，快捷方式按目标归类。 |
| 📌 手动添加 | 新建自己的分组，添加程序、快捷方式、文档或文件夹，直接在桌面组件中打开。 |
| 📥 软件更新 | 从设置中检查正式版、下载并校验更新包。可按网络地区选择 OpenList 或 GitHub，也可手动指定。 |

<p align="center">
  <img src="docs/ningning-library.png" width="960" alt="StarDesk 壁纸库预览内置动态壁纸「柠柠 · 星光花嫁 4K」，下方可切换动态和静态壁纸" />
</p>

## 🚀 快速开始

1. **下载并打开**。在[最新正式版](https://github.com/65658dsf/StarDeskTop/releases/latest)下载文件名以 `windows-x64.zip` 结尾的便携包，完整解压到可写目录。双击 `StarDesk.exe`，让 `StarDeskEngine.exe` 和它留在同一文件夹。
2. **选择壁纸**。在「壁纸库」点一张缩略图，也可以点「导入壁纸」选择自己的文件。确认预览后点「应用到桌面」。
3. **布置桌面**。在「桌面组件」中点「添加分组」，可以同时打开办公学习、开发工具和游戏等分组。拖动标题栏移动卡片，拖动边缘或角落调整大小。

> 开启图标分组后，Windows 桌面图标默认隐藏。在「设置 → 隐藏桌面图标」中选「显示」即可同时保留两者。

> 已经在使用 StarDesk 1.0.0 或更新版本？打开「设置 → [软件更新](docs/updates.png)」就能检查和下载新版本。更换程序前请先从托盘退出，并保留原来的 `Wallpapers` 文件夹。

> 当前版本面向主显示器。建议从 H.264 编码的 MP4 开始。网页和场景包需要运行中的 Wallpaper Engine，可在「设置」中关闭扩展。

## 📚 更多文档

[使用指南](docs/usage.md) · [软件更新](docs/usage.md#软件更新) · [常见问题](docs/usage.md#常见问题) · [更新记录](https://github.com/65658dsf/StarDeskTop/releases) · [内置壁纸](docs/wallpapers.md)

[组件截图](docs/widgets.png) · [自定义卡片](docs/custom-card.png) · [桌面分组](docs/desktop-groups.png) · [设置](docs/settings.png) · [Wallpaper Engine 控制命令](https://help.wallpaperengine.io/en/functionality/cli.html)

## 🛠️ 本地开发

需要 Windows x64、Rust 稳定版 MSVC 工具链、Visual Studio 的「使用 C++ 的桌面开发」、Windows SDK（含 `rc.exe` 和 `fxc.exe`）以及 Windows 媒体组件。管理界面使用 Win32、Direct3D 11、Direct2D 和 DirectWrite。独立播放器与管理程序一同编译。

在项目根目录打开 PowerShell。

```powershell
cargo fetch --locked
cargo build --locked --bins
cargo run --locked --bin stardesk
```

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked --bins
.\scripts\package.ps1
```

打包脚本将便携包、`latest.json` 和校验文件写入 `dist`。发布新版本和配置大陆镜像见[发布指南](docs/release.md)。

下列实机测试需要可交互的 Windows 桌面。测试使用独立配置，临时显示更新窗口、卡片编辑器、壁纸和组件，结束后会撤下临时窗口。

```powershell
cargo build --release --locked --bin StarDeskEngine
cargo test --release --locked update_ui_roundtrip -- --ignored --nocapture --test-threads=1
cargo test --release --locked builtin_video_roundtrip -- --ignored --nocapture --test-threads=1
cargo test --release --locked board_roundtrip -- --ignored --nocapture --test-threads=1
cargo test --release --locked desktop_roundtrip -- --ignored --nocapture --test-threads=1
```

## ⭐ Star History

<a href="https://www.star-history.com/#65658dsf/StarDeskTop&amp;Date">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://api.star-history.com/svg?repos=65658dsf/StarDeskTop&amp;type=Date&amp;theme=dark" />
    <source media="(prefers-color-scheme: light)" srcset="https://api.star-history.com/svg?repos=65658dsf/StarDeskTop&amp;type=Date" />
    <img src="https://api.star-history.com/svg?repos=65658dsf/StarDeskTop&amp;type=Date" width="800" alt="StarDeskTop 在 GitHub 上的 Star 数量趋势" />
  </picture>
</a>

## ❤️ 感谢贡献者

<a href="https://github.com/65658dsf/StarDeskTop/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=65658dsf/StarDeskTop" alt="StarDeskTop 的 GitHub 贡献者" />
</a>

---

图标分组只保存入口，不移动桌面原文件。配置和便签保存在本机。自动检查更新和网络地区判断可在[软件更新](docs/usage.md#软件更新)中关闭。StarDesk 与 Wallpaper Engine 无官方关联。使用其他来源的壁纸时请确认使用权限。[图标许可](docs/Lucide-LICENSE.txt) · [依赖许可](docs/ThirdPartyNotices.txt)
