<div align="center">

<img src="ui/logo.svg" width="88" alt="StarDesk 星轨图标" />

# StarDesk

**工作、游戏、休息，一键换好整张桌面。**

在 Windows 和 macOS 上组合壁纸、桌面组件和图标分组，按时间或运行中的程序切换。

[![最新正式版](https://img.shields.io/github/v/release/65658dsf/StarDeskTop?style=flat-square&color=7974dc&label=Release)](https://github.com/65658dsf/StarDeskTop/releases/latest)
[![下载量](https://img.shields.io/github/downloads/65658dsf/StarDeskTop/total?style=flat-square&color=508bcc&label=Downloads&cacheSeconds=1800)](https://github.com/65658dsf/StarDeskTop/releases)
[![发布构建](https://img.shields.io/github/actions/workflow/status/65658dsf/StarDeskTop/release.yml?style=flat-square&color=3f9984&label=Build)](https://github.com/65658dsf/StarDeskTop/actions/workflows/release.yml)
[![Stars](https://img.shields.io/github/stars/65658dsf/StarDeskTop?style=flat-square&color=d09845&label=Stars)](https://github.com/65658dsf/StarDeskTop/stargazers)

[**📥 下载客户端**](https://github.com/65658dsf/StarDeskTop/releases/latest) · [**☁️ 大陆镜像**](https://oss.xzncraft.cn/xzn/StarDesktop) · [**📖 使用指南**](docs/usage.md) · [**💬 反馈**](https://github.com/65658dsf/StarDeskTop/issues)

开发者 **[NingMeng123](https://github.com/65658dsf)**

</div>

## ✨ 功能亮点

| 功能 | 你可以做什么 |
| --- | --- |
| 🎭 [桌面方案](docs/usage.md#桌面方案) | 从工作、游戏或夜间模板起步，保存壁纸、组件、分组和播放设置，在托盘或菜单栏一键切换。 |
| 🖥️ 多显示器 | 为每块屏幕单独选壁纸，把同一画面同步到多屏，或把一张壁纸铺满整个桌面。 |
| 🔄 壁纸轮播 | 自定义播放顺序、间隔和昼夜起始时间。列表留空时优先轮播收藏。 |
| 🔋 节能播放 | 全屏或锁屏时自动暂停，使用电池时可降到 15 FPS。预览和桌面能分别限帧。 |
| 🎞️ 壁纸库 | 导入图片、GIF 和视频，按标签搜索、悬停预览或查看媒体信息。Windows 还可接入 Wallpaper Engine。 |
| 🧩 桌面组件 | 添加时钟、日历、便签、天气、待办、倒计时、番茄钟和媒体控制，分别调整字体、颜色、透明度、圆角和玻璃效果。 |
| 📊 性能监控 | 查看 CPU、内存、磁盘、网速和 GPU 使用率。Windows 还可用自定义卡片自由排版。 |
| 🗂️ 图标分组 | 把常用应用、文件夹和文档放在一起，拖动卡片对齐，改错布局可以撤销。 |
| ⌨️ [全局快捷键](docs/usage.md#全局快捷键) | 不打开主窗口就能切换壁纸和方案、暂停播放或隐藏组件。 |
| 📋 [剪贴板历史](docs/usage.md#剪贴板历史) | Windows 上按 `Win + V` 找回复制过的文字和图片，收藏常用内容，定时清理其他记录。 |
| 📸 [截图与录屏](docs/usage.md#截图和标注) | Windows 上单击选窗口，拖动框选区域。可以标注截图、放大取色，也能录制 MP4 或 GIF。 |
| 📦 [配置备份](docs/usage.md#配置备份与恢复) | 把方案、布局、分组、收藏、便签和待办导出为 JSON。恢复前程序会另存当前配置。 |

<p align="center">
  <img src="docs/desktop-profiles.png" width="960" alt="StarDesk 的桌面方案页，工作模式每天 08:30 启用，游戏模式跟随 Steam，夜间模式每天 22:00 启用" />
</p>

> **Windows 1.2.0** 新增剪贴板历史、截图和录屏。新功能默认关闭，在「桌面方案 → 工具」按需开启。按 `Win + Shift + S` 截图，按 `Win + Shift + R` 录屏。三组快捷键都能更改。[查看更新说明](docs/releases/1.2.0.md)

## 🚀 快速开始

1. **选一个包**。从[最新正式版](https://github.com/65658dsf/StarDeskTop/releases/latest)或[大陆镜像](https://oss.xzncraft.cn/xzn/StarDesktop)下载符合下表的文件。安装包双击运行，便携版先完整解压到可写文件夹。
2. **应用壁纸**。打开 StarDesk，在「壁纸库」选择一张壁纸或导入自己的文件，预览后点「应用到桌面」。
3. **布置桌面**。在「桌面组件」打开时钟或便签，在「图标整理」里把常用分组放到桌面。在「桌面方案」里保存这套布局，以后可以从托盘或菜单栏切回来。

| 设备 | 安装包文件名结尾 | 便携包文件名结尾 |
| --- | --- | --- |
| Windows x64 | `windows-x64-setup.exe` | `windows-x64.zip` |
| Windows x86（32 位） | `windows-x86-setup.exe` | `windows-x86.zip` |
| Mac 搭载 Apple 芯片 | `macos-arm64.pkg` | `macos-universal.zip` |
| Mac 搭载 Intel 处理器 | `macos-x64.pkg` | `macos-universal.zip` |
| Mac 通用版 | `macos-universal.pkg` | `macos-universal.zip` |

> Mac 需要 macOS 13 或更高版本。三种安装包共用一份通用便携版。当前 Mac 版未使用 Apple Developer ID 签名和公证，系统可能拦截首次打开。请先核对下载来源和 SHA-256。

> 在 Windows 的「设置 → 系统 → 关于」查看系统类型。64 位选 x64，32 位选 x86。后续更新沿用已安装程序的架构。

> 安装包和便携包都不含默认壁纸。已有壁纸或正在升级时会跳过下载。离线也可以先导入本地文件，联网后在「设置」点「补齐默认壁纸」。

> 从 1.0.0 或 1.0.1 升级需要[手动更新一次](docs/usage.md#软件更新)。从 1.0.2 开始，安装版沿用原目录，便携版跟随程序当前位置。自动更新会保留 `Wallpapers` 目录和已删除默认壁纸的选择。

> Windows 启用图标分组后默认隐藏原桌面图标，可在设置中更改。Mac 保留访达图标。Windows 可用 Wallpaper Engine 扩展打开场景和网页项目，两端播放本地图片和视频都无需安装该扩展。

## 📚 更多文档

[使用指南](docs/usage.md) · [桌面方案](docs/usage.md#桌面方案) · [播放与屏幕](docs/usage.md#轮播节能与多显示器) · [剪贴板与截图](docs/usage.md#windows-剪贴板与截图) · [软件更新](docs/usage.md#软件更新) · [常见问题](docs/usage.md#常见问题) · [更新记录](https://github.com/65658dsf/StarDeskTop/releases) · [内置壁纸](docs/wallpapers.md)

[壁纸库](docs/ningning-library.png) · [组件截图](docs/widgets.png) · [自定义卡片](docs/custom-card.png) · [桌面分组](docs/desktop-groups.png) · [设置](docs/settings.png) · [Wallpaper Engine 控制命令](https://help.wallpaperengine.io/en/functionality/cli.html)

## 🛠️ 本地开发

**Windows** 在 x64 开发机上构建 x64 和 x86 包。需要 Rust 稳定版 MSVC 工具链、Visual Studio 的「使用 C++ 的桌面开发」、Windows SDK（含 `rc.exe` 和 `fxc.exe`）以及 Windows 媒体组件。管理界面使用 Win32、Direct3D 11、Direct2D 和 DirectWrite。独立播放器与管理程序一同编译。

在项目根目录打开 PowerShell。打包脚本优先使用带简繁中文语言文件的本地 Inno Setup。缺少这些文件时，脚本会从 NuGet 下载并校验 Inno Setup 7.1.1，缓存在 Cargo 构建目录中。只构建便携包可加 `-PortableOnly`，跳过这一步。

```powershell
cargo fetch --locked
cargo build --locked --bins
cargo run --locked --bin stardesk
```

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
rustup target add i686-pc-windows-msvc
cargo test --locked --target i686-pc-windows-msvc
.\scripts\package.ps1 -Architecture x64
.\scripts\package.ps1 -Architecture x86
```

Windows 打包脚本把 ZIP 和安装 EXE 写入 `dist`，默认构建 x64。

在可交互的 Windows 环境里，可用隐藏窗口检查方案切换、播放器、按键录制、导入重试和界面布局。每项测试单独运行，使用 `.tools/test-进程号-时间戳` 里的独立配置。播放器测试模拟两块屏幕，默认不联网。

```powershell
foreach ($test in 'profiles_roundtrip', 'outputs_test::outputs_roundtrip', 'media_outputs_roundtrip', 'import_roundtrip', 'gallery_roundtrip', 'studio_roundtrip', 'review_test::review_roundtrip', 'shutdown_roundtrip') {
    cargo test --locked --bin stardesk $test -- --ignored --nocapture --test-threads=1
    if ($LASTEXITCODE) { throw "$test failed" }
}
```

下列实机测试需要可交互的 Windows 桌面。测试使用独立配置，临时显示更新窗口、卡片编辑器、壁纸和组件，结束后会撤下临时窗口。

```powershell
cargo build --release --locked --bin StarDeskEngine
cargo test --release --locked update_ui_roundtrip -- --ignored --nocapture --test-threads=1
cargo test --release --locked builtin_video_roundtrip -- --ignored --nocapture --test-threads=1
cargo test --release --locked board_roundtrip -- --ignored --nocapture --test-threads=1
cargo test --release --locked desktop_roundtrip -- --ignored --nocapture --test-threads=1
```

**macOS** 需要 Xcode、Rust 稳定版和 Python 3。AppKit、SwiftUI 和 AVFoundation 负责界面与播放，Rust 负责壁纸目录、MPKG 解析和图标分类。

```bash
rustup target add aarch64-apple-darwin x86_64-apple-darwin
cargo test --locked --lib
bash scripts/package-macos.sh
ditto -x -k dist/StarDesk-*-macos-universal.zip target/preview
open target/preview/StarDesk.app
```

两个平台的包都放在 `dist`。GitHub Actions 收齐八个包后统一生成校验文件和更新清单。发布版本和配置大陆镜像见[发布指南](docs/release.md)。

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

Windows 剪贴板历史仅在启用后收集，用当前账户加密保存在本机，不随配置备份导出。

图标分组只保存入口，不移动桌面原文件。配置和便签保存在本机。Windows 天气组件默认使用系统位置在本机匹配城市，可在[天气城市](docs/usage.md#天气城市与自动定位)中关闭自动定位。天气由 [Open-Meteo](https://open-meteo.com/) 提供，Windows 备用预报来自 [MET Norway](https://api.met.no/)。自动检查更新和网络地区判断可在[软件更新](docs/usage.md#软件更新)中关闭。StarDesk 与 Wallpaper Engine 无官方关联。使用其他来源的壁纸时请确认使用权限。[图标许可](docs/Lucide-LICENSE.txt) · [依赖许可](docs/ThirdPartyNotices.txt)
