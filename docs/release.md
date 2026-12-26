# 发布和同步

## 发布正式版

先在 `Cargo.toml` 中修改版本号，运行 `cargo check` 更新 `Cargo.lock`，并提交这两个文件。可以把更新说明写在 `docs/releases/版本号.md`。在仓库根目录运行以下 PowerShell 命令，使用尚未发布的版本号。

```powershell
$version = (cargo metadata --no-deps --locked --format-version 1 | ConvertFrom-Json).packages[0].version
git push origin main
git tag -a "v$version" -m "StarDesk $version"
git push origin "v$version"
```

[Release 工作流](https://github.com/65658dsf/StarDeskTop/actions/workflows/release.yml)只在推送 `v主版本.次版本.修订号` 标签时构建。它会核对版本号，运行格式检查、Clippy 和测试，再编译两个 Windows x64 程序，发布便携 ZIP、`SHA256SUMS.txt` 和 `latest.json`。如果没有对应的更新说明，GitHub 会生成发布说明。

## 配置 OpenList 镜像

1. **准备目录**。在 OpenList 后台的「存储」确认挂载路径。可将独立存储挂载到 `/stardesktop`。已有 `/xzn` 挂载时，也可以从文件首页进入 `xzn`，新建 `stardesktop` 文件夹。二选一即可。允许访客读取和下载，关闭访客写入。
2. **创建发布账号**。从后台左侧「用户 → 添加」建立专用账号，把基本路径设成上一步的完整目录，只授予读写该目录所需的权限。后续同步需要允许覆盖同名的版本清单。
3. **添加密钥**。在[仓库 Actions 密钥](https://github.com/65658dsf/StarDeskTop/settings/secrets/actions)点击 **New repository secret**，分别创建 `OPENLIST_USERNAME` 和 `OPENLIST_PASSWORD`。以后的正式版会自动同步。工作流也兼容 `OPENLIST_TOKEN`，优先使用专用账号。

> OpenList「设置 → 其他」中的管理令牌可访问全站。优先使用目录受限的发布账号。请勿把任何密钥写进代码、客户端或发布包。

## 补传或手动维护

没有配置密钥时，工作流仍会发布 GitHub 正式版。补齐密钥后进入 [Actions → Release](https://github.com/65658dsf/StarDeskTop/actions/workflows/release.yml)，选择 **Run workflow**，分支选 **main**。这次运行只同步 GitHub 最新正式版。工作流会通过访客下载路径读回每份文件并比较 SHA-256。

手动维护时，将发布页的 ZIP 原样上传到上述目录，再上传 `SHA256SUMS.txt`，最后覆盖 `latest.json`。不要修改 ZIP 的名称或重新压缩。使用 StarDesk 的「设置 → 软件更新 → 中国大陆 → 检查更新」验证镜像。
