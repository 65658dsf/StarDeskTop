import SwiftUI
import AppKit

extension Color {
    init(rgb: Int) {
        self.init(.sRGB, red: Double(rgb >> 16 & 255) / 255,
                  green: Double(rgb >> 8 & 255) / 255, blue: Double(rgb & 255) / 255, opacity: 1)
    }
    var rgb: Int {
        let c = NSColor(self).usingColorSpace(.sRGB) ?? .white
        return (Int(c.redComponent * 255) << 16) | (Int(c.greenComponent * 255) << 8) | Int(c.blueComponent * 255)
    }
}
extension CardTheme {
    var design: Font.Design {
        switch font {
        case "圆体": return .rounded
        case "衬线": return .serif
        case "等宽": return .monospaced
        default: return .default
        }
    }
}

struct WelcomeView: View {
    @ObservedObject var desk: Desk
    @State private var step = 0
    let steps = [
        ("photo.on.rectangle","选择一张壁纸","导入图片、动图或视频。单击缩略图预览，喜欢时再应用到桌面。"),
        ("square.grid.2x2","放置桌面组件","在组件库开启时钟、便签或待办。开启编辑后可对齐卡片，按住 Option 可移动到任意位置。"),
        ("rectangle.3.group","保存你的桌面","到「桌面方案」保存布局和播放策略。点击菜单栏星形图标可随时切换。")
    ]
    var body: some View {
        let current = steps[step]
        VStack(alignment: .leading, spacing: 18) {
            Text("欢迎使用 StarDesk").font(.headline)
            Image(systemName: current.0).font(.largeTitle).foregroundStyle(.mint)
            Text(current.1).font(.title.bold())
            Text(current.2).frame(minHeight: 48, alignment: .topLeading)
            HStack {
                Text("\(step + 1) / 3").foregroundStyle(.secondary)
                Spacer()
                Button(step == 0 ? "跳过" : "上一步") {
                    if step == 0 { desk.welcome = false } else { step -= 1 }
                }
                Button(step == 2 ? "进入壁纸库" : "下一步") {
                    if step == 2 { desk.page = .walls; desk.welcome = false } else { step += 1 }
                }.keyboardShortcut(.defaultAction)
            }
        }.padding(28).frame(width: 480)
    }
}

private func clockTime(_ minute: Binding<Int>) -> Binding<Date> {
    Binding(get: {
        let value = minute.wrappedValue
        return Calendar.current.date(bySettingHour: value / 60, minute: value % 60, second: 0, of: Date()) ?? Date()
    }, set: {
        let parts = Calendar.current.dateComponents([.hour,.minute], from: $0)
        minute.wrappedValue = (parts.hour ?? 0) * 60 + (parts.minute ?? 0)
    })
}
private struct ProfileEditor: View {
    @ObservedObject var desk: Desk
    @State var draft: DeskProfile
    @Environment(\.dismiss) private var dismiss
    var body: some View {
        let name = draft.name.trimmingCharacters(in: .whitespacesAndNewlines)
        VStack(alignment: .leading, spacing: 16) {
            Text("编辑方案和切换规则").font(.title2.bold())
            TextField("方案名称", text: $draft.name)
            Toggle("每天定时切换", isOn: Binding(get: { draft.minute != nil }, set: { draft.minute = $0 ? 480 : nil }))
            if draft.minute != nil {
                DatePicker("开始时间", selection: clockTime(Binding(get: { draft.minute ?? 480 }, set: { draft.minute = $0 })), displayedComponents: .hourAndMinute)
            }
            TextField("运行的应用名称或标识，如 Xcode（可留空）", text: $draft.application)
            Text("需要开启「自动切换」。程序规则优先于每天的定时。").foregroundStyle(.secondary)
            HStack {
                Spacer()
                Button("取消") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("保存") {
                    guard let i = desk.studio.profiles.firstIndex(where: { $0.id == draft.id }) else { return }
                    draft.name = name
                    draft.application = draft.application.trimmingCharacters(in: .whitespacesAndNewlines)
                    desk.studio.profiles[i] = draft
                    dismiss()
                }.keyboardShortcut(.defaultAction)
                    .disabled(name.isEmpty || name.count > 32 || desk.studio.profiles.contains { $0.name == name && $0.id != draft.id })
            }
        }.padding(26).frame(width: 460)
    }
}

