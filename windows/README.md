# 问间 Rust Windows 试用版

版本为 0.2（57），基线为同版本 Mac 问间。安装包适用于 64 位 Windows 10 和 Windows 11，可在安装时选择磁盘和目录。Windows 使用 Microsoft Edge WebView2 显示界面。如果系统缺少运行时，可从 [Microsoft 下载 WebView2 Evergreen Runtime](https://developer.microsoft.com/microsoft-edge/webview2/)。安装包附带运行时加载器。

关闭窗口前保存当前草稿。托盘可用时，点击右上角关闭按钮会收起到托盘。再次启动或点击托盘图标会恢复原窗口。升级前请选择「保存并退出」，再运行安装包。检查更新可下载并校验安装程序。

## 使用现有资料

在 Mac 问间导出「完整本地备份」，把生成的整个文件夹拷贝到 Windows。打开 Windows 问间的「设置 → 从 Mac 或 Windows 恢复资料库」，选择备份文件夹并重启问间。恢复时校验数据库和书籍，随后在本机打开独立副本。卸载程序时，资料保留在 `%LOCALAPPDATA%\WenjianRust`。

「设置 → 坚果云同步」使用 Mac Rust 版的 `WenjianRust-v1` 云端资料格式。输入坚果云邮箱与第三方应用密码并验证，应用会通过 Windows 凭据管理器记住连接。已有云端资料可下载到新的本机资料库，重开后使用。上传沿用版本冲突检查。Zotero 文献入口位于「书库 → Zotero」，需要 Zotero 运行并允许本机通信。

## 从源码构建

在 Mac 安装 Rust 的 `x86_64-pc-windows-gnu` 目标、MinGW-w64、NSIS 和 Python 3，执行 `./build-windows.sh`。脚本校验并打包固定版本的 PDF.js，采用原问间图标，将安装包及 SHA256 文件写入「交付」。

样本资料验收覆盖双页 PDF、EPUB 翻页、选字高亮、过程笔记关联问题、笔记板保存和完整备份恢复。坚果云传输通过本机 WebDAV 模拟验收。阅读器支持 PDF 连续滚动、EPUB 目录搜索与跳页。Windows OCR 和真实坚果云账号传输还需按设备验证。问题图排版、插件商店和 Mac 版仍有差异。
