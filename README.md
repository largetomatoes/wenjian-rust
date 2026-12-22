# 问间 Rust

问间是西林 sirens 制作的思路型阅读与笔记软件。它把问题图、PDF／EPUB 阅读、原文高亮、过程笔记、笔记板和文稿放在一起，资料默认保存在设备上。

[下载 0.2](https://github.com/largetomatoes/wenjian-rust/releases/tag/v0.2)

| 平台 | 下载文件 | 安装条件 |
| --- | --- | --- |
| Windows | `Wenjian-Rust-0.2-Windows-x64-Setup.exe` | Windows 10／11 x64，使用 [WebView2 Evergreen Runtime](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution) |
| Mac | `Wenjian-Rust-0.2-macOS-arm64.zip` | Apple 芯片，macOS 13 及以上。解压后将应用拖到「应用程序」。如系统拦截，可先核对发布页的 SHA256，再按 [Apple 的说明](https://support.apple.com/zh-cn/102445)打开。此构建未通过 Apple 公证 |
| Android | `Wenjian-Rust-0.2-Android-arm64.apk` | Android 9 及以上的 ARM64 设备，使用新版 Android System WebView |
| iPhone／iPad | `Wenjian-Rust-0.2-iOS-Simulator-arm64.zip` 与 `Wenjian-Rust-0.2-iOS-Unsigned.ipa` | 对应 iOS／iPadOS 18 及以上。模拟器包用于 Apple 芯片 Mac。真机 IPA 需要 [Apple 签名和分发配置](https://developer.apple.com/documentation/xcode/distributing-apps-to-your-development-devices) |

## 更新和资料

- 从 Rust 0.1 升级前先备份。Mac 退出后替换「应用程序」中的原 App。Windows 退出后选择原安装目录，Android 使用同签名的 APK 覆盖安装。保留旧设备和原资料，确认新设备可以打开书和笔记后再整理副本。
- 经典版 3.x 与 Rust 版分别维护。请勿直接替换经典版或把两个版本的云目录混用。[经典版入口](https://github.com/largetomatoes/wenjian-software/releases)
- 可在「设置 → 坚果云同步」使用第三方应用密码。Rust 版手动上传书和笔记到独立的 WenjianRust-v1 资料库。另一台设备检查版本、下载副本并切换资料库。存在不同的编辑版本时先核对，当前没有自动合并。
- 移动端使用本机资料库，扫描件 OCR、桌面文件夹整库恢复与 Zotero 仍需在电脑完成。iOS 原生测试版和经典网页版的资料不互通。

## 构建

- **Mac** 安装 Rust、Xcode 命令行工具和 CMake，运行 `./build-mac.sh`。脚本为当前机器架构构建离线 OCR、应用和 ZIP。
- **Windows** 在 Mac 安装 Rust 的 `x86_64-pc-windows-gnu` 目标、MinGW-w64、NSIS 和 Python 3，运行 `./build-windows.sh`。[Windows 构建与使用说明](windows/README.md)
- **Android 和 iOS** 运行 `./build-android.sh` 或 `./build-ios.sh`。[移动端构建与签名说明](mobile/README.md)

构建产物默认放在「交付」。发行源码与 GitHub 上的 [v0.2 标签](https://github.com/largetomatoes/wenjian-rust/tree/v0.2)对应。

## 作者与许可

作者为西林 sirens。代码、署名与品牌使用按 [项目许可](LICENSE)、[附加条款](ADDITIONAL_TERMS.md)和 [品牌政策](TRADEMARK.md)执行。依赖保留各自的许可证。[第三方组件说明](THIRD_PARTY_NOTICES.md)

[问间原项目](https://github.com/largetomatoes/wenjian-software)
