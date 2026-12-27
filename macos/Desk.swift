import AppKit
import SwiftUI
import ServiceManagement

enum Page: String, CaseIterable {
    case walls = "壁纸库", cards = "桌面组件", groups = "图标整理", stars = "我的收藏", settings = "设置"
    var symbol: String {
        switch self {
        case .walls: return "photo.on.rectangle"
        case .cards: return "square.grid.2x2"
        case .groups: return "folder"
        case .stars: return "heart"
        case .settings: return "gearshape"
        }
    }
}

@MainActor
final class Desk: ObservableObject {
    @Published var page = Page.walls
    @Published var query = ""
    @Published var filter = "全部"
    @Published var walls = Library.read()
    @Published var selected: String?
    @Published var applied = UserDefaults.standard.string(forKey: "applied")
    @Published var favorites = Set(UserDefaults.standard.stringArray(forKey: "stars") ?? [])
    @Published var muted = (UserDefaults.standard.object(forKey: "mute") as? Bool) ?? true {
        didSet {
            UserDefaults.standard.set(muted, forKey: "mute")
            engine.send(muted ? "mute" : "sound")
        }
    }
    @Published var paused = false
    @Published var busy = false
    @Published var fetchingDefaults = false
    @Published var downloadNotice = ""
    @Published var alert = ""
    @Published var login = SMAppService.mainApp.status == .enabled
    @Published var groups: [String:[URL]] = [:]
    @Published var visible = Set<String>()
    @Published var scanning = false
    let engine = Engine()
    let panels = Panels()
    let updates = Updates()
    private let prefs = UserDefaults.standard

    var current: Wall? {
        walls.first { $0.id == (selected ?? applied) } ?? walls.first
    }
    var matching: [Wall] {
        walls.filter {
            (page != .stars || favorites.contains($0.id)) &&
            (query.isEmpty || $0.title.localizedCaseInsensitiveContains(query)) &&
            (filter == "全部" || (filter == "动态" && $0.dynamic) || (filter == "静态" && !$0.dynamic) || (filter == "本地导入" && $0.imported))
        }
    }
    func start() {
        let previous = walls.first(where: { $0.id == applied })
        do {
            if let state = try engine.resume(previous, muted: muted) {
                paused = state
                selected = applied
            } else if let previous { apply(previous) }
            else { applied = nil }
        } catch {
            alert = "无法连接保留的壁纸引擎，请重新打开 StarDesk。"
        }
        let keys = prefs.stringArray(forKey: "cards") ?? []
        if keys.contains(where: { $0.hasPrefix("group:") }) { scan() }
        for key in keys { toggle(key) }
        let library = Library.writable
        if prefs.string(forKey: "initializedDefaults") != library.path {
            let updating = CommandLine.arguments.dropFirst().first == "--updated"
            let skip = updating || !walls.isEmpty || prefs.url(forKey: "wallpaperFolder") != nil
            prefs.set(library.path, forKey: "initializedDefaults")
            if MediaCatalog.firstUse(library, skip: skip) { fetchDefaults() }
        }
        updates.canRestart = { [weak self] in self?.busy == false && self?.fetchingDefaults == false && NSApp.modalWindow == nil }
        if (prefs.object(forKey: "automaticUpdates") as? Bool) ?? true { updates.check() }
    }
    func fetchDefaults() {
        guard !fetchingDefaults else { return }
        fetchingDefaults = true
        downloadNotice = "正在下载默认壁纸…"
        Task {
            defer { fetchingDefaults = false }
            do {
                let added = try await updates.fetchDefaults(in: Library.writable) { self.walls = Library.read() }
                downloadNotice = added == 0 ? "默认壁纸已齐全" : "默认壁纸下载完成"
            } catch {
                downloadNotice = "默认壁纸未下载完成，可在设置中补齐"
            }
        }
    }