struct StudioView: View {
    @ObservedObject var desk: Desk
    @State private var name = ""
    @State private var editProfile: DeskProfile?
    @State private var styleKey = "时钟"
    @State private var city = ""
    static let tabs = ["方案","播放","屏幕","外观","快捷键","组件","备份"]
    var body: some View {
        VStack(spacing: 14) {
            Picker("桌面方案", selection: $desk.tab) {
                ForEach(Self.tabs.indices, id: \.self) { i in Text(Self.tabs[i]).tag(i) }
            }.labelsHidden().pickerStyle(.segmented).controlSize(.large)
            ScrollView {
                LazyVStack(spacing: 12) {
                    switch desk.tab {
                    case 0: profiles
                    case 1: playback
                    case 2: screens
                    case 3: appearance
                    case 4: keys
                    case 5: tools
                    default: backups
                    }
                }.padding(3)
            }.id(desk.tab)
        }
        .sheet(item: $editProfile) { ProfileEditor(desk: desk, draft: $0) }
        .onAppear { city = desk.studio.city }
        .onChange(of: desk.studio.city) { city = $0 }
    }

    private func row<Content: View>(_ icon: String, _ title: String, _ note: String = "", @ViewBuilder actions: () -> Content) -> some View {
        HStack(spacing: 14) {
            Image(systemName: icon).font(.title3).frame(width: 32)
            VStack(alignment: .leading, spacing: 5) {
                Text(title).font(.headline).lineLimit(2)
                if !note.isEmpty { Text(note).font(.caption).foregroundStyle(.secondary).lineLimit(3) }
            }
            Spacer(minLength: 8)
            actions()
        }.padding(16).frame(minHeight: 69).glass()
    }
    private func title(_ id: String?) -> String {
        desk.walls.first { $0.id == id }?.title ?? (id == nil ? "系统桌面" : "壁纸文件不可用")
    }
    private var profiles: some View {
        Group {
            row("rectangle.3.group", "保存当前桌面", "保存壁纸、组件布局、图标分组和播放策略") {
                TextField("方案名称", text: $name).frame(width: 140)
                Button("保存") { desk.saveProfile(name); name = "" }.buttonStyle(.borderedProminent).disabled(name.isEmpty)
            }
            templateOptions
            row("clock", "自动切换", "运行中的应用优先，其他时间按每天的定时切换") {
                Toggle("启用", isOn: $desk.studio.automation).labelsHidden().toggleStyle(.switch)
            }
            ForEach(desk.studio.profiles) { p in profileRow(p) }
            row("arrow.uturn.backward", "历史布局", "最多保留最近 10 次调整") {
                Button("撤销上次调整", action: desk.undoLayout).disabled(desk.studio.history.isEmpty)
                Button("查看指南") { desk.welcome = true }
            }
        }
    }
    private struct Template: Identifiable {
        let id: String
        let name: String
        let wall: String
        let icon: String
        let hint: String
    }
    private static let templates = [
        Template(id: "work", name: "工作模式", wall: "wind", icon: "briefcase", hint: "日历 · 便签 · 待办"),
        Template(id: "game", name: "游戏模式", wall: "city", icon: "gamecontroller", hint: "性能监控 · 全屏暂停"),
        Template(id: "night", name: "夜间模式", wall: "moon", icon: "moon", hint: "时钟 · 天气 · 静音")
    ]
    @ViewBuilder private func cover(_ id: String?, icon: String) -> some View {
        if let wall = desk.walls.first(where: { $0.id == id }) {
            Picture(wall: wall, size: 512)
        } else {
            ZStack { Color.indigo.opacity(0.25); Image(systemName: icon).font(.title) }
        }
    }
    @ViewBuilder private var templateOptions: some View {
        let options = Self.templates.filter { item in !desk.studio.profiles.contains { $0.name == item.name } }
        if desk.studio.profiles.isEmpty {
            HStack(spacing: 12) {
                ForEach(options) { item in
                    Button {
                        desk.saveProfile(item.name, template: item.id)
                    } label: {
                        VStack(alignment: .leading, spacing: 7) {
                            cover(item.wall, icon: item.icon).frame(height: 88).clipShape(RoundedRectangle(cornerRadius: 12))
                            HStack {
                                Label(item.name, systemImage: item.icon).font(.headline)
                                Spacer()
                                Image(systemName: "plus.circle")
                            }
                            Text(item.hint).font(.caption).lineLimit(1)
                        }.padding(12).frame(maxWidth: .infinity).glass()
                    }.buttonStyle(.plain)
                }
            }
        } else if !options.isEmpty {
            row("sparkles", "添加模板", "添加后可切换、调整和覆盖保存") {
                ForEach(options) { item in
                    Button(item.name) { desk.saveProfile(item.name, template: item.id) }
                }
            }
        }
    }
    private func profileRow(_ p: DeskProfile) -> some View {
        let active = p.id == desk.studio.active
        let time = p.minute.map { String(format: "每天 %02d:%02d", $0 / 60, $0 % 60) }
        let rule = [time, p.application.isEmpty ? nil : p.application].compactMap { $0 }.joined(separator: " · ")
        return HStack(spacing: 12) {
            Button { desk.switchTo(p) } label: {
                cover(p.desktop.wallpaper, icon: "display").frame(width: 112, height: 72)
                    .clipShape(RoundedRectangle(cornerRadius: 12))
            }.buttonStyle(.plain).help("切换方案")
            VStack(alignment: .leading, spacing: 5) {
                Text(p.name + (active ? " · 使用中" : "")).font(.headline).lineLimit(1)
                Text("\(p.desktop.layout.cards.count) 个组件与分组 · " + title(p.desktop.wallpaper))
                    .foregroundStyle(.secondary).lineLimit(1)
                Label(rule.isEmpty ? "手动切换" : rule, systemImage: "clock").font(.caption).lineLimit(1)
            }
            Spacer(minLength: 5)
            Button("切换") { desk.switchTo(p) }.buttonStyle(.borderedProminent)
            Button("编辑规则") { editProfile = p }
            Menu("更多") {
                Button("用当前桌面覆盖") { modify(p, remove: false) }
                Button("删除方案", role: .destructive) { modify(p, remove: true) }
            }.fixedSize()
        }.padding(14).glass()
    }
    private func modify(_ p: DeskProfile, remove: Bool) {
        let prompt = NSAlert()
        prompt.messageText = remove ? "删除「\(p.name)」方案？" : "用当前桌面覆盖「\(p.name)」？"
        prompt.informativeText = remove ? "只移除方案，当前桌面和源文件都会保留。" : "原有的自动切换规则会保留。"
        prompt.addButton(withTitle: remove ? "删除" : "覆盖")
        prompt.addButton(withTitle: "取消").keyEquivalent = "\u{1b}"
        guard prompt.runModal() == .alertFirstButtonReturn, let i = desk.studio.profiles.firstIndex(where: { $0.id == p.id }) else { return }
        if remove {
            desk.studio.profiles.remove(at: i)
            if desk.studio.active == p.id { desk.studio.active = nil }
        } else {
            let desktop = desk.snapshot()
            desk.studio.profiles[i].desktop = desktop
            desk.studio.active = p.id
        }
    }

