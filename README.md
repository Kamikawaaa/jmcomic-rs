# JMComic Downloader

这是由 Kamikawa 独立开发和维护的 JMComic 下载器，包含 Rust 命令行工具与 Tauri 图形界面，支持 Windows、Linux 和 Android。项目支持查询作品与章节、并发下载、失败重试、代理与 Cookie 配置、图片分片还原，并可导出图片目录、ZIP 或 PDF。

本项目以独立仓库发布，当前实现下载和基础作品/章节信息查询。搜索、账号、收藏夹、评论、移动端 API 和插件接口不在当前功能范围内。

## 编译与安装

安装 Rust 后，在项目目录运行：

```sh
cargo install --path .
```

也可以运行 `cargo build --release` 生成本地可执行文件。Linux 和 macOS 文件为 `target/release/jmcomic-rs`，Windows 文件为 `target/release/jmcomic-rs.exe`。GitHub Release 工作流可为 Windows、macOS 和 Linux 打包二进制文件。

## 使用方法

下载一个本子及其全部章节：

```sh
jmcomic-rs download 123456
```

直接下载指定章节，或只下载本子中的一个章节：

```sh
jmcomic-rs download p456789
jmcomic-rs download 123456 --chapter 456789
```

选择 ZIP 或 PDF 导出格式：

```sh
jmcomic-rs download 123456 --format zip
jmcomic-rs download 123456 --format pdf
```

支持数字 ID、`JM` 前缀 ID、章节 `p` 前缀和本子/章节 URL。一次可以传入多个下载目标。

查看本子及章节列表：

```sh
jmcomic-rs info 123456
```

文件默认保存到 `downloads/`。已存在且非空的图片会跳过。图片并发数默认为 3。

## 配置

生成 TOML 配置文件：

```sh
jmcomic-rs init-config
```

```toml
site_url = "https://18comic.vip"
output_dir = "downloads"
concurrency = 3
retries = 3
timeout_seconds = 30
output_format = "images" # images, zip, pdf
# proxy = "http://127.0.0.1:7890"
# cookies = "key=value; key2=value2"
```

通过 `--config path/to/file.toml` 或环境变量 `JM_OPTION_PATH` 指定配置文件。命令行参数会覆盖文件中的相应设置。也可直接传入 `--site-url`、`--proxy` 和 `--cookies`。

网站域名可能变化，可在配置中修改 `site_url`。站点访问可能需要可用代理或 Cookie。遇到 Cloudflare 验证页面时，程序会报错提示，不会把验证页面保存为图片。

## 图形界面

图形界面使用 Tauri 2、React 和现有 Rust 下载核心，支持输入 JM 号或链接、查询章节、下载图片、ZIP 或 PDF，并显示下载进度。

在 Windows 或 Linux 上安装 Node.js 与 Rust 后，在项目目录运行：

```sh
cd gui
npm ci
npm run tauri:dev
```

构建当前电脑对应平台的安装包：

```sh
npm run tauri:build
```

Linux 需要安装 Tauri 2 所需的 WebKitGTK、GTK 和 AppIndicator 开发库。构建产物位于 `gui/src-tauri/target/release/bundle/`。Windows 安装包应在 Windows 环境构建。

Android ARM64 测试包可在 [GitHub Releases](https://github.com/Kamikawaaa/jmcomic-rs/releases) 下载。自行构建需要 Android SDK、Android NDK 和 Rust Android target，并设置 `ANDROID_HOME` 与 `NDK_HOME`。在 `gui` 目录首次生成 Android 工程并构建 APK：

```sh
npm run tauri:android:init
CARGO_PROFILE_DEV_STRIP=debuginfo \
CARGO_TARGET_AARCH64_LINUX_ANDROID_RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384" \
  npm run tauri:android:build:debug -- --target aarch64
```

这条命令会在 `gui/src-tauri/gen/android/app/build/outputs/apk/universal/debug/` 生成使用 Android 调试签名的 APK。

桌面版默认把文件保存到应用数据目录，Android 版默认保存到应用专属外部存储的 `Download/JMComic/downloads` 目录。Android 系统会将此目录与应用隔离，卸载应用会删除其中的文件。桌面版可以在界面里选择其他目录。

## 开发者

开发者昵称为 Kamikawa。GitHub 账号为 [@Kamikawaaa](https://github.com/Kamikawaaa)，项目仓库位于 [Kamikawaaa/jmcomic-rs](https://github.com/Kamikawaaa/jmcomic-rs)。

## 许可证与致谢

本项目采用 MIT 许可证。下载流程参考了 hect0x7 的 [JMComic-Crawler-Python](https://github.com/hect0x7/JMComic-Crawler-Python)。版权声明见 [LICENSE](LICENSE)。