    func reload() {
        Library.cache.removeAllObjects()
        walls = Library.read()
        if !walls.contains(where: { $0.id == selected }) { selected = nil }
        if applied != nil && !walls.contains(where: { $0.id == applied }) { restore() }
    }
    func apply(_ wall: Wall) {
        do {
            try engine.play(wall, muted: muted)
            applied = wall.id
            selected = wall.id
            paused = false
            prefs.set(wall.id, forKey: "applied")
        } catch { alert = "无法打开这张壁纸，请检查文件和访问权限。" }
    }
    func pause() {
        paused.toggle()
        engine.send(paused ? "pause" : "play")
    }
    func restore() {
        engine.stop()
        applied = nil
        paused = false
        prefs.removeObject(forKey: "applied")
    }
    func star(_ wall: Wall) {
        if !favorites.insert(wall.id).inserted { favorites.remove(wall.id) }
        prefs.set(Array(favorites), forKey: "stars")
    }
    func remove(_ wall: Wall) {
        let confirm = NSAlert()
        confirm.messageText = "将「\(wall.title)」移到废纸篓？"
        confirm.informativeText = wall.imported ? "只移除 StarDesk 的导入副本，保留原文件。" : "可从废纸篓恢复，或在设置中补齐默认壁纸。"
        confirm.addButton(withTitle: "移到废纸篓")
        confirm.addButton(withTitle: "取消")
        guard confirm.runModal() == .alertFirstButtonReturn else { return }
        do {
            if applied == wall.id { restore() }
            try Library.fm.trashItem(at: wall.imported ? wall.url.deletingLastPathComponent() : wall.url, resultingItemURL: nil)
            if favorites.contains(wall.id) { star(wall) }
            reload()
        } catch { alert = "移除失败，请在访达中检查文件权限。" }
    }
    func chooseLibrary() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.message = "选择含有 Default 子目录的 Wallpapers 文件夹"
        if panel.runModal() == .OK, let url = panel.url {
            prefs.set(url, forKey: "wallpaperFolder")
            reload()
        }
    }
    func addWall() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = Library.types
        panel.allowsMultipleSelection = true
        guard panel.runModal() == .OK else { return }
        busy = true
        let urls = panel.urls, folder = Library.writable
        Task {
            let result = await Task.detached(priority: .userInitiated) { () -> (String?, Int) in
                var last: String?, failed = 0
                for url in urls {
                    do { last = try await Library.copyMedia(url, to: folder) }
                    catch { failed += 1 }
                }
                return (last, failed)
            }.value
            reload()
            busy = false
            if let id = result.0 {
                page = .walls
                query = ""
                filter = "全部"
                selected = id
            }
            if result.1 > 0 { alert = "\(result.1) 个文件未能导入。请检查目录权限，或选择系统可播放的视频、图片或视频型 MPKG。" }
        }
    }
    func setLogin(_ enabled: Bool) {
        do {
            if enabled { try SMAppService.mainApp.register() }
            else { try SMAppService.mainApp.unregister() }
            if SMAppService.mainApp.status == .requiresApproval {
                SMAppService.openSystemSettingsLoginItems()
            }
        } catch { alert = "无法更改登录项，请先将 StarDesk 安装到应用程序目录。" }
        login = SMAppService.mainApp.status == .enabled
    }
    func scan() {
        let manual = prefs.stringArray(forKey: "manual") ?? []
        let overrides = prefs.dictionary(forKey: "groupMap") as? [String:String] ?? [:]
        let custom = prefs.stringArray(forKey: "customGroups") ?? []
        scanning = true
        Task {
            let found = await Task.detached(priority: .utility) { () -> [String:[URL]] in
                let desktop = Library.fm.urls(for: .desktopDirectory, in: .userDomainMask)[0]
                let files = (try? Library.fm.contentsOfDirectory(at: desktop, includingPropertiesForKeys: nil, options: .skipsHiddenFiles)) ?? []
                let all = Set(files.map(\.path) + manual)
                var result = [String:[URL]]()
                for group in custom { result[group] = [] }
                for path in all.sorted() where Library.fm.fileExists(atPath: path) {
                    let url = URL(fileURLWithPath: path)
                    let group = overrides[path] ?? owned(sd_category(url.resolvingSymlinksInPath().path)) ?? "其他文件"
                    result[group, default: []].append(url)
                }
                return result
            }.value
            groups = found
            scanning = false
        }
    }
    func createGroup(_ name: String) {
        let value = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty, groups[value] == nil else { return }
        prefs.set((prefs.stringArray(forKey: "customGroups") ?? []) + [value], forKey: "customGroups")
        groups[value] = []
    }
    func addIcons() {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        if panel.runModal() == .OK {
            let files = (prefs.stringArray(forKey: "manual") ?? []) + panel.urls.map(\.path)
            prefs.set(Array(Set(files)), forKey: "manual")
            scan()
        }
    }
    func move(_ url: URL, to group: String?) {
        var map = prefs.dictionary(forKey: "groupMap") as? [String:String] ?? [:]
        map[url.path] = group
        prefs.set(map, forKey: "groupMap")
        scan()
    }
    func toggle(_ key: String) {
        if visible.remove(key) != nil { panels.close(key) }
        else {
            visible.insert(key)
            panels.show(key, desk: self)
        }
        prefs.set(Array(visible), forKey: "cards")
    }
}
