import AppKit
import WebKit

@MainActor final class Harness: NSObject, WKNavigationDelegate {
    let identifier = UUID()
    var web: WKWebView!
    let script: String
    init(script: String) {
        self.script = script
        super.init()
        let config = WKWebViewConfiguration()
        config.websiteDataStore = WKWebsiteDataStore(forIdentifier: identifier)
        web = WKWebView(frame: NSRect(x:0,y:0,width:800,height:600), configuration: config)
        web.navigationDelegate = self
    }
    func finish(_ message: String, _ code: Int32) {
        print(message)
        let store = web.configuration.websiteDataStore
        web.stopLoading()
        web = nil
        store.removeData(ofTypes: WKWebsiteDataStore.allWebsiteDataTypes(), modifiedSince: Date.distantPast) {
            exit(code)
        }
    }
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
        webView.callAsyncJavaScript(script, arguments: [:], in: nil, in: WKContentWorld.world(name: "emission")) { result in
            switch result {
            case .success(let value): self.finish(String(describing:value), 0)
            case .failure(let error): self.finish("FAIL: \(error)", 1)
            }
        }
    }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        finish("Navigation failed: \(error)",1)
    }
}
MainActor.assumeIsolated {
let app = NSApplication.shared
app.setActivationPolicy(.prohibited)
let script = try! String(contentsOfFile: CommandLine.arguments[1], encoding: .utf8) + "\n" + String(contentsOfFile: CommandLine.arguments[2], encoding: .utf8)
let harness = Harness(script:script)
harness.web.load(URLRequest(url:URL(string:CommandLine.arguments[3])!))
DispatchQueue.main.asyncAfter(deadline:.now()+60) { harness.finish("FAIL: timed out",1) }
app.run()

}
