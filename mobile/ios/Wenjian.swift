import Foundation
import UIKit
import WebKit

@_silgen_name("wenjian_mobile_start")
private func openWenjian(_ root: UnsafePointer<CChar>, _ assets: UnsafePointer<CChar>) -> UnsafeMutablePointer<CChar>?
@_silgen_name("wenjian_mobile_free")
private func releaseWenjian(_ value: UnsafeMutablePointer<CChar>)

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {}

@objc(WenjianSceneDelegate)
final class SceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?
    private var reader: Reader?

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession,
               options: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let reader = Reader()
        let window = UIWindow(windowScene: scene)
        window.rootViewController = reader
        self.window = window
        self.reader = reader
        window.makeKeyAndVisible()
    }

    func sceneDidEnterBackground(_ scene: UIScene) {
        reader?.flush()
    }
}

final class Reader: UIViewController, WKNavigationDelegate {
    private let paper = UIColor(red: 0.95, green: 0.96, blue: 0.94, alpha: 1)
    private let webView = WKWebView(frame: .zero, configuration: WKWebViewConfiguration())
    private var origin: URL?
    private var lastRetry: Date?

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = paper
        webView.isOpaque = false
        webView.backgroundColor = paper
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.navigationDelegate = self
        webView.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(webView)
        let safeArea = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            webView.leadingAnchor.constraint(equalTo: safeArea.leadingAnchor),
            webView.trailingAnchor.constraint(equalTo: safeArea.trailingAnchor),
            webView.topAnchor.constraint(equalTo: safeArea.topAnchor),
            webView.bottomAnchor.constraint(equalTo: view.keyboardLayoutGuide.topAnchor)
        ])
        start()
    }

    private func start() {
        guard let assets = Bundle.main.resourceURL?.appendingPathComponent("assets"),
              let base = try? FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask,
                                                     appropriateFor: nil, create: true) else {
            showFailure("无法访问本机资料目录。")
            return
        }
        let root = base.appendingPathComponent("问间资料库")
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            let response = root.path.withCString { library in
                assets.path.withCString { files in
                    guard let result = openWenjian(library, files) else { return "无法打开问间。" }
                    defer { releaseWenjian(result) }
                    return String(cString: result)
                }
            }
            DispatchQueue.main.async { [weak self] in
                guard let self else { return }
                if let url = URL(string: response), url.host == "127.0.0.1", url.scheme == "http" {
                    self.origin = url
                    self.webView.load(URLRequest(url: url))
                } else {
                    self.showFailure(response)
                }
            }
        }
    }

    private func showFailure(_ message: String) {
        let alert = UIAlertController(title: "问间", message: message, preferredStyle: .alert)
        alert.addAction(UIAlertAction(title: "重试", style: .default) { [weak self] _ in self?.start() })
        present(alert, animated: false)
    }

    func flush() {
        webView.evaluateJavaScript("window.wenjianPause?.()")
    }

    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
                 decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        guard action.targetFrame?.isMainFrame == true, let url = action.request.url, let origin,
              url.scheme == origin.scheme, url.host == origin.host, url.port == origin.port,
              url.path.hasPrefix(origin.path) else {
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }

    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        if (error as NSError).code != NSURLErrorCancelled { showFailure(error.localizedDescription) }
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        if let lastRetry, abs(lastRetry.timeIntervalSinceNow) < 5 {
            showFailure("阅读界面意外退出，可重试打开资料库。")
        } else if let origin {
            lastRetry = Date()
            webView.load(URLRequest(url: origin))
        }
    }
}
