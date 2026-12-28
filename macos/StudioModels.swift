import Foundation

enum DisplayMode: String, Codable, CaseIterable {
    case primary = "仅主屏", mirror = "同步播放", span = "跨屏铺满", separate = "独立设置"
}
enum BatteryPolicy: String, Codable, CaseIterable {
    case normal = "正常播放", slow = "限制至 15 FPS", pause = "自动暂停"
}
struct PlaybackPolicy: Codable, Equatable {
    var fullscreen = false
    var lock = false
    var battery = BatteryPolicy.normal
    var desktopFPS = 0
    var previewFPS = 0
    static let rates = [0, 15, 30, 60]

    func rate(preview: Bool, onBattery: Bool) -> Int {
        onBattery && battery == .slow ? 15 : (preview ? previewFPS : desktopFPS)
    }
    func reason(locked: Bool, onBattery: Bool, full: Bool) -> String? {
        if lock && locked { return "已锁屏" }
        if fullscreen && full { return "全屏应用" }
        if battery == .pause && onBattery { return "电池供电" }
        return nil
    }
}
struct ScreenPlan: Codable, Equatable {
    var mode = DisplayMode.mirror
    var assignments = [String: String]()
}
struct EnginePlan: Codable, Equatable {
    var policy = PlaybackPolicy()
    var mode = DisplayMode.mirror
    var paths = [String: String]()
}
enum WallSort: String, Codable, CaseIterable {
    case library = "默认", recent = "最近使用", added = "导入时间", title = "名称", resolution = "分辨率"
}
enum Rotation: String, Codable, CaseIterable {
    case off = "关闭", sequence = "顺序", random = "随机", daylight = "昼夜"
}
struct Playlist: Codable, Equatable {
    var mode = Rotation.off
    var items = [String]()
    var minutes = 30
    var day: String?
    var night: String?
    var sunrise = 420
    var sunset = 1140

    var valid: Bool {
        (1...1440).contains(minutes) && (0..<1440).contains(sunrise) &&
        (0..<1440).contains(sunset) && sunrise != sunset &&
        Set(items).count == items.count && (mode != .daylight || (day != nil && night != nil))
    }
    func scheduled(at minute: Int) -> String? {
        let light = sunrise < sunset ? sunrise <= minute && minute < sunset : minute >= sunrise || minute < sunset
        return light ? day : night
    }
    mutating func remove(_ id: String) {
        items.removeAll { $0 == id }
        if day == id { day = nil }
        if night == id { night = nil }
        if mode == .daylight && (day == nil || night == nil) { mode = .off }
    }
    func next(_ action: String, current: String?, available: [String], favorites: Set<String>) -> String? {
        let ids = Set(available)
        let saved = items.filter { ids.contains($0) }
        let liked = available.filter { favorites.contains($0) }
        let choices = items.isEmpty ? (liked.isEmpty ? available : liked) : saved
        guard !choices.isEmpty else { return nil }
        if action == "random", choices.count > 1 {
            return choices.filter { $0 != current }.randomElement()
        }
        guard let i = choices.firstIndex(where: { $0 == current }) else {
            return action == "prev" ? choices.last : choices.first
        }
        return choices[(i + (action == "prev" ? choices.count - 1 : 1)) % choices.count]
    }
}
struct CardTheme: Codable, Equatable {
    var opacity = 1.0
    var radius = 21.0
    var glass = 1.0
    var font = "系统"
    var background: Int?
    var foreground: Int?
    var valid: Bool {
        (0.5...1).contains(opacity) && (0...40).contains(radius) && (0...1).contains(glass)
        && [background, foreground].compactMap { $0 }.allSatisfy { (0...0xffffff).contains($0) }
    }
}
struct WidgetLayout: Codable, Equatable {
    var cards = [String]()
    var frames = [String: CGRect]()
    var styles = [String: CardTheme]()
    var customGroups = [String]()
    var overrides = [String: String]()
    var valid: Bool {
        cards.count <= 1024 && styles.values.allSatisfy(\.valid) &&
        frames.values.allSatisfy { f in
            abs(f.origin.x) <= 1_000_000 && abs(f.origin.y) <= 1_000_000 &&
            (1...100_000).contains(f.width) && (1...100_000).contains(f.height)
        }
    }
}
struct DesktopScene: Codable, Equatable {
    var layout = WidgetLayout()
    var wallpaper: String?
    var muted = true
    var power = PlaybackPolicy()
    var screens = ScreenPlan()
    var playlist = Playlist()

