# 问间 Rust

问间是西林 sirens 制作的思路型阅读与笔记软件。它把问题图、PDF／EPUB 阅读、原文高亮、过程笔记、笔记板和文稿放在一起，资料默认保存在设备上。

[下载 0.1](https://github.com/largetomatoes/wenjian-rust/releases/tag/v0.1)

| 平台 | 下载文件 | 安装条件 |
| --- | --- | --- |
| Windows | `Wenjian-Rust-0.1-Windows-x64-Setup.exe` | Windows 10／11 x64，使用 [WebView2 Evergreen Runtime](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution) |
| Mac | `Wenjian-Rust-0.1-macOS-arm64.zip` | Apple 芯片，macOS 13 及以上。解压后将应用拖到「应用程序」。如系统拦截，可先核对发布页的 SHA256，再按 [Apple 的说明](https://support.apple.com/zh-cn/102445)打开。此构建未通过 Apple 公证 |
| Android | `Wenjian-Rust-0.1-Android-arm64.apk` | Android 9 及以上的 ARM64 设备，使用新版 Android System WebView |
| iPhone／iPad | `Wenjian-Rust-0.1-iOS-Simulator-arm64.zip` 与 `Wenjian-Rust-0.1-iOS-Unsigned.ipa` | 对应 iOS／iPadOS 18 及以上。模拟器包用于 Apple 芯片 Mac。真机 IPA 需要 [Apple 签名和分发配置](https://developer.apple.com/documentation/xcode/distributing-apps-to-your-development-devices) |

移动端 0.1 使用本机资料库，坚果云同步、桌面整库迁移、扫描件 OCR 和 Zotero 尚未接入。

## 构建

- **Mac** 安装 Rust、Xcode 命令行工具和 CMake，运行 `./build-mac.sh`。脚本为当前机器架构构建离线 OCR、应用和 ZIP。
- **Windows** 在 Mac 安装 Rust 的 `x86_64-pc-windows-gnu` 目标、MinGW-w64、NSIS 和 Python 3，运行 `./build-windows.sh`。[Windows 构建与使用说明](windows/README.md)
- **Android 和 iOS** 运行 `./build-android.sh` 或 `./build-ios.sh`。[移动端构建与签名说明](mobile/README.md)

构建产物默认放在「交付」。发行源码与 GitHub 上的 [v0.1 标签](https://github.com/largetomatoes/wenjian-rust/tree/v0.1)对应。

## 作者与许可

作者为西林 sirens。代码、署名与品牌使用按 [项目许可](LICENSE)、[附加条款](ADDITIONAL_TERMS.md)和 [品牌政策](TRADEMARK.md)执行。依赖保留各自的许可证。[第三方组件说明](THIRD_PARTY_NOTICES.md)

[问间原项目](https://github.com/largetomatoes/wenjian-software)
