import AppKit
import SwiftUI
import ServiceManagement

enum Page: String, CaseIterable {
    case walls = "壁纸库", cards = "桌面组件", groups = "图标整理", stars = "我的收藏", studio = "桌面方案", settings = "设置"
    var symbol: String {
        switch self {
        case .walls: return "photo.on.rectangle"
        case .cards: return "square.grid.2x2"
        case .groups: return "folder"
        case .stars: return "heart"
        case .studio: return "rectangle.3.group"
        case .settings: return "gearshape"
        }
    }
}

@MainActor
final class Desk: ObservableObject {
    @Published var page = Page.walls
    @Published var query = ""
    @Published var filter = "全部"
    @Published var walls = [Wall]()
    @Published var studio = Studio.load(.standard) {
        didSet { changedStudio(oldValue) }
    }
    @Published var note = UserDefaults.standard.string(forKey: "note") ?? "" {
        didSet { scheduleSave() }
    }
    @Published var hidden = false
    @Published var editing = false
    @Published var welcome = false
    @Published var detail: Wall?
    @Published var importing = ""
    @Published var failures = [URL]()
    @Published var failedDefaults = [String]()
    @Published var mediaDetails = [String: MediaInfo]()
    @Published var tab = 0
    @Published var hotkeyError = ""
    @Published var automaticPause: String?
    @Published var previewRate = 0
    @Published var managerVisible = true
    @Published var displays = [Monitor]()
    let shortcuts = GlobalKeys()
    let energy = EnergySensor()
    let tools = DesktopTools()
    var ticker: Timer?
    var saveTask: Task<Void, Never>?
    var metadataTask: Task<Void, Never>?
    var transition: Task<Void, Never>?
    var generation = 0
    var scanToken = 0
    var lastRotation = ProcessInfo.processInfo.systemUptime
    var lastRule: UUID?
    var previousProfile: (id: UUID?, desktop: DesktopScene, paused: Bool)?
    var lastDay: String?
    var ticking = false
    var applying = false
    var showManager: (() -> Void)?
    var libraryReady = false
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
    let prefs = UserDefaults.standard