    private func picker(_ selection: Binding<String?>, empty: String = "选择壁纸") -> some View {
        Picker("壁纸", selection: selection) {
            Text(empty).tag(String?.none)
            ForEach(desk.walls) { wall in Text(wall.title).tag(Optional(wall.id)) }
        }.labelsHidden().frame(width: 178)
    }
    private func fps(_ rate: Binding<Int>) -> some View {
        Picker("帧率上限", selection: rate) {
            ForEach(PlaybackPolicy.rates, id: \.self) { n in
                Text(n == 0 ? "跟随源帧率" : "\(n) FPS").tag(n)
            }
        }.labelsHidden().frame(width: 150)
    }
    private var playback: some View {
        Group {
            row("play.circle", title(desk.applied), desk.automaticPause ?? "当前桌面") {
                Button("上一张") { desk.quick("prev") }
                Button("下一张") { desk.quick("next") }
                Button("随机") { desk.quick("random") }
                Button(desk.paused ? "继续" : "暂停") { desk.quick("pause") }.disabled(!desk.engine.running)
            }
            row("arrow.triangle.2.circlepath", "壁纸轮播", "昼夜模式需先选择两张壁纸") {
                Picker("模式", selection: Binding(get: { desk.studio.playlist.mode }, set: { next in
                    if next == .daylight && (desk.studio.playlist.day == nil || desk.studio.playlist.night == nil) {
                        desk.alert = "请先选择白天和夜间的壁纸。"
                    } else { desk.studio.playlist.mode = next }
                })) {
                    ForEach(Rotation.allCases, id: \.self) { Text($0.rawValue) }
                }.labelsHidden().pickerStyle(.segmented).frame(width: 244)
            }
            row("clock", "切换间隔") {
                Stepper("\(desk.studio.playlist.minutes) 分钟", value: $desk.studio.playlist.minutes, in: 1...1440)
            }
            daylightRow(day: true)
            daylightRow(day: false)
            power
            playlist
        }
    }
    private func daylightRow(day: Bool) -> some View {
        let minute = Binding<Int>(get: { day ? desk.studio.playlist.sunrise : desk.studio.playlist.sunset }, set: { value in
            let other = day ? desk.studio.playlist.sunset : desk.studio.playlist.sunrise
            guard value != other else { desk.alert = "白天和夜间不能同时开始。"; return }
            if day { desk.studio.playlist.sunrise = value } else { desk.studio.playlist.sunset = value }
        })
        let item = Binding<String?>(get: { day ? desk.studio.playlist.day : desk.studio.playlist.night }, set: { value in
            if day { desk.studio.playlist.day = value } else { desk.studio.playlist.night = value }
            if value == nil && desk.studio.playlist.mode == .daylight { desk.studio.playlist.mode = .off }
        })
        return row(day ? "sun.max" : "moon", day ? "白天开始" : "夜间开始") {
            DatePicker("时间", selection: clockTime(minute), displayedComponents: .hourAndMinute).labelsHidden()
            picker(item)
        }
    }
    private var power: some View {
        Group {
            row("rectangle.expand.vertical", "全屏应用时暂停", "退出全屏后恢复，保留手动暂停状态") {
                Toggle("全屏暂停", isOn: $desk.studio.power.fullscreen).labelsHidden().toggleStyle(.switch)
            }
            row("lock", "锁屏时暂停") {
                Toggle("锁屏暂停", isOn: $desk.studio.power.lock).labelsHidden().toggleStyle(.switch)
            }
            row("battery.75", "使用电池时") {
                Picker("电池策略", selection: $desk.studio.power.battery) {
                    ForEach(BatteryPolicy.allCases, id: \.self) { Text($0.rawValue) }
                }.labelsHidden().frame(width: 158)
            }
            row("display", "桌面帧率上限") { fps($desk.studio.power.desktopFPS) }
            row("film", "预览帧率上限") { fps($desk.studio.power.previewFPS) }
            row("cursorarrow", "悬停预览", "鼠标停在视频封面时静音预览 4 秒") {
                Toggle("预览", isOn: $desk.studio.hover).labelsHidden().toggleStyle(.switch)
            }
        }
    }
    private var playlist: some View {
        Group {
            row("list.number", "播放列表 · \(desk.studio.playlist.items.count) 张", "留空时优先使用收藏，否则使用全部壁纸") {
                Menu("添加或移出") {
                    ForEach(desk.walls) { wall in
                        Button((desk.studio.playlist.items.contains(wall.id) ? "✓  " : "") + wall.title) { desk.queue(wall.id) }
                    }
                }.fixedSize()
            }
            ForEach(desk.studio.playlist.items, id: \.self) { id in
                row("photo", title(id)) {
                    Button("上移") {
                        guard let i = desk.studio.playlist.items.firstIndex(of: id), i > 0 else { return }
                        desk.studio.playlist.items.swapAt(i, i - 1)
                    }.disabled(desk.studio.playlist.items.first == id)
                    Button("移出") { desk.queue(id) }
                }
            }
        }
    }

