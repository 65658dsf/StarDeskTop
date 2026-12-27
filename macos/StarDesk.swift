import SwiftUI
import AppKit

@MainActor
final class Manager: NSObject, NSApplicationDelegate {
    let desk = Desk()
    private var main: NSWindow!
    private var tray: NSStatusItem!
    @objc func show() {
        main.makeKeyAndOrderFront(nil)
        NSApp.activate(ignoringOtherApps: true)
    }
    @objc func restore() { desk.restore() }
    func applicationDidFinishLaunching(_ notification: Notification) {
        let bar = NSMenu()
        let appMenu = NSMenu()
        appMenu.addItem(withTitle: "关于 StarDesk", action: #selector(NSApplication.orderFrontStandardAboutPanel(_:)), keyEquivalent: "")
        appMenu.addItem(.separator())
        appMenu.addItem(withTitle: "隐藏 StarDesk", action: #selector(NSApplication.hide(_:)), keyEquivalent: "h")
        appMenu.addItem(withTitle: "退出 StarDesk", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        bar.addItem(withTitle: "", action: nil, keyEquivalent: "").submenu = appMenu
        let edit = NSMenu(title: "编辑")
        for (title, selector, key) in [("撤销","undo:","z"), ("剪切","cut:","x"), ("拷贝","copy:","c"), ("粘贴","paste:","v"), ("全选","selectAll:","a")] {
            edit.addItem(withTitle: title, action: NSSelectorFromString(selector), keyEquivalent: key)
        }
        bar.addItem(withTitle: "", action: nil, keyEquivalent: "").submenu = edit
        NSApp.mainMenu = bar
        tray = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        tray.button?.image = NSImage(systemSymbolName: "sparkles", accessibilityDescription: "StarDesk")
        let menu = NSMenu()
        menu.addItem(withTitle: "打开 StarDesk", action: #selector(show), keyEquivalent: "").target = self
        menu.addItem(withTitle: "恢复原桌面", action: #selector(restore), keyEquivalent: "").target = self
        menu.addItem(.separator())
        menu.addItem(withTitle: "退出 StarDesk", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        tray.menu = menu
        main = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1180, height: 760),
                        styleMask: [.titled,.resizable,.closable,.miniaturizable,.fullSizeContentView],
                        backing: .buffered, defer: false)
        main.isReleasedWhenClosed = false
        main.title = "StarDesk"
        main.titlebarAppearsTransparent = true
        main.titleVisibility = .hidden
        main.isMovableByWindowBackground = true
        main.contentView = NSHostingView(rootView: MainView(desk: desk))
        main.minSize = NSSize(width: 920, height: 625)
        main.center()
        main.setFrameAutosaveName("StarDesk-Window")
        show()
        if CommandLine.arguments.contains("--ui-test") {
            Task {
                for page in Page.allCases {
                    desk.page = page
                    try? await Task.sleep(nanoseconds: 700_000_000)
                    precondition(main.isVisible && main.contentView!.bounds.width > 500)
                    main.displayIfNeeded()
                }
                print("Rendered all five navigation pages")
                NSApp.terminate(nil)
            }
        } else { desk.start() }
    }
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        show()
        return true
    }
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard desk.engine.running, !desk.updates.restarting else { return .terminateNow }
        let prefs = UserDefaults.standard
        var behavior = ExitBehavior(rawValue: prefs.string(forKey: "exitBehavior") ?? "") ?? .ask
        var remember = false
        if behavior == .ask {
            let question = NSAlert()
            question.messageText = "要同时结束动态壁纸引擎吗？"
            question.informativeText = "保留后，壁纸会继续运行。重新打开 StarDesk 即可管理。"
            question.addButton(withTitle: "同时结束")
            question.addButton(withTitle: "保留引擎")
            question.addButton(withTitle: "取消").keyEquivalent = "\u{1b}"
            question.showsSuppressionButton = true
            question.suppressionButton?.title = "记住我的选择（可在设置中更改）"
            sender.activate(ignoringOtherApps: true)
            switch question.runModal() {
            case .alertFirstButtonReturn: behavior = .stop
            case .alertSecondButtonReturn: behavior = .keep
            default: return .terminateCancel
            }
            remember = question.suppressionButton?.state == .on
        }
        if behavior == .keep {
            do { try desk.engine.keep(paused: desk.paused) }
            catch {
                show()
                desk.alert = "无法保留壁纸引擎，已取消退出。可在设置中选择同时结束。"
                return .terminateCancel
            }
        }
        if remember { prefs.set(behavior.rawValue, forKey: "exitBehavior") }
        return .terminateNow
    }
    func applicationWillTerminate(_ notification: Notification) { desk.engine.stop() }
}

@main
enum StarDesk {
    @MainActor static func main() async throws {
        let prefs = UserDefaults.standard
        prefs.register(defaults: ["autoInstallUpdates": (prefs.object(forKey: "automaticUpdates") as? Bool) ?? true])
        let args = CommandLine.arguments
        if args.count == 2 && args[1] == "--install-wallpapers" {
            if MediaCatalog.firstUse(Library.adjacent) {
                do { _ = try await Updates().fetchDefaults(in: Library.adjacent, onFile: {}) }
                catch { exit(1) }
            }
            return
        }
        if args.count == 3 && args[1] == "--test-upgrade" {
            try AppUpgrade.test(URL(fileURLWithPath: args[2]), version: Updates.version)
            return
        }
        if args.contains("--self-test") {
            try await Library.selfTest()
            return
        }
        launch(args)
    }
    @MainActor static func launch(_ args: [String]) {
        let app = NSApplication.shared
        let delegate: NSApplicationDelegate
        if args.count == 4 && args[1] == "--desktop" {
            app.setActivationPolicy(.accessory)
            delegate = Desktop(URL(fileURLWithPath: args[2]), muted: args[3] == "mute")
        } else {
            app.setActivationPolicy(.regular)
            delegate = Manager()
        }
        app.delegate = delegate
        withExtendedLifetime(delegate) { app.run() }
    }
}
