# 发布和同步

## 发布正式版

先在 `Cargo.toml` 中修改版本号，运行 `cargo check` 更新 `Cargo.lock`，并提交这两个文件。可以把更新说明写在 `docs/releases/版本号.md`。在仓库根目录运行以下 PowerShell 命令，使用尚未发布的版本号。

```powershell
$version = (cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json).packages[0].version
git push origin main
git tag -a "v$version" -m "StarDesk $version"
git push origin "v$version"
```

[Release 工作流](https://github.com/65658dsf/StarDeskTop/actions/workflows/release.yml)在推送正式版标签时并行构建 Windows x64 和 macOS。要先试跑，选择 **Run workflow** 并勾选 **Build and verify all packages without publishing**。试跑会生成 Actions 构件，不会写入 Release 或 OpenList。勾选 **Only test macOS on an Intel host** 可以单独验证 Intel 环境，也不会发布。

- **Windows** 运行 Rust 检查和测试，生成便携 ZIP 与安装 EXE。在隔离的构建机上静默安装、比对文件、验证便携更新仅提取两个程序，并确认原安装路径仍然有效，模拟用户删除默认素材后升级，最后检查卸载会保留个人文件。
- **macOS** 正式发布使用 Intel 构建机，完整试跑使用 Apple 芯片构建机。两者都分别编译 arm64 和 x86_64，合并通用程序。构建三个 PKG 和一个通用 ZIP，检查架构、应用本地签名和安装内容，分别使用本机兼容的 PKG 和通用 ZIP 验证原位替换与回退，运行程序自检，安装通用 PKG 并验证五个页面和桌面播放器的启动与退出。发布包未使用 Developer ID 签名或公证。
- **发布** 使用 Python 3.11 或更高版本运行 `scripts/release.py --sign`，检查 ZIP 仅包含程序与文档，并核对仓库中的媒体文件，生成 `SHA256SUMS.txt` 与 `latest.json`。清单顶层保留 Windows 便携版字段，`packages` 包含全部六个包。发布说明来自 `docs/releases/版本号.md`。
- **素材清单** 存放在 `scripts/media.json`，程序仅内置路径、大小、校验值和备用的 GitHub 提交号。维护者手动将 `ui/images` 和 `ui/videos` 清单中的七个原文件分别放进 [Wallpapers/Default](https://oss.xzncraft.cn/xzn/StarDesktop/Wallpapers/Default) 下的 `images` 和 `videos`。更新素材时使用新文件名，并更新清单、备用提交号、`src/lib.rs` 和 Mac 自检。发布工作流只同步安装包、便携包和版本信息。两个平台均从空目录打包，勿把本地 `dist` 整个目录上传。

## 更新签名

发布工作流在 Ubuntu 上使用 OpenSSL 3 和 Actions 密钥 `STARDESK_UPDATE_SIGNING_KEY`（Base64 编码的 Ed25519 PKCS#8 DER）。客户端内置 `src/update-key.txt` 中的公钥。工作流核对公钥后，对每个包的版本、文件名、字节数和 SHA-256 一起签名。密钥缺失或不匹配会中止发布。不要随意删除或覆盖密钥，换钥前需要用旧密钥发布能识别新公钥的过渡版本。

## 配置 OpenList 镜像

1. **确认目录**。大陆镜像使用 [`/xzn/StarDesktop`](https://oss.xzncraft.cn/xzn/StarDesktop)。对象存储区分大小写。访客可以读取和下载，不能上传。
2. **创建发布账号**。从后台左侧「用户 → 添加」建立专用账号，把基本路径设成 `/xzn/StarDesktop`，只授予读写该目录所需的权限。后续同步需要允许覆盖同名的版本清单。
3. **添加密钥**。在[仓库 Actions 密钥](https://github.com/65658dsf/StarDeskTop/settings/secrets/actions)点击 **New repository secret**，分别创建 `OPENLIST_USERNAME` 和 `OPENLIST_PASSWORD`。以后的正式版会自动同步。工作流也兼容 `OPENLIST_TOKEN`，优先使用专用账号。

> OpenList「设置 → 其他」中的管理令牌可访问全站。优先使用目录受限的发布账号。请勿把任何密钥写进代码、客户端或发布包。

### 下载加速与上传超时

客户端仍通过 OpenList 获取文件。挂载的「自定义主机」指向 `https://oss-ap-gz.xzncraft.cn`，由 EdgeOne 从广州 COS 分发文件。OpenList 路径 `/xzn/StarDesktop/` 对应桶内的 `/StarDesktop/`。上传继续使用原有 COS 端点。

如果上传进度到达 100% 后提示 554，先刷新目录并核对文件大小和 SHA-256。文件可能已写入，只有应答超时。EdgeOne 对 `oss.xzncraft.cn` 的 `/api/fs/put`、`/api/fs/form` 和分片上传的 `init`、`chunk`、`complete` 接口单独设置 120 秒 HTTP 应答超时。工作流会在上传后通过访客入口校验内容。

## 补传或手动维护

没有配置 OpenList 密钥时，工作流仍会发布 GitHub 正式版。补齐密钥后进入 [Actions → Release](https://github.com/65658dsf/StarDeskTop/actions/workflows/release.yml)，选择 **Run workflow**，分支选 **main**，保持两项测试选项均未勾选。这次运行只同步 GitHub 最新正式版。工作流会通过访客下载路径读回每份文件并比较 SHA-256。

手动维护时，将发布页的两份 ZIP、一个安装 EXE 和三份 PKG 原样上传到上述目录，再上传 `SHA256SUMS.txt`，最后覆盖 `latest.json`。请保留所有包的原始文件名和内容。使用 StarDesk 的「设置 → 软件更新 → 中国大陆 → 检查更新」验证镜像。
