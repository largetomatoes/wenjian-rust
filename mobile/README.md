# 问间 Rust 移动端 0.2（57）

此版沿用 Windows 试用版的 Rust 资料库和阅读器，增加 Android、iPhone 和 iPad 宿主。可从系统文件选择器导入 PDF 与 EPUB，使用书库、问题图、卡片集、文稿、高亮、过程笔记和笔记板。手机窄屏以单页为主，EPUB 可横滑翻页，较宽的平板阅读区可并排双页。

切换到问题图或卡片集后，回到阅读可继续上次的书和笔记。主动退出阅读会回到书架。若过程笔记因中断而未提交，可从书库恢复草稿。原书缺失时，仍可复制草稿内容。

## 安装

- Android 安装包适用于 Android 9 或更新系统上的 ARM64 设备，使用问间 Rust 移动试用版独立签名和应用标识。
  若 Rust 0.1 导入时出现 Permission denied（os error 13），请保留原 PDF 或 EPUB，直接覆盖安装 0.2 后重新选择原文件。不要卸载旧版或清除应用数据。
- iOS 模拟器 ZIP 适用于 Apple 芯片 Mac 上的 iPhone／iPad 模拟器。解压后将 `Wenjian.app` 安装到启动的模拟器。
- iOS IPA 为未签名的真机构建。真机须由 Apple 开发者团队为应用签名并配置设备或通过 TestFlight 分发。[Apple 真机分发说明](https://developer.apple.com/documentation/xcode/distributing-apps-to-your-development-devices)

## 资料与连接

默认使用本机资料库。「设置 → 坚果云同步」使用坚果云邮箱和第三方应用密码。连接信息保存在系统钥匙串或用 Android Keystore 加密后保存在应用内。手动上传后，用另一台设备检查云端版本，下载并选用独立副本，原库仍可切回。使用多设备时，请先检查云端版本，再开始修改。同一笔记的并行改动不会自动合并。

移动端支持输入原书页码或估算页码、搜索目录、边读边写、摘录与过程笔记。桌面文件夹整库恢复、扫描 PDF OCR 和 Zotero 联动仅在桌面使用。

## 构建

在 Apple 芯片 Mac 上准备 Rust 与 Xcode，运行 `rustup target add aarch64-apple-ios aarch64-apple-ios-sim aarch64-linux-android`。

运行 `./build-ios.sh`，生成 iOS 模拟器 ZIP 和未签名 IPA。最低系统版本为 iOS／iPadOS 18。

Android 需要 Android SDK 35、Build Tools 35.0.0、NDK r28c 和 JDK 21。设置 `ANDROID_NDK_HOME`、`WENJIAN_ANDROID_JAR`、`WENJIAN_ANDROID_BUILD_TOOLS` 和 `JAVA_HOME` 后运行 `./build-android.sh`。签名材料默认保存在项目的 `.android-signing`，可以通过 `WENJIAN_ANDROID_KEY_DIRECTORY` 指定已经保存的试用版签名目录。打包缺少原签名时会中止。自行构建的独立版本需提供自有签名文件 wenjian-rust.p12（别名 wenjian-rust）以及 wenjian-rust.pass，不能用于覆盖官方安装。

两个脚本从上游取得并校验 PDF.js 5.4.624。Rust 依赖版本在 `Cargo.lock`，未修改的 PDF.js 分发包和许可证来自 [Mozilla pdfjs-dist](https://www.npmjs.com/package/pdfjs-dist/v/5.4.624)。

## 本次修改

添加 Android 与 iOS 宿主、触屏阅读布局、系统文件选择、试用版打包和签名流程。资料和 PDF.js 资源均留在设备内，应用界面通过仅监听本机回环地址的 Rust 服务打开。

作者为西林 sirens。项目许可、品牌规则与贡献方式见归档中的 LICENSE、TRADEMARK.md 和 CONTRIBUTING.md。[问间项目](https://github.com/largetomatoes/wenjian-software)