    private var screens: some View {
        Group {
            row("display.2", "显示模式", "跨屏按系统中的显示排列铺满，独立模式只在主屏播放声音") {
                Picker("显示模式", selection: Binding(get: { desk.studio.screens.mode }, set: { desk.setDisplayMode($0) })) {
                    ForEach(DisplayMode.allCases, id: \.self) { Text($0.rawValue) }
                }.labelsHidden().frame(width: 154)
            }
            ForEach(desk.displays) { screen in
                row("display", screen.title, screen.primary ? "主屏" : "外接显示器") {
                    if screen.primary {
                        picker(Binding(get: { desk.applied }, set: { id in
                            if let wall = desk.walls.first(where: { $0.id == id }) { desk.apply(wall) }
                            else { desk.restore() }
                        }), empty: "系统桌面")
                    } else if desk.studio.screens.mode == .separate {
                        picker(Binding(get: { desk.studio.screens.assignments[screen.id] },
                                       set: { desk.studio.screens.assignments[screen.id] = $0 }),
                               empty: "系统桌面").disabled(desk.applied == nil)
                    } else {
                        Text(desk.studio.screens.mode == .primary ? "系统桌面" : title(desk.applied)).lineLimit(1)
                    }
                }
            }
            if desk.applied == nil { Text("请先为主屏应用本地壁纸。").foregroundStyle(.secondary) }
        }
    }
    private var appearance: some View {
        let theme = Binding<CardTheme>(get: { desk.studio.styles[styleKey] ?? CardTheme() }, set: { desk.studio.styles[styleKey] = $0 })
        let choices = GlassCard.types + desk.visible.filter { $0.hasPrefix("group:") }.sorted()
        return Group {
            row("paintpalette", "配置单个组件", "只影响所选组件，变更实时预览") {
                Picker("组件", selection: $styleKey) {
                    ForEach(choices, id: \.self) { key in Text(key.hasPrefix("group:") ? String(key.dropFirst(6)) : key).tag(key) }
                }.labelsHidden().frame(width: 160)
                Button("恢复默认") { desk.studio.styles[styleKey] = nil }
            }
            row("square.stack", "不透明度", "\(Int(theme.wrappedValue.opacity * 100))%") {
                Slider(value: theme.opacity, in: 0.5...1, step: 0.05).frame(width: 225)
            }
            row("rectangle.roundedtop", "圆角", "\(Int(theme.wrappedValue.radius)) 点") {
                Slider(value: theme.radius, in: 0...40, step: 1).frame(width: 225)
            }
            row("drop", "玻璃强度", "\(Int(theme.wrappedValue.glass * 100))%") {
                Slider(value: theme.glass, in: 0...1, step: 0.05).frame(width: 225)
            }
            row("textformat", "字体") {
                Picker("字体", selection: theme.font) {
                    ForEach(["系统","圆体","衬线","等宽"], id: \.self) { Text($0) }
                }.labelsHidden().pickerStyle(.segmented).frame(width: 242)
            }
            row("eyedropper", "卡片配色") {
                ColorPicker("底色", selection: Binding(get: { Color(rgb: theme.wrappedValue.background ?? 0x222942) },
                    set: { theme.wrappedValue.background = $0.rgb }), supportsOpacity: false)
                ColorPicker("文字", selection: Binding(get: { Color(rgb: theme.wrappedValue.foreground ?? 0xffffff) },
                    set: { theme.wrappedValue.foreground = $0.rgb }), supportsOpacity: false)
            }
            GlassCard(desk: desk, key: styleKey, desktop: false).frame(width: 330, height: 260).id(styleKey)
        }
    }

