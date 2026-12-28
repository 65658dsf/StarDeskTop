import AppKit
import UniformTypeIdentifiers

@MainActor
extension Desk {
    func scheduleSave() {
        guard !applying else { return }
        saveTask?.cancel()
        saveTask = Task { [weak self] in
            do { try await Task.sleep(nanoseconds: 500_000_000) } catch { return }
            self?.flush()
        }
    }
    func flush() {
        saveTask?.cancel()
        saveTask = nil
        studio.persist(prefs)
        prefs.set(note, forKey: "note")
        prefs.set(visible.sorted(), forKey: "cards")
        prefs.set(Array(favorites), forKey: "stars")
        prefs.set(applied, forKey: "applied")
        prefs.set(muted, forKey: "mute")
    }
    func changedStudio(_ previous: Studio) {
        guard !applying else { return }
        scheduleSave()
        if previous.power != studio.power || previous.screens != studio.screens {
            engine.plan = currentPlan()
        }
        if previous.playlist != studio.playlist {
            lastDay = nil
            lastRotation = ProcessInfo.processInfo.systemUptime
        }
        if previous.automation != studio.automation || previous.profiles != studio.profiles {
            lastRule = nil
            previousProfile = nil
        }
        if studio.hotkeys != previous.hotkeys || studio.bindings != previous.bindings { installKeys() }
        if studio.order != previous.order {
            if studio.order == .resolution { loadInfo() } else { metadataTask?.cancel() }
        }
        if previous.city != studio.city { refreshTools() }
    }
    func startStudio() {
        installKeys()
        if studio.order == .resolution { loadInfo() }
        refreshTools()
        ticker = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.tickStudio() }
        }
    }
    func setKeys(_ bindings: [Shortcut], enabled: Bool) {
        guard Shortcut.valid(bindings) else { alert = "按键重复或不可用，请换一组快捷键。"; return }
        let previous = studio
        var next = studio
        next.bindings = bindings
        next.hotkeys = enabled
        studio = next
        if !hotkeyError.isEmpty {
            let message = hotkeyError
            // Reinstall the previously usable combination on a system conflict.
            studio = previous
            alert = message
        }
    }
    func installKeys() {
        shortcuts.clear()
        hotkeyError = ""
        guard studio.hotkeys else { return }
        if let error = shortcuts.install(studio.bindings, action: { [weak self] in self?.quick($0) }) {
            hotkeyError = error
        }
    }
    func currentPlan(screens: ScreenPlan? = nil) -> EnginePlan {
        let configuration = screens ?? studio.screens
        var plan = EnginePlan(policy: studio.power, mode: configuration.mode)
        if plan.mode == .separate {
            for (screen,id) in configuration.assignments {
                if let wall = walls.first(where: { $0.id == id }) { plan.paths[screen] = wall.path }
            }
        }
        return plan
    }
    func refreshTools() {
        var enabled: Set<String> = hidden ? [] : visible
        if page == .cards && NSApp.mainWindow?.isVisible == true {
            enabled.formUnion(["系统状态", "GPU 监控"])
        }
        tools.update(enabled: enabled, city: studio.city)
    }
    func tickStudio() {
        guard !ticking else { return }
        ticking = true
        defer { ticking = false }
        let connected = Monitor.connected()
        if displays != connected {
            let oldPrimary = displays.first?.id
            displays = connected
            if engine.running, studio.screens.mode == .separate, let key = connected.first?.id,
               oldPrimary != key, let id = studio.screens.assignments[key], id != applied,
               let wall = walls.first(where: { $0.id == id }) {
                let wasPaused = paused
                apply(wall)
                if wasPaused && !paused { pause() }
            }
        }
        let status = energy.sample(studio.power)
        if automaticPause != status.reason { automaticPause = status.reason }
        let rate = studio.power.rate(preview: true, onBattery: status.battery)
        if rate != previewRate { previewRate = rate }
        refreshTools()
        guard libraryReady, !busy, transition == nil, !editing, !applying, !welcome, detail == nil,
              NSApp.modalWindow == nil, !panels.interacting else { return }
        let now = Calendar.current.dateComponents([.hour, .minute], from: Date())
        let minute = (now.hour ?? 0) * 60 + (now.minute ?? 0)
        if studio.automation {
            var running = Set<String>()
            if studio.profiles.contains(where: { !$0.application.isEmpty }) {
                for app in NSWorkspace.shared.runningApplications {
                    for name in [app.localizedName, app.bundleIdentifier, app.executableURL?.lastPathComponent, app.bundleURL?.lastPathComponent] {
                        if let name { running.insert(name.lowercased()) }
                    }
                }
            }
            let match = studio.automatic(at: minute, running: running)
            if match?.id != lastRule {
                let oldRule = lastRule
                lastRule = match?.id
                if let match {
                    if oldRule == nil { previousProfile = (studio.active, snapshot(), paused) }
                    if match.id != studio.active { switchTo(match) }
                } else if let previous = previousProfile {
                    previousProfile = nil
                    if studio.active == oldRule {
                        changeScene(previous.desktop, profile: previous.id, pausedAfter: previous.paused)
                    }
                }
            }
        }
        guard transition == nil, !paused, automaticPause == nil else { return }
        let list = studio.playlist
        switch list.mode {
        case .off: break
        case .sequence, .random:
            if ProcessInfo.processInfo.systemUptime - lastRotation >= Double(list.minutes * 60) {
                lastRotation = ProcessInfo.processInfo.systemUptime
                quick(list.mode == .random ? "random" : "next")
            }
        case .daylight:
            if let id = list.scheduled(at: minute), lastDay != id {
                lastDay = id
                if let item = walls.first(where: { $0.id == id }), id != applied { apply(item) }
            }
        }
    }
    func quick(_ name: String) {
        guard !busy, !applying, NSApp.modalWindow == nil else { return }
        switch name {
        case "hide": toggleHidden()
        case "pause": if engine.running { pause() }
        case "cycle":
            guard !studio.profiles.isEmpty else { return }
            let index = studio.profiles.firstIndex { $0.id == studio.active } ?? -1
            switchTo(studio.profiles[(index + 1) % studio.profiles.count])
        case "prev", "next", "random":
            if let id = studio.playlist.next(name, current: applied, available: walls.map(\.id), favorites: favorites),
               let wall = walls.first(where: { $0.id == id }) { apply(wall) }
        default: break
        }
    }
    func layout() -> WidgetLayout {
        WidgetLayout(cards: visible.sorted(), frames: panels.frames(), styles: studio.styles,
            customGroups: prefs.stringArray(forKey: "customGroups") ?? [],
            overrides: prefs.dictionary(forKey: "groupMap") as? [String: String] ?? [:])
    }
    func snapshot() -> DesktopScene {
        DesktopScene(layout: layout(), wallpaper: applied, muted: muted, power: studio.power,
                     screens: studio.screens, playlist: studio.playlist)
    }
    func checkpoint() {
        guard !applying else { return }
        let before = layout()
        if studio.history.first != before { studio.history = [before] + Array(studio.history.prefix(9)) }
    }
    func restoreLayout(_ layout: WidgetLayout) {
        panels.closeAll()
        prefs.set(layout.customGroups, forKey: "customGroups")
        prefs.set(layout.overrides, forKey: "groupMap")
        studio.styles = layout.styles
        visible = Set(layout.cards)
        hidden = false
        editing = false
        prefs.set(visible.sorted(), forKey: "cards")
        for key in visible.sorted() { panels.show(key, desk: self, frame: layout.frames[key]) }
        scan()
        refreshTools()
    }
    func undoLayout() {
        guard !studio.history.isEmpty else { return }
        let previous = studio.history.removeFirst()
        restoreLayout(previous)
    }
    func saveProfile(_ name: String, template: String? = nil) {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty, clean.count <= 32, !studio.profiles.contains(where: { $0.name == clean }),
              studio.profiles.count < 64 else { alert = "方案名称须为 1 至 32 个字符且不能重复，最多保存 64 个方案。"; return }
        var scene = snapshot()
        if let template {
            scene.layout.frames = [:]
            scene.playlist.mode = .off
            let preferred: String
            switch template {
            case "work":
                preferred = "wind"
                scene.layout.cards = ["日历","便签","待办事项","group:办公学习","group:开发工具"]
            case "game":
                preferred = "city"
                scene.layout.cards = ["系统状态","GPU 监控","group:游戏"]
                scene.power.fullscreen = true
            default:
                preferred = "moon"
                scene.layout.cards = ["时钟","天气"]
                scene.muted = true
            }
            if walls.contains(where: { $0.id == preferred }) { scene.wallpaper = preferred }
        }
        let profile = DeskProfile(name: clean, desktop: scene)
        studio.profiles.append(profile)
        if template == nil { studio.active = profile.id }
    }
    func switchTo(_ profile: DeskProfile) {
        guard !editing, !busy, !panels.interacting else { alert = "请先完成当前编辑。"; return }
        changeScene(profile.desktop, profile: profile.id)
    }
    func cancelTransition() {
        transition?.cancel()
        transition = nil
    }
    private func changeScene(_ scene: DesktopScene, profile: UUID?, pausedAfter: Bool = false) {
        cancelTransition()
        let token = generation
        let screens = displays.map(\.id)
        let ids = scene.requiredMedia(connected: screens)
        let paths = ids.compactMap { id in walls.first(where: { $0.id == id })?.url }
        guard paths.count == ids.count else {
            alert = "方案的壁纸文件不可用，请先恢复文件或更新方案。"
            return
        }
        transition = Task { [weak self] in
            defer { if !Task.isCancelled { self?.transition = nil } }
            do {
                for url in paths {
                    try Task.checkCancellation()
                    try await Library.checkMedia(url)
                }
                guard !Task.isCancelled, let self else { return }
                guard self.generation == token, self.displays.map(\.id) == screens,
                      !self.editing, !self.panels.interacting,
                      profile == nil || self.studio.profiles.contains(where: { $0.id == profile }) else {
                    self.alert = "桌面或壁纸库已更改，请重新切换方案。"
                    return
                }
                try self.applyScene(scene, profile: profile)
                if pausedAfter && self.engine.running { self.pause() }
            } catch {
                if !Task.isCancelled { self?.alert = "方案中的壁纸无法播放，已保留当前桌面。" }
            }
        }
    }
    func applyScene(_ scene: DesktopScene, profile: UUID?) throws {
        let before = studio
        applying = true
        defer { applying = false }
        studio.power = scene.power
        studio.screens = scene.screens
        studio.playlist = scene.playlist
        if let id = scene.wallpaper {
            guard let wall = walls.first(where: { $0.id == id }) else {
                studio = before
                throw Library.Problem.unsupported
            }
            if studio.screens.mode == .separate, let key = displays.first?.id { studio.screens.assignments[key] = id }
            do { try engine.play(wall, muted: scene.muted, plan: currentPlan()) }
            catch {
                studio = before
                engine.plan = currentPlan()
                throw error
            }
            studio.remember(wall.id)
            applied = id
        } else {
            engine.stop()
            applied = nil
        }
        let previous = layout()
        if studio.history.first != previous { studio.history = [previous] + Array(studio.history.prefix(9)) }
        muted = scene.muted
        selected = applied
        paused = false
        restoreLayout(scene.layout)
        studio.active = profile
        lastRotation = ProcessInfo.processInfo.systemUptime
        lastDay = nil
        flush()
    }
    func backup() -> ConfigurationBackup {
        ConfigurationBackup(studio: studio, desktop: snapshot(), favorites: favorites,
            manual: prefs.stringArray(forKey: "manual") ?? [], note: note,
            automaticUpdates: prefs.object(forKey: "automaticUpdates") as? Bool ?? true,
            autoInstallUpdates: prefs.bool(forKey: "autoInstallUpdates"),
            source: prefs.string(forKey: "downloadSource") ?? "自动",
            exitBehavior: prefs.string(forKey: "exitBehavior") ?? "ask",
            wallpaperFolder: prefs.url(forKey: "wallpaperFolder")?.path)
    }
    func exportBackup() {
        let panel = NSSavePanel()
        panel.allowedContentTypes = [.json]
        panel.nameFieldStringValue = "StarDesk-macOS.json"
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do { try JSONEncoder().encode(backup()).write(to: url, options: .atomic) }
        catch { alert = "导出失败，请检查文件夹权限。" }
    }
    func readBackup() {
        guard !busy, transition == nil, !fetchingDefaults else { alert = "请等待切换、导入或下载完成。"; return }
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do {
            let value = try ConfigurationBackup.read(url)
            let question = NSAlert()
            question.messageText = "从 macOS 备份恢复配置？"
            question.informativeText = "这会覆盖现有的方案、组件、分组、便签和设置。备份含本地路径，请只恢复可信文件。原配置会保存在应用支持目录。"
            question.addButton(withTitle: "恢复配置")
            question.addButton(withTitle: "取消").keyEquivalent = "\u{1b}"
            guard question.runModal() == .alertFirstButtonReturn else { return }
            let previous = backup()
            let root = Library.local.deletingLastPathComponent()
            try Library.fm.createDirectory(at: root, withIntermediateDirectories: true)
            try JSONEncoder().encode(previous).write(to: root.appendingPathComponent("before-restore.json"), options: .atomic)
            try restoreBackup(value)
        } catch { alert = "恢复失败，请检查备份格式、macOS 版本和目录权限。" }
    }
    private func restoreBackup(_ value: ConfigurationBackup) throws {
        let previous = backup()
        let oldWalls = walls
        applying = true
        studio = value.studio
        if let folder = value.wallpaperFolder, Library.fm.fileExists(atPath: folder) {
            prefs.set(URL(fileURLWithPath: folder), forKey: "wallpaperFolder")
        } else { prefs.removeObject(forKey: "wallpaperFolder") }
        generation += 1
        walls = Library.read()
        prefs.set(value.manual, forKey: "manual")
        let missing = value.desktop.wallpaper.map { id in !walls.contains { $0.id == id } } ?? false
        var scene = value.desktop
        if missing { scene.wallpaper = nil }
        do { try applyScene(scene, profile: value.studio.active) }
        catch {
            walls = oldWalls
            applying = true
            studio = previous.studio
            prefs.set(previous.manual, forKey: "manual")
            if let folder = previous.wallpaperFolder { prefs.set(URL(fileURLWithPath: folder), forKey: "wallpaperFolder") }
            else { prefs.removeObject(forKey: "wallpaperFolder") }
            engine.plan = currentPlan()
            applying = false
            throw error
        }
        favorites = value.favorites
        note = value.note
        prefs.set(value.automaticUpdates, forKey: "automaticUpdates")
        prefs.set(value.automaticUpdates && value.autoInstallUpdates, forKey: "autoInstallUpdates")
        prefs.set(value.source, forKey: "downloadSource")
        prefs.set(value.exitBehavior, forKey: "exitBehavior")
        lastRule = nil
        previousProfile = nil
        mediaDetails.removeAll()
        Library.cache.removeAllObjects()
        if studio.order == .resolution { loadInfo() }
        installKeys()
        flush()
        alert = missing ? "配置已恢复，壁纸文件不在本机，请重新导入。" : "桌面配置已恢复。"
    }
}