    var valid: Bool {
        layout.valid && playlist.valid &&
        PlaybackPolicy.rates.contains(power.previewFPS) && PlaybackPolicy.rates.contains(power.desktopFPS)
    }
    func requiredMedia(connected: [String]) -> Set<String> {
        guard let wallpaper else { return [] }
        var result: Set<String> = [wallpaper]
        if screens.mode == .separate {
            // The primary takes the scene's wallpaper, even after a monitor swap.
            result.formUnion(connected.dropFirst().compactMap { screens.assignments[$0] })
        }
        return result
    }
    mutating func remove(_ id: String) {
        if wallpaper == id { wallpaper = nil }
        screens.assignments = screens.assignments.filter { $0.value != id }
        playlist.remove(id)
    }
}
struct DeskProfile: Codable, Identifiable, Equatable {
    var id = UUID()
    var name: String
    var desktop: DesktopScene
    var minute: Int?
    var application = ""
}
struct Todo: Codable, Identifiable, Equatable {
    var id = UUID()
    var text: String
    var done = false
}
struct Shortcut: Codable, Hashable {
    var key: String
    var modifiers = "⌃⌥"
    static let letters = Array("ABCDEFGHIJKLMNOPQRSTUVWXYZ").map(String.init)
    static let combinations = ["⌃⌥", "⌘⇧", "⌘⌥", "⌃⇧"]
    static func valid(_ keys: [Shortcut]) -> Bool {
        keys.count == actions.count && Set(keys).count == keys.count &&
            keys.allSatisfy { letters.contains($0.key) && combinations.contains($0.modifiers) }
    }
    static let actions = ["prev", "next", "random", "pause", "hide", "cycle"]
    static let names = ["上一张壁纸", "下一张壁纸", "随机切换", "暂停或继续壁纸", "显示或隐藏组件", "下一个桌面方案"]
    static let defaults = ["B","N","R","P","H","S"].map { Shortcut(key: $0) }
}
struct Studio: Codable, Equatable {
    var profiles = [DeskProfile]()
    var active: UUID?
    var automation = false
    var power = PlaybackPolicy()
    var screens = ScreenPlan()
    var playlist = Playlist()
    var styles = [String: CardTheme]()
    var history = [WidgetLayout]()
    var order = WallSort.library
    var tags = [String: [String]]()
    var recent = [String]()
    var hover = false
    var hotkeys = false
    var bindings = Shortcut.defaults
    var tasks = [Todo]()
    var city = ""
    var countdown = 10
    var focus = 25
    var rest = 5
    var valid: Bool {
        guard profiles.count <= 64, Set(profiles.map(\.id)).count == profiles.count,
              Set(profiles.map(\.name)).count == profiles.count, history.count <= 10, history.allSatisfy(\.valid),
              tasks.count <= 512, Set(tasks.map(\.id)).count == tasks.count,
              tasks.allSatisfy({ !$0.text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && $0.text.count <= 100 }),
              tags.values.allSatisfy({ $0.count <= 12 && $0.allSatisfy { $0.count <= 24 } }),
              [countdown, focus, rest].allSatisfy({ (1...1440).contains($0) }),
              city.count <= 80, Shortcut.valid(bindings), styles.values.allSatisfy(\.valid),
              DesktopScene(power: power, screens: screens, playlist: playlist).valid else { return false }
        return profiles.allSatisfy {
            $0.desktop.valid && !$0.name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty &&
            $0.name.count <= 32 && (0..<1440).contains($0.minute ?? 0)
        }
    }
    mutating func remember(_ id: String) {
        recent.removeAll { $0 == id }
        recent.insert(id, at: 0)
        recent = Array(recent.prefix(256))
    }
    mutating func forget(_ id: String) {
        tags.removeValue(forKey: id)
        recent.removeAll { $0 == id }
        screens.assignments = screens.assignments.filter { $0.value != id }
        playlist.remove(id)
        for index in profiles.indices { profiles[index].desktop.remove(id) }
    }
    func automatic(at minute: Int, running: Set<String>) -> DeskProfile? {
        guard automation else { return nil }
        if let profile = profiles.first(where: { !$0.application.isEmpty && running.contains($0.application.lowercased()) }) {
            return profile
        }
        return profiles.filter { $0.minute != nil }.min { a, b in
            (minute + 1440 - (a.minute ?? 0)) % 1440 < (minute + 1440 - (b.minute ?? 0)) % 1440
        }
    }
    static func load(_ prefs: UserDefaults) -> Studio {
        for key in ["studio.v1", "studio.previous"] {
            guard let bytes = prefs.data(forKey: key) else { continue }
            if let studio = try? JSONDecoder().decode(Studio.self, from: bytes), studio.valid {
                if key == "studio.previous" { prefs.set(bytes, forKey: "studio.v1") }
                return studio
            }
            if key == "studio.v1" { prefs.set(bytes, forKey: "studio.damaged") }
        }
        return Studio()
    }
    func persist(_ prefs: UserDefaults) {
        guard valid, let data = try? JSONEncoder().encode(self) else { return }
        if let old = prefs.data(forKey: "studio.v1"),
           let previous = try? JSONDecoder().decode(Studio.self, from: old), previous.valid {
            if previous == self { return }
            prefs.set(old, forKey: "studio.previous")
        } else { prefs.set(data, forKey: "studio.previous") }
        prefs.set(data, forKey: "studio.v1")
    }
}
struct ConfigurationBackup: Codable, Equatable {
    var format = "StarDesk.macOS"
    var version = 1
    var studio: Studio
    var desktop: DesktopScene
    var favorites: Set<String>
    var manual: [String]
    var note: String
    var automaticUpdates: Bool
    var autoInstallUpdates: Bool
    var source: String
    var exitBehavior: String
    var wallpaperFolder: String?

