# Coursebox · 学堂在线下载器

非官方跨平台桌面客户端。按章节保存你有权下载的课程视频、字幕和课件。下载一门课时，可以继续解析下一门课。

## 快速开始

1. 从 [Releases](https://github.com/liumkssqtt/xuetangx-downloader/releases) 选择对应版本：Windows x64 双击 `coursebox-windows-x64.exe`；Linux x64 解压 `.tar.gz` 后运行 `./coursebox`（需要桌面环境和 Noto CJK 字体）；macOS 按 Intel 或 Apple Silicon 选择 `.dmg`，将应用拖入「应用程序」。macOS 包未经过 Apple 公证。无需安装 Python。
2. 在浏览器中登录学堂在线，确认能正常进入目标课程。将本站的 Cookie 导出为 Netscape 文本格式，点击「选择 Cookie」导入，或将文件命名为 `next.xuetangx.com_cookies.txt` 放在程序旁。
3. 打开「新建任务」，粘贴学习空间的课时链接，按回车解析。支持 `www.xuetangx.com` 和 `next.xuetangx.com` 下的 `/learn/space/` 链接，不是课程介绍页。
4. 选择保存位置、章节、资源和画质，点击「开始下载」。默认取可检测的最高画质；手动选档时不自动降级。预估大小不含附件。
5. 在「下载管理」中分别暂停、继续或取消任务。所有课程共享 1–6 个并发下载名额。关闭程序后，可在「任务历史」恢复选课和路径，再次开始下载。

**Cookie 相当于登录凭据。** 不要将它发给他人、上传到仓库或贴到问题报告。历史记录包含课程和本地路径，也请勿公开。仅用于平台及版权方允许的下载。

## 推荐工具：Get cookies.txt LOCALLY

Chrome 用户可从 [Chrome 网上应用店安装 Get cookies.txt LOCALLY](https://chromewebstore.google.com/detail/get-cookiestxt-locally/cclelndahbckbenkjhflpdbgdldlbecc)。这是可选的第三方扩展，安装前请检查名称和权限。

1. 登录学堂在线，打开能正常播放的课程页面。
2. 点击扩展，仅导出当前学堂在线站点的 Cookie，选择 Netscape 格式。**不要导出所有网站的 Cookie。**
3. 在 Coursebox 中点击「选择 Cookie」或「更换 Cookie」，选择刚导出的 `.txt` 文件，再解析课程。登录过期后重新导出即可。

## 文件与排错

- 新课程按课程名创建子目录，已有的编号目录继续沿用。升级画质保留原文件。
- 续传依赖服务器支持分段请求和有效的文件校验信息。不要删除 `.part` 及对应校验文件；资源变更时可能从头下载。
- `80019`：网站没有返回本期课程目录。先核对账号与选课期次；如果浏览器能看，重新导出 Cookie 并重试。
- 仅处理可用的 HTTPS MP4 和可识别附件。网页能播放不代表存在对应的下载源；部分课程没有独立字幕或课件。

## 开发与检查

在 Windows 上安装 Rust stable（MSVC）、Visual Studio C++ 构建工具和 Windows SDK。运行 `cargo build --release --locked`，产物为 `target/release/coursebox.exe`。

在 Git Bash 中准备工具并运行与 GitHub Actions 相同的检查：

```bash
rustup component add rustfmt clippy
cargo install --locked cargo-nextest --version 0.9.104
cargo install --locked cargo-deny --version 0.18.4
cargo install --locked typos-cli --version 1.36.2
bash scripts/check.sh
```

如需本地自动检查，在没有自定义 Git 钩子的仓库中执行 `cp -n .githooks/pre-commit .git/hooks/pre-commit`。提交前会检查暂存区、格式、Clippy 警告、拼写、依赖来源、测试和发布构建。推送到 main、推送版本标签或提交 PR 时，工作流会在 Windows、Linux 和两种架构的 macOS 上检查。推送 `v*` 标签后，四个构建全部成功才会创建 Release 和 SHA256SUMS.txt。

默认测试不需要登录。`cargo test --release --locked -- --ignored --test-threads=1` 会访问特定真实课程并下载测试视频，需要在项目根目录提供匹配的 Cookie 和部分本地课程样本，可能受课程权限、文件更新影响。不要在 CI 中提供个人凭据。