    var current: Wall? {
        walls.first { $0.id == (selected ?? applied) } ?? walls.first
    }
    var matching: [Wall] {
        let result = walls.filter { wall in
            (page != .stars || favorites.contains(wall.id)) &&
            (query.isEmpty || wall.title.localizedCaseInsensitiveContains(query) ||
                (studio.tags[wall.id] ?? []).contains { $0.localizedCaseInsensitiveContains(query) }) &&
            (filter == "全部" || (filter == "动态" && wall.dynamic) || (filter == "静态" && !wall.dynamic) || (filter == "本地导入" && wall.imported))
        }
        switch studio.order {
        case .library: return result
        case .recent:
            let order = Dictionary(studio.recent.enumerated().map { ($0.element, $0.offset) }, uniquingKeysWith: min)
            return result.sorted { (order[$0.id] ?? Int.max) < (order[$1.id] ?? Int.max) }
        case .added: return result.sorted { ($0.importedAt ?? .distantPast) > ($1.importedAt ?? .distantPast) }
        case .title: return result.sorted { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
        case .resolution: return result.sorted { (mediaDetails[$0.id]?.area ?? 0) > (mediaDetails[$1.id]?.area ?? 0) }
        }
    }
    func start() {
        busy = true
        Task {
            walls = await Task.detached(priority: .utility) { Library.read() }.value
            libraryReady = true
            busy = false
            restoreStartup()
        }
    }
    private func restoreStartup() {
        displays = Monitor.connected()
        engine.plan = currentPlan()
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
        visible = Set(keys)
        if keys.contains(where: { $0.hasPrefix("group:") }) { scan() }
        for key in visible.sorted() { panels.show(key, desk: self) }
        if prefs.object(forKey: "studioWelcome") == nil {
            welcome = prefs.object(forKey: "initializedDefaults") == nil
            prefs.set(true, forKey: "studioWelcome")
        }
        startStudio()
        let library = Library.writable
        if prefs.string(forKey: "initializedDefaults") != library.path {
            let updating = CommandLine.arguments.dropFirst().first == "--updated"
            let skip = updating || !walls.isEmpty || prefs.url(forKey: "wallpaperFolder") != nil
            prefs.set(library.path, forKey: "initializedDefaults")
            if MediaCatalog.firstUse(library, skip: skip) { fetchDefaults() }
        }
        updates.canRestart = { [weak self] in self?.busy == false && self?.transition == nil && self?.fetchingDefaults == false && NSApp.modalWindow == nil }
        if (prefs.object(forKey: "automaticUpdates") as? Bool) ?? true { updates.check() }
    }
    func fetchDefaults() {
        guard !fetchingDefaults else { return }
        fetchingDefaults = true
        failedDefaults = []
        downloadNotice = "正在下载默认壁纸…"
        let location = Library.writable
        Task {
            defer { fetchingDefaults = false }
            do {
                let added = try await updates.fetchDefaults(in: location, progress: { done, total in
                    self.downloadNotice = "下载默认壁纸 \(done) / \(total)"
                }, onFile: {
                    let items = Library.defaults(location)
                    let known = Set(self.walls.map(\.id))
                    self.walls.append(contentsOf: items.filter { !known.contains($0.id) })
                })
                downloadNotice = added == 0 ? "默认壁纸已齐全" : "默认壁纸下载完成"
            } catch let partial as Updates.PartialDownload {
                failedDefaults = partial.paths
                downloadNotice = "\(partial.paths.count) 项未下载，可在设置中重试"
            } catch { downloadNotice = "默认壁纸未下载完成，可在设置中补齐" }
            await refreshLibrary()
        }
    }
    func refreshLibrary() async {
        generation += 1
        let token = generation
        let items = await Task.detached(priority: .utility) { Library.read() }.value
        guard token == generation else { return }
        walls = items
        if !walls.contains(where: { $0.id == selected }) { selected = nil }
        if applied != nil && !walls.contains(where: { $0.id == applied }) { restore() }
        engine.plan = currentPlan()
        if studio.order == .resolution { loadInfo() }
    }
    func reload() {
        Library.cache.removeAllObjects()
        mediaDetails.removeAll()
        Task { await refreshLibrary() }
    }
    func setDisplayMode(_ mode: DisplayMode) {
        var next = studio.screens
        next.mode = mode
        if mode == .separate, let display = displays.first?.id { next.assignments[display] = applied }
        studio.screens = next
    }
    func apply(_ wall: Wall) {
        cancelTransition()
        do {
            var next = studio.screens
            if next.mode == .separate, let display = displays.first?.id { next.assignments[display] = wall.id }
            try engine.play(wall, muted: muted, plan: currentPlan(screens: next))
            studio.screens = next
            studio.remember(wall.id)
            lastRotation = ProcessInfo.processInfo.systemUptime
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
        cancelTransition()
        studio.playlist.mode = .off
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
            studio.forget(wall.id)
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
        importFiles(panel.urls)
    }
    func importFiles(_ urls: [URL]) {
        guard !busy, transition == nil, !urls.isEmpty else { return }
        busy = true
        failures = []
        let folder = Library.writable
        Task {
            defer { busy = false }
            var last: Wall?
            var reused = 0
            for (i,url) in urls.enumerated() {
                importing = "导入 \(i+1) / \(urls.count)"
                let known = walls.filter(\.imported)
                do {
                    let result = try await Task.detached(priority: .userInitiated) {
                        try await Library.store(url, to: folder, known: known)
                    }.value
                    if result.added { walls.insert(result.wall, at: 0) } else { reused += 1 }
                    last = result.wall
                } catch { failures.append(url) }
            }
            await refreshLibrary()
            if let last {
                page = .walls
                query = ""
                filter = "全部"
                selected = last.id
            }
            importing = "新增 \(urls.count - failures.count - reused) · 复用 \(reused) · 失败 \(failures.count)"
            if !failures.isEmpty { alert = importing + "\n" + failures.prefix(5).map(\.lastPathComponent).joined(separator: "\n") + "\n可在「桌面方案 → 备份」重试。" }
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
        scanToken += 1
        let token = scanToken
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
            guard token == scanToken else { return }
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
        checkpoint()
        if visible.remove(key) != nil { panels.close(key) }
        else {
            visible.insert(key)
            if hidden { toggleHidden() }
            panels.show(key, desk: self)
        }
        prefs.set(Array(visible), forKey: "cards")
        refreshTools()
    }
    func toggleHidden() {
        hidden.toggle()
        panels.hide(hidden)
        refreshTools()
    }
}