    static func read(_ url: URL) throws -> ConfigurationBackup {
        let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? Int.max
        guard size <= 32 * 1024 * 1024 else { throw CocoaError(.fileReadTooLarge) }
        let backup = try JSONDecoder().decode(Self.self, from: Data(contentsOf: url))
        guard backup.format == "StarDesk.macOS", backup.version == 1, backup.studio.valid,
              backup.desktop.valid else { throw CocoaError(.fileReadCorruptFile) }
        return backup
    }
}

struct FocusTimer: Equatable {
    private var deadline: Double?
    private var remaining: Double?
    var rest = false
    var completed = false
    var running: Bool { deadline != nil }
    func left(_ now: Double, minutes: Int) -> Double {
        if let deadline { return max(0, deadline - now) }
        return remaining ?? Double(minutes * 60)
    }
    func text(at now: Double, minutes: Int) -> String {
        let n = Int(ceil(left(now, minutes: minutes)))
        if n >= 3600 { return String(format: "%02d:%02d:%02d", n / 3600, n / 60 % 60, n % 60) }
        return String(format: "%02d:%02d", n / 60, n % 60)
    }
    mutating func toggle(at now: Double, minutes: Int) {
        if running {
            remaining = left(now, minutes: minutes)
            deadline = nil
        } else {
            if completed { remaining = nil }
            deadline = now + left(now, minutes: minutes)
            completed = false
        }
    }
    mutating func finish(at now: Double, pomodoro: Bool) -> Bool {
        guard let deadline, now >= deadline else { return false }
        self.deadline = nil
        completed = true
        remaining = pomodoro ? nil : 0
        if pomodoro { rest.toggle() }
        return true
    }
}

