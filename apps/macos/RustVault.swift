// Rust Vault for macOS: a native window around the Rust Vault engine.
//
// The app bundles the `rust-vault` binary, runs it on a free local port against the vault you
// choose, and shows its workspace in a WKWebView. Your notes stay plain Markdown in that folder.
// Build with apps/macos/build.sh.

import AppKit
import WebKit

let defaultsVaultKey = "vaultPath"

final class AppDelegate: NSObject, NSApplicationDelegate, WKUIDelegate, WKNavigationDelegate, NSWindowDelegate {
    var window: NSWindow!
    var webView: WKWebView!
    var server: Process?
    var port: UInt16 = 0
    var extraWindows: [NSWindow] = []
    var quitting = false

    // MARK: launch

    func applicationDidFinishLaunching(_ notification: Notification) {
        buildMenu()
        buildWindow()
        if let saved = UserDefaults.standard.string(forKey: defaultsVaultKey),
           FileManager.default.fileExists(atPath: saved) {
            start(vault: saved)
        } else {
            showWelcome()
        }
        NSApp.activate(ignoringOtherApps: true)
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationWillTerminate(_ notification: Notification) {
        quitting = true
        stopServer()
    }

    func buildWindow() {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .default()   // keeps the workspace layout between launches
        config.preferences.setValue(true, forKey: "developerExtrasEnabled")
        // Slides can fill the screen.
        if #available(macOS 12.3, *) { config.preferences.isElementFullscreenEnabled = true }
        webView = WKWebView(frame: .zero, configuration: config)
        webView.uiDelegate = self
        webView.navigationDelegate = self
        webView.allowsBackForwardNavigationGestures = false
        webView.setValue(false, forKey: "drawsBackground")

        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1320, height: 840),
                          styleMask: [.titled, .closable, .miniaturizable, .resizable],
                          backing: .buffered, defer: false)
        window.title = "Rust Vault"
        // A normal title bar: the page starts below it, so the window buttons never cover the app's top bar.
        window.minSize = NSSize(width: 720, height: 480)
        window.contentView = webView
        window.delegate = self
        window.center()
        window.setFrameAutosaveName("RustVaultMain")
        window.makeKeyAndOrderFront(nil)
    }

    /// First launch: a short native page that asks for a vault folder.
    func showWelcome() {
        window.title = "Rust Vault"
        let html = """
        <!doctype html><meta charset=utf-8><style>
        body{margin:0;height:100vh;display:flex;align-items:center;justify-content:center;font:15px -apple-system,system-ui;
             background:#131314;color:#E4E2E2;-webkit-user-select:none}
        .c{text-align:center;max-width:440px} h1{font-size:28px;margin:18px 0 6px} p{color:#B9A9A8;line-height:1.5}
        button{margin:8px 6px 0;padding:10px 18px;border-radius:8px;border:1px solid #594140;background:#1F2020;color:#E4E2E2;font:inherit;cursor:pointer}
        button.p{background:#7B0015;border-color:#9E1C28;color:#fff} button:hover{filter:brightness(1.15)}
        </style><div class=c>\(logoSVG)<h1>Welcome to Rust Vault</h1>
        <p>Your notes live as plain Markdown files in a folder on this Mac. Pick a folder you already use, or make a new one.</p>
        <button class=p onclick="webkit.messageHandlers.rv.postMessage('open')">Open folder as vault…</button>
        <button onclick="webkit.messageHandlers.rv.postMessage('new')">Create new vault…</button></div>
        """
        webView.configuration.userContentController.removeScriptMessageHandler(forName: "rv")
        webView.configuration.userContentController.add(WelcomeHandler(app: self), name: "rv")
        webView.loadHTMLString(html, baseURL: nil)
    }

    var logoSVG: String {
        guard let url = Bundle.main.url(forResource: "logo", withExtension: "svg"),
              let svg = try? String(contentsOf: url, encoding: .utf8) else { return "" }
        return svg.replacingOccurrences(of: "<svg ", with: "<svg width=96 height=96 ")
    }

    // MARK: choosing a vault

    @objc func openVault(_ sender: Any?) {
        let panel = NSOpenPanel()
        panel.title = "Open folder as vault"
        panel.message = "Choose a folder of Markdown notes. Rust Vault keeps its settings in a .rust-vault folder inside it."
        panel.prompt = "Open"
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        panel.beginSheetModal(for: window) { [weak self] resp in
            guard resp == .OK, let url = panel.url else { return }
            self?.start(vault: url.path)
        }
    }

    @objc func newVault(_ sender: Any?) {
        let panel = NSSavePanel()
        panel.title = "Create new vault"
        panel.message = "Name the new vault folder and choose where to keep it."
        panel.nameFieldLabel = "Vault name:"
        panel.nameFieldStringValue = "My Vault"
        panel.prompt = "Create"
        panel.canCreateDirectories = true
        panel.directoryURL = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first
        panel.beginSheetModal(for: window) { [weak self] resp in
            guard resp == .OK, let url = panel.url else { return }
            if FileManager.default.fileExists(atPath: url.path) {
                self?.alert("“\(url.lastPathComponent)” already exists", "Choose another name, or use Open folder as vault to open it.")
                return
            }
            do {
                try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
                self?.start(vault: url.path)
            } catch { self?.alert("Could not create the vault", error.localizedDescription) }
        }
    }

    // MARK: the engine

    func start(vault: String) {
        stopServer()
        guard let bin = Bundle.main.url(forAuxiliaryExecutable: "rust-vault") else {
            alert("Rust Vault is damaged", "The rust-vault engine is missing from the app bundle. Reinstall the app.")
            return
        }
        let fm = FileManager.default
        let hasSettings = fm.fileExists(atPath: vault + "/.rust-vault") || fm.fileExists(atPath: vault + "/.obsidian")
        if !hasSettings {
            // Make the folder a vault: `rust-vault init` adds the .rust-vault settings folder.
            let initP = Process()
            initP.executableURL = bin
            initP.arguments = ["--vault", vault, "init"]
            do { try initP.run(); initP.waitUntilExit() } catch {}
        }
        port = freePort()
        let p = Process()
        p.executableURL = bin
        p.arguments = ["--vault", vault, "web", "--port", String(port)]
        let log = Pipe()
        p.standardOutput = log
        p.standardError = log
        p.terminationHandler = { [weak self] proc in
            DispatchQueue.main.async {
                guard let self, !self.quitting, self.server === proc else { return }
                let out = String(data: log.fileHandleForReading.availableData, encoding: .utf8) ?? ""
                self.server = nil
                self.alert("The Rust Vault engine stopped", out.isEmpty ? "Exit code \(proc.terminationStatus)." : String(out.suffix(600)))
                self.showWelcome()
            }
        }
        do { try p.run() } catch {
            alert("Could not start Rust Vault", error.localizedDescription)
            return
        }
        server = p
        UserDefaults.standard.set(vault, forKey: defaultsVaultKey)
        NSDocumentController.shared.noteNewRecentDocumentURL(URL(fileURLWithPath: vault))
        window.title = (vault as NSString).lastPathComponent
        window.representedURL = URL(fileURLWithPath: vault)
        waitForServer(attempts: 100)
    }

    func waitForServer(attempts: Int) {
        let url = URL(string: "http://localhost:\(port)/api/vault-info")!
        URLSession.shared.dataTask(with: url) { [weak self] _, resp, _ in
            DispatchQueue.main.async {
                guard let self else { return }
                if (resp as? HTTPURLResponse)?.statusCode == 200 {
                    self.webView.load(URLRequest(url: URL(string: "http://localhost:\(self.port)/")!))
                } else if attempts > 0, self.server != nil {
                    DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) { self.waitForServer(attempts: attempts - 1) }
                }
            }
        }.resume()
    }

    func stopServer() {
        guard let p = server else { return }
        server = nil
        if p.isRunning { p.terminate(); p.waitUntilExit() }
    }

    /// A port the OS says is free right now.
    func freePort() -> UInt16 {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        defer { close(fd) }
        var addr = sockaddr_in()
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_addr.s_addr = inet_addr("127.0.0.1")
        addr.sin_port = 0
        var len = socklen_t(MemoryLayout<sockaddr_in>.size)
        _ = withUnsafeMutablePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { Darwin.bind(fd, $0, len) } }
        _ = withUnsafeMutablePointer(to: &addr) { $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { getsockname(fd, $0, &len) } }
        let p = UInt16(bigEndian: addr.sin_port)
        return p == 0 ? 3000 : p
    }

    // MARK: web view

    func isLocal(_ url: URL?) -> Bool { url?.host == "localhost" || url?.host == "127.0.0.1" || url?.scheme == "about" }

    // Links to other sites open in the default browser; the workspace stays in the app. Only the
    // page itself is checked: frames inside it (the Web viewer's tabs) may show other sites.
    func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction, decisionHandler: @escaping (WKNavigationActionPolicy) -> Void) {
        if let url = action.request.url, !isLocal(url), url.scheme == "http" || url.scheme == "https" || url.scheme == "mailto",
           action.targetFrame?.isMainFrame ?? true {
            NSWorkspace.shared.open(url)
            decisionHandler(.cancel)
            return
        }
        decisionHandler(.allow)
    }

    // window.open: external pages go to the browser, the app's own pages (Help) get a window.
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for action: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        guard let url = action.request.url else { return nil }
        if !isLocal(url) { NSWorkspace.shared.open(url); return nil }
        return helpWindow(configuration: configuration)
    }

    @discardableResult
    func helpWindow(configuration: WKWebViewConfiguration) -> WKWebView {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 980, height: 760),
                         styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        let v = WKWebView(frame: .zero, configuration: configuration)
        v.uiDelegate = self
        v.navigationDelegate = self
        w.contentView = v
        w.title = "Rust Vault Help"
        w.isReleasedWhenClosed = false
        w.center()
        w.makeKeyAndOrderFront(nil)
        extraWindows.append(w)
        return v
    }

    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping () -> Void) {
        let a = NSAlert(); a.messageText = message; a.runModal(); completionHandler()
    }

    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (Bool) -> Void) {
        let a = NSAlert(); a.messageText = message; a.addButton(withTitle: "OK"); a.addButton(withTitle: "Cancel")
        completionHandler(a.runModal() == .alertFirstButtonReturn)
    }

    func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String, defaultText: String?, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping (String?) -> Void) {
        let a = NSAlert(); a.messageText = prompt
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 280, height: 24)); field.stringValue = defaultText ?? ""
        a.accessoryView = field; a.addButton(withTitle: "OK"); a.addButton(withTitle: "Cancel")
        completionHandler(a.runModal() == .alertFirstButtonReturn ? field.stringValue : nil)
    }

    // The Audio recorder asks for the microphone. Only the app's own local pages may use it;
    // macOS then asks the person once, using NSMicrophoneUsageDescription.
    func webView(_ webView: WKWebView, requestMediaCapturePermissionFor origin: WKSecurityOrigin, initiatedByFrame frame: WKFrameInfo,
                 type: WKMediaCaptureType, decisionHandler: @escaping (WKPermissionDecision) -> Void) {
        let local = origin.host == "localhost" || origin.host == "127.0.0.1"
        decisionHandler(local && frame.isMainFrame && type == .microphone ? .grant : .deny)
    }

    // File inputs (attachments, imports).
    func webView(_ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters, initiatedByFrame frame: WKFrameInfo, completionHandler: @escaping ([URL]?) -> Void) {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = parameters.allowsMultipleSelection
        panel.canChooseDirectories = parameters.allowsDirectories
        panel.begin { completionHandler($0 == .OK ? panel.urls : nil) }
    }

    // MARK: menus

    func buildMenu() {
        let main = NSMenu()
        func sub(_ title: String, _ items: [NSMenuItem]) {
            let m = NSMenu(title: title); items.forEach(m.addItem)
            let host = NSMenuItem(); host.submenu = m; main.addItem(host)
        }
        func item(_ t: String, _ a: Selector?, _ k: String = "", _ mods: NSEvent.ModifierFlags = .command) -> NSMenuItem {
            let i = NSMenuItem(title: t, action: a, keyEquivalent: k); i.keyEquivalentModifierMask = mods; return i
        }
        sub("Rust Vault", [
            item("About Rust Vault", #selector(NSApplication.orderFrontStandardAboutPanel(_:))),
            .separator(),
            item("Settings…", #selector(openSettings(_:)), ","),
            .separator(),
            item("Hide Rust Vault", #selector(NSApplication.hide(_:)), "h"),
            item("Hide Others", #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option]),
            item("Show All", #selector(NSApplication.unhideAllApplications(_:))),
            .separator(),
            item("Quit Rust Vault", #selector(NSApplication.terminate(_:)), "q"),
        ])
        sub("File", [
            item("Open Folder as Vault…", #selector(openVault(_:)), "o", [.command, .shift]),
            item("Create New Vault…", #selector(newVault(_:)), "n", [.command, .shift]),
            item("Show Vault in Finder", #selector(revealVault(_:))),
            .separator(),
            item("Close Window", #selector(NSWindow.performClose(_:)), "w", [.command, .shift]),
        ])
        // Needed for ⌘C/⌘V/⌘Z to reach the editor inside the web view.
        sub("Edit", [
            item("Undo", Selector(("undo:")), "z"),
            item("Redo", Selector(("redo:")), "z", [.command, .shift]),
            .separator(),
            item("Cut", #selector(NSText.cut(_:)), "x"),
            item("Copy", #selector(NSText.copy(_:)), "c"),
            item("Paste", #selector(NSText.paste(_:)), "v"),
            item("Paste and Match Style", #selector(NSTextView.pasteAsPlainText(_:)), "v", [.command, .option, .shift]),
            item("Select All", #selector(NSText.selectAll(_:)), "a"),
        ])
        sub("View", [
            item("Reload", #selector(reload(_:)), "r", [.command, .shift]),
            item("Actual Size", #selector(zoomReset(_:)), "0", [.command, .control]),
            item("Zoom In", #selector(zoomIn(_:)), "+", [.command, .control]),
            item("Zoom Out", #selector(zoomOut(_:)), "-", [.command, .control]),
            .separator(),
            item("Enter Full Screen", #selector(NSWindow.toggleFullScreen(_:)), "f", [.command, .control]),
        ])
        let windowMenu = NSMenu(title: "Window")
        windowMenu.addItem(item("Minimize", #selector(NSWindow.performMiniaturize(_:)), "m"))
        windowMenu.addItem(item("Zoom", #selector(NSWindow.performZoom(_:))))
        let wHost = NSMenuItem(); wHost.submenu = windowMenu; main.addItem(wHost)
        NSApp.windowsMenu = windowMenu
        sub("Help", [item("Rust Vault Help", #selector(openHelp(_:)), "?")])
        NSApp.mainMenu = main
    }

    @objc func openSettings(_ sender: Any?) {
        webView.evaluateJavaScript("(window.rvsOpen ? rvsOpen() : document.getElementById('btn-open-settings')?.click())", completionHandler: nil)
    }
    @objc func openHelp(_ sender: Any?) {
        guard server != nil, let url = URL(string: "http://localhost:\(port)/help") else { return }
        helpWindow(configuration: WKWebViewConfiguration()).load(URLRequest(url: url))
    }
    @objc func revealVault(_ sender: Any?) {
        if let v = UserDefaults.standard.string(forKey: defaultsVaultKey) { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: v)]) }
    }
    @objc func reload(_ sender: Any?) { webView.reload() }
    @objc func zoomIn(_ sender: Any?) { webView.pageZoom = min(webView.pageZoom + 0.1, 2) }
    @objc func zoomOut(_ sender: Any?) { webView.pageZoom = max(webView.pageZoom - 0.1, 0.6) }
    @objc func zoomReset(_ sender: Any?) { webView.pageZoom = 1 }

    func alert(_ title: String, _ text: String) {
        let a = NSAlert(); a.messageText = title; a.informativeText = text; a.alertStyle = .warning
        if let w = window { a.beginSheetModal(for: w) } else { a.runModal() }
    }
}

final class WelcomeHandler: NSObject, WKScriptMessageHandler {
    weak var app: AppDelegate?
    init(app: AppDelegate) { self.app = app }
    func userContentController(_ c: WKUserContentController, didReceive message: WKScriptMessage) {
        switch message.body as? String {
        case "open": app?.openVault(nil)
        case "new": app?.newVault(nil)
        default: break
        }
    }
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.regular)
app.run()
