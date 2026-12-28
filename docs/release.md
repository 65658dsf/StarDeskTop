# 发布与镜像校验

## 发布正式版

先在 `Cargo.toml` 中修改版本号，运行 `cargo check` 更新 `Cargo.lock`，并提交这两个文件。可以把更新说明写在 `docs/releases/版本号.md`。在仓库根目录运行以下 PowerShell 命令，使用尚未发布的版本号。

```powershell
$version = (cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json).packages[0].version
git push origin main
git tag -a "v$version" -m "StarDesk $version"
git push origin "v$version"
```

[Release 工作流](https://github.com/65658dsf/StarDeskTop/actions/workflows/release.yml)在推送正式版标签时并行构建 Windows x64、Windows x86 和 macOS。要先试跑，选择 **Run workflow** 并勾选 **Build and verify all packages without publishing**。试跑会生成 Actions 构件，不会写入 Release 或 OpenList。勾选 **Only test macOS on an Intel host** 可以单独验证 Intel 环境，也不会发布。

- **Windows** 在两个独立的构建机上分别测试 `x86_64-pc-windows-msvc` 和 `i686-pc-windows-msvc`，各生成便携 ZIP 与安装 EXE。在隔离的构建机上静默安装、比对文件、验证便携更新仅提取两个程序，并确认原安装路径仍然有效，模拟用户删除单张默认图和整个壁纸目录后升级，验证已有导入、散放的个人壁纸和显式更新都不会触发下载，最后检查卸载会保留个人文件。
- **macOS** 正式发布使用 Intel 构建机，完整试跑使用 Apple 芯片构建机。两者都分别编译 arm64 和 x86_64，合并通用程序。构建三个 PKG 和一个通用 ZIP，检查架构、应用本地签名和安装内容，分别使用本机兼容的 PKG 和通用 ZIP 验证原位替换与回退，运行程序自检，安装通用 PKG，验证全部页面、桌面方案的各个选项卡、菜单栏和桌面播放器的启动与退出。移走整个壁纸目录后再次安装，确认升级不会补回默认壁纸。发布包未使用 Developer ID 签名或公证。
- **发布** 使用 Python 3.11 或更高版本运行 `scripts/release.py --sign`，检查 ZIP 仅包含程序与文档，并核对仓库中的媒体文件，生成 `SHA256SUMS.txt` 与 `latest.json`。清单顶层保留 Windows 便携版字段，`packages` 包含全部八个包。`windows_installer` 和 `windows_portable` 继续用于 x64，`windows_x86_installer` 和 `windows_x86_portable` 专供 x86。发布前核对两个 ZIP 中主程序和播放器的 PE 架构。发布说明来自 `docs/releases/版本号.md`。
- **素材清单** 存放在 `scripts/media.json`，程序仅内置路径、大小、校验值和备用的 GitHub 提交号。[Wallpapers/Default](https://oss.xzncraft.cn/xzn/StarDesktop/Wallpapers/Default) 是独立挂载的默认壁纸目录。请核对其中的五张静态图、视频和封面与清单一致。更新素材时使用新文件名，并更新清单、备用提交号、`src/lib.rs` 和 Mac 自检。发布工作流不会修改壁纸。两个平台均从空目录打包，勿把本地 `dist` 整个目录上传。

## 更新签名

发布工作流在 Ubuntu 上使用 OpenSSL 3 和 Actions 密钥 `STARDESK_UPDATE_SIGNING_KEY`（Base64 编码的 Ed25519 PKCS#8 DER）。客户端内置 `src/update-key.txt` 中的公钥。工作流核对公钥后，对每个包的版本、文件名、字节数和 SHA-256 一起签名。密钥缺失或不匹配会中止发布。不要随意删除或覆盖密钥，换钥前需要用旧密钥发布能识别新公钥的过渡版本。

## 核对下载源

更新包按下载源和版本号分目录。每个正式版目录应包含三份 ZIP、两个安装 EXE、三份 PKG、`SHA256SUMS.txt` 和 `latest.json`。请保持文件名和内容与 GitHub Release 一致。

| 来源 | 1.1.0 目录示例 |
| --- | --- |
| 中国大陆首选 | [CNB/v1.1.0](https://oss.xzncraft.cn/xzn/StarDesktop/CNB/v1.1.0) |
| 中国大陆备用 | [GitHub-Mirror/v1.1.0](https://oss.xzncraft.cn/xzn/StarDesktop/GitHub-Mirror/v1.1.0) |
| 其他地区 | [GitHub Release v1.1.0](https://github.com/65658dsf/StarDeskTop/releases/tag/v1.1.0) |

大陆客户端从 OpenList 的 `CNB` 和 `GitHub-Mirror` 目录中取最新正式版，忽略预发布目录。清单版本必须与目录一致。直连客户端从 GitHub 的 `releases/latest/download/latest.json` 获取版本，再从对应标签下载。

## 发布后检查

OpenList 通过 Releases 挂载展示文件。GitHub 正式发布后，[Sync CNB](https://github.com/65658dsf/StarDeskTop/actions/workflows/sync-cnb.yml) 会通过仓库密钥 `CNB_RELEASE_TRIGGER_TOKEN` 通知 CNB 校验签名并同步同一标签和十个原始文件。需要重试时，可在该工作流选择 **Run workflow**，填写已发布的标签。工作流不登录 OpenList，也不直接写入存储桶。

正式发布后，`scripts/mirror.ps1` 以访客身份从两个挂载下载文件，逐个对比 SHA-256。一处尚未同步时会给出警告，两处均未通过则检查失败。可以在 [Actions → Release](https://github.com/65658dsf/StarDeskTop/actions/workflows/release.yml) 选择 **Run workflow**，分支选 **main**，保持两项测试均未勾选，重新核对最新正式版。此操作不会重新发布。