func studioSelfTest() throws {
    let forecast = Data(#"{"current":{"temperature_2m":-3.1,"weather_code":73,"relative_humidity_2m":82}}"#.utf8)
    let weather = try WeatherReading.read(forecast, place: "北京")
    precondition(weather.temp == "-3°C" && weather.text.contains("雪") && weather.text.contains("82%"))
    precondition((try? WeatherReading.read(Data(), place: "北京")) == nil)
    var clock = FocusTimer()
    clock.toggle(at: 0, minutes: 1)
    clock.toggle(at: 12.5, minutes: 1)
    clock.toggle(at: 70, minutes: 1)
    precondition(!clock.finish(at: 117, pomodoro: true))
    precondition(clock.finish(at: 118, pomodoro: true))
    precondition(clock.rest && !clock.running && !clock.finish(at: 120, pomodoro: true))
    var studio = Studio()
    studio.automation = true
    let scene = DesktopScene()
    var dual = DesktopScene(wallpaper: "wind")
    dual.screens = ScreenPlan(mode: .separate, assignments: ["A": "old", "B": "city", "C": "moon"])
    precondition(dual.requiredMedia(connected: ["A","B"]) == ["wind","city"])
    precondition(dual.requiredMedia(connected: ["B"]) == ["wind"])
    dual.screens.mode = .mirror
    precondition(dual.requiredMedia(connected: ["A","B","C"]) == ["wind"])
    studio.profiles = [
        DeskProfile(name: "日间", desktop: scene, minute: 480),
        DeskProfile(name: "夜间", desktop: scene, minute: 1200),
        DeskProfile(name: "编辑", desktop: scene, application: "Xcode")
    ]
    precondition(studio.automatic(at: 0, running: [])?.name == "夜间")
    precondition(studio.automatic(at: 480, running: [])?.name == "日间")
    precondition(studio.automatic(at: 600, running: ["xcode"])?.name == "编辑")
    studio.playlist.items = ["A", "B"]
    precondition(studio.playlist.next("prev", current: "A", available: ["A","B"], favorites: []) == "B")
    studio.playlist.day = "A"
    studio.playlist.night = "B"
    precondition(studio.playlist.scheduled(at: 0) == "B")
    studio.tasks = [Todo(text: "本地测试")]
    let data = try JSONEncoder().encode(studio)
    let copy = try JSONDecoder().decode(Studio.self, from: data)
    precondition(copy.valid && copy == studio)
    precondition(studio.playlist.next("random", current: "A", available: ["A", "B"], favorites: []) == "B")
    precondition(studio.playlist.next("next", current: nil, available: ["C"], favorites: []) == nil)
    var invalid = studio
    invalid.profiles.append(studio.profiles[0])
    precondition(!invalid.valid)
    invalid = studio
    invalid.styles["时钟"] = CardTheme(opacity: 0.1)
    precondition(!invalid.valid)
    invalid = studio
    invalid.bindings[1] = invalid.bindings[0]
    precondition(!invalid.valid)
    invalid.bindings[1].modifiers = "⌘⇧"
    precondition(invalid.valid)
    invalid.bindings[1].key = "?"
    precondition(!invalid.valid)
    let battery = PlaybackPolicy(fullscreen: true, lock: true, battery: .slow, desktopFPS: 60, previewFPS: 30)
    precondition(battery.reason(locked: true, onBattery: true, full: true) == "已锁屏")
    precondition(battery.rate(preview: true, onBattery: false) == 30 && battery.rate(preview: false, onBattery: true) == 15)

    let name = "StarDeskSelfTest-" + UUID().uuidString
    let prefs = UserDefaults(suiteName: name)!
    defer { prefs.removePersistentDomain(forName: name) }
    studio.persist(prefs)
    var revised = studio
    revised.city = "上海"
    revised.persist(prefs)
    revised.persist(prefs)
    let damaged = Data("bad".utf8)
    prefs.set(damaged, forKey: "studio.v1")
    precondition(Studio.load(prefs) == studio && prefs.data(forKey: "studio.damaged") == damaged)
    precondition(Studio.load(prefs) == studio)

    let file = FileManager.default.temporaryDirectory.appendingPathComponent(name + ".json")
    defer { try? FileManager.default.removeItem(at: file) }
    var backup = ConfigurationBackup(studio: studio, desktop: scene, favorites: ["A"], manual: [], note: "便签",
        automaticUpdates: false, autoInstallUpdates: false, source: "自动", exitBehavior: "ask")
    try JSONEncoder().encode(backup).write(to: file)
    let loaded = try ConfigurationBackup.read(file)
    precondition(loaded == backup)
    backup.version += 1
    try JSONEncoder().encode(backup).write(to: file)
    precondition((try? ConfigurationBackup.read(file)) == nil)
}
