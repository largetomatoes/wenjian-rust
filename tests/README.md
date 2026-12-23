# 问间 Rust 0.2 验收

在项目根目录执行。请使用独立的测试资料库。fixtures 中的书籍为测试样本。

## 资料和阅读器

- 在 Mac 上运行 `cargo test --locked --bin wenjian-local` 与 `cargo test --locked --features mobile --bin wenjian-local`。加 `-- --ignored` 可另测回环 WebDAV 与临时钥匙串条目，使用虚构账号，不需要坚果云账号。
- 用 `node --test tests/navigation.mjs` 验证目录与翻页。用 `WENJIAN_TEST_MAC_APP=/path/to/Wenjian.app/Contents/MacOS/WenjianLocal ./test-mac.sh` 测指定的候选包。将末尾脚本换成 `./test-scale.sh` 可测试合成长书，额外设置 `WENJIAN_SOAK_SECONDS=120` 可延长运行。
- 用 `python3 tests/mac-upgrade.py /path/to/old/Wenjian.app /path/to/new/Wenjian.app` 先由旧包写入测试资料，再让新包重新打开。
- 在 0.1、0.2 源码目录分别执行 `cargo build --locked --features windows-desktop --bin wenjian-windows`，单独留好两份可执行文件。使用 Mac 构建得到的程序配合 Playwright 和 Chrome，执行 `node tests/local-upgrade.cjs 旧程序 新程序 target/windows-resources`。第三个参数是 Windows 构建准备的资源目录，包含 pdf/build。每个窗口尺寸有独立的临时目录。覆盖两本原书的字节、过程笔记、两篇笔记板、未提交的草稿、重排后的原文定位以及再次启动。该测试使用本机 Rust 服务，不代表 Windows WebView2 或 Android 系统已验证。
- `portable-reader.js` 在应用页面里运行，参数为测试 PDF 和 EPUB 的 base64 字符串。用它检查高亮、摘录、共同批注、换页和恢复。对错误草稿、过期副本的操作必须被拒绝。

## 安装与升级

- `python3 tests/verify-release.py 交付目录` 在 Mac 检查五份文件，并生成 SHA256 清单。需要 Android 构建工具、JDK 和 Xcode。生成后请单独保留已验收的清单，核对下载时不要重新生成。
- `windows-upgrade.cjs` 在一次性 Windows CI 中使用 old.exe 与 candidate.exe，安装到独立目录，检查旧资料、升级、阅读和托盘。需要 WebView2 及 playwright-core。
- `android-upgrade.sh` 在一次性 Linux CI 模拟器上使用 old.apk 与 candidate.apk。先在旧版建立卡片并尝试导入 PDF。若 0.1 遭遇系统存储错误（os error 13），记录失败，升级后再导入同一文件。若旧版导入成功，则要求新版读出旧笔记。两种路径都检查卡片、欢迎页状态、后台恢复及强制关闭后再次打开的笔记。请勿在个人设备运行。
- iPhone 和 iPad 需分别验证。模拟器检查不能代替签名真机、系统文件选取、实体键盘和真实云服务验收。
