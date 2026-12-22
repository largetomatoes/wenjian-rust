# 第三方组件

- Windows、Android 和 iOS 的 PDF 阅读使用 Mozilla PDF.js 5.4.624，发行包同时包含其 Apache-2.0 许可证。构建脚本固定并校验上游分发包。[PDF.js](https://github.com/mozilla/pdf.js)
- Windows 使用 Wry、Tao 和 Microsoft Edge WebView2 SDK 中的加载器。WebView2 运行时由 Windows 或 Microsoft 发布。[Wry](https://github.com/tauri-apps/wry) · [Tao](https://github.com/tauri-apps/tao) · [WebView2 分发说明](https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution)
- Mac 离线识别使用 Tesseract 5.5.1、Leptonica 1.86.0 和 tessdata_fast 4.1.0。构建脚本保留各组件的许可文本，并记录代码和模型的下载地址与校验值。[Tesseract](https://github.com/tesseract-ocr/tesseract) · [Leptonica](https://github.com/DanBloomberg/leptonica) · [tessdata_fast](https://github.com/tesseract-ocr/tessdata_fast)
- 移动端 WebDAV 使用 [ureq](https://github.com/algesten/ureq) 和 [rustls](https://github.com/rustls/rustls)。
- Rust 依赖的版本和校验值记录在 [Cargo.lock](Cargo.lock)。各依赖保留其上游许可。