    private func chord(_ i: Int, _ part: WritableKeyPath<Shortcut, String>) -> Binding<String> {
        Binding(get: { desk.studio.bindings[i][keyPath: part] }, set: { value in
            var bindings = desk.studio.bindings
            bindings[i][keyPath: part] = value
            desk.setKeys(bindings, enabled: desk.studio.hotkeys)
        })
    }
    private var keys: some View {
        Group {
            row("keyboard", "全局快捷键", desk.hotkeyError.isEmpty ? "在其他应用中也可使用" : desk.hotkeyError) {
                Button("恢复默认") { desk.setKeys(Shortcut.defaults, enabled: desk.studio.hotkeys) }
                Toggle("启用", isOn: Binding(get: { desk.studio.hotkeys }, set: {
                    desk.setKeys(desk.studio.bindings, enabled: $0)
                })).labelsHidden().toggleStyle(.switch)
            }
            ForEach(Shortcut.actions.indices, id: \.self) { i in
                row("command", Shortcut.names[i]) {
                    Picker("组合", selection: chord(i, \.modifiers)) {
                        ForEach(Shortcut.combinations, id: \.self) { Text($0) }
                    }.labelsHidden().frame(width: 100)
                    Picker("按键", selection: chord(i, \.key)) {
                        ForEach(Shortcut.letters, id: \.self) { Text($0) }
                    }.labelsHidden().frame(width: 82)
                }
            }
        }
    }
    private func minutes(_ label: String, _ count: Binding<Int>, focus: Bool) -> some View {
        row("timer", label, "更改时长会重置对应计时器") {
            Stepper("\(count.wrappedValue) 分钟", value: count, in: 1...1440)
                .onChange(of: count.wrappedValue) { _ in
                    if focus { desk.tools.focus = FocusTimer() } else { desk.tools.countdown = FocusTimer() }
                }
        }
    }
    private var tools: some View {
        Group {
            row("square.grid.2x2", "组件库", "管理桌面卡片，查看待办和系统状态") {
                Button("打开组件库") { desk.page = .cards }
            }
            row("cloud.sun", "天气城市", "只在启用天气组件后发送城市名给 Open-Meteo，留空停止查询") {
                TextField("城市名", text: $city).frame(width: 125)
                Button("保存") { desk.studio.city = city.trimmingCharacters(in: .whitespacesAndNewlines) }.disabled(city.count > 80)
            }
            minutes("倒计时", $desk.studio.countdown, focus: false)
            minutes("番茄钟 · 专注", $desk.studio.focus, focus: true)
            minutes("番茄钟 · 休息", $desk.studio.rest, focus: true)
            row("note.text", "便签和待办", "所有桌面方案共用同一份内容，切换方案时不会覆盖。") {}
        }
    }
    private var backups: some View {
        Group {
            row("shippingbox", "导出配置", "包含布局、分组、收藏、标签、便签、待办、方案和设置") {
                Button("导出备份", action: desk.exportBackup).buttonStyle(.borderedProminent)
            }
            row("square.and.arrow.down", "恢复配置", "请选择可信的 StarDesk macOS 备份") {
                Button("选择备份", action: desk.readBackup)
            }
            row("info.circle", "请妥善保管备份", "JSON 文件包含明文便签和本机路径，不含壁纸文件。登录项仍由系统管理。") {}
            row("folder", "最近导入", desk.importing.isEmpty ? "暂无记录" : desk.importing) {
                if !desk.failures.isEmpty { Button("重试失败项") { desk.importFiles(desk.failures) }.disabled(desk.busy) }
            }
            ForEach(desk.failures, id: \.path) { url in
                row("exclamationmark.circle", url.lastPathComponent, "请检查文件权限、格式或存储空间。") {}
            }
            row("arrow.down.circle", "默认壁纸", desk.downloadNotice) {
                Button("补齐缺少文件", action: desk.fetchDefaults).disabled(desk.fetchingDefaults)
            }
            ForEach(desk.failedDefaults, id: \.self) { path in row("exclamationmark.circle", path, "下载失败") {} }
        }
    }
}
