import SwiftUI
import AppKit

private final class CardPanel: NSPanel, NSWindowDelegate {
    weak var desk: Desk?
    var changing = false
    var aligning = false
    override var canBecomeKey: Bool { true }
    func windowWillMove(_ notification: Notification) {
        guard !aligning else { return }
        if !changing { desk?.checkpoint() }
        changing = true
    }
    func windowWillStartLiveResize(_ notification: Notification) {
        if !changing { desk?.checkpoint() }
        changing = true
    }
    func windowDidEndLiveResize(_ notification: Notification) { changing = false }
    func windowDidMove(_ notification: Notification) {
        guard !aligning, changing else { return }
        if NSEvent.pressedMouseButtons == 0 { changing = false }
        if desk?.editing == true && !NSEvent.modifierFlags.contains(.option) {
            aligning = true
            desk?.panels.snap(self)
            aligning = false
        }
    }
}

@MainActor
final class Panels {
    private var windows = [String:CardPanel]()
    var interacting: Bool {
        windows.values.contains { $0.inLiveResize || ($0.changing && NSEvent.pressedMouseButtons != 0) ||
            ($0.isKeyWindow && $0.firstResponder is NSTextView) }
    }
    func frames() -> [String: CGRect] { windows.mapValues { $0.frame } }
    func hide(_ hidden: Bool) {
        for panel in windows.values {
            if hidden { panel.orderOut(nil) } else { panel.orderFrontRegardless() }
        }
    }
    func closeAll() { for key in Array(windows.keys) { close(key) } }
    func snap(_ window: NSPanel) {
        let area = window.screen?.visibleFrame ?? .zero
        let frame = window.frame
        var xx = [area.minX + 12, area.maxX - frame.width - 12]
        var yy = [area.minY + 12, area.maxY - frame.height - 12]
        for panel in windows.values where panel !== window {
            let other = panel.frame
            xx += [other.minX, other.maxX - frame.width, other.maxX + 12, other.minX - frame.width - 12]
            yy += [other.minY, other.maxY - frame.height, other.maxY + 12, other.minY - frame.height - 12]
        }
        let x = xx.min { abs($0-frame.minX) < abs($1-frame.minX) } ?? frame.minX
        let y = yy.min { abs($0-frame.minY) < abs($1-frame.minY) } ?? frame.minY
        let target = CGPoint(x: abs(x-frame.minX) < 9 ? x : frame.minX, y: abs(y-frame.minY) < 9 ? y : frame.minY)
        if target != frame.origin { window.setFrameOrigin(target) }
    }
    func close(_ key: String) {
        guard let panel = windows.removeValue(forKey: key) else { return }
        panel.delegate = nil
        panel.saveFrame(usingName: "StarDesk-" + key)
        panel.setFrameAutosaveName("")
        panel.close()
    }
    func show(_ key: String, desk: Desk, frame: CGRect? = nil) {
        guard windows[key] == nil else { return }
        let area = NSScreen.main?.visibleFrame ?? .init(x: 0, y: 0, width: 1280, height: 800)
        let h: CGFloat = key == "时钟" ? 154 : 262
        let n = windows.count
        let y = area.maxY - h - 20 - CGFloat(n % 3) * 276
        let rect = NSRect(x: max(area.minX, area.maxX - 340 - CGFloat(n / 3) * 334),
                          y: max(area.minY + 8, y), width: 320, height: h)
        let window = CardPanel(contentRect: rect, styleMask: [.borderless, .resizable, .nonactivatingPanel], backing: .buffered, defer: false)
        window.isFloatingPanel = false
        window.hidesOnDeactivate = false
        window.isReleasedWhenClosed = false
        window.isMovableByWindowBackground = true
        window.isOpaque = false
        window.backgroundColor = .clear
        window.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]
        window.level = .init(rawValue: Int(CGWindowLevelForKey(.desktopIconWindow)) + 1)
        let view = NSHostingView(rootView: GlassCard(desk: desk, key: key, desktop: true).padding(2))
        view.sizingOptions = []
        window.contentView = view
        window.minSize = NSSize(width: 248, height: ["时钟","便签"].contains(key) ? 138 : 202)
        window.setFrameAutosaveName("StarDesk-" + key)
        let desired = frame ?? window.frame
        let bounds = NSScreen.screens.max(by: {
            $0.visibleFrame.intersection(desired).width < $1.visibleFrame.intersection(desired).width
        })?.visibleFrame ?? area
        let width = min(bounds.width, max(window.minSize.width, desired.width))
        let height = min(bounds.height, max(window.minSize.height, desired.height))
        let left = min(bounds.maxX - width, max(bounds.minX, desired.minX))
        let bottom = min(bounds.maxY - height, max(bounds.minY, desired.minY))
        window.setFrame(NSRect(x: left, y: bottom, width: width, height: height), display: false)
        window.desk = desk
        window.delegate = window
        if !desk.hidden { window.orderFrontRegardless() }
        windows[key] = window
    }
}

struct IconGrid: View {
    @ObservedObject var desk: Desk
    let name: String
    var body: some View {
        ScrollView {
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 72), spacing: 5)], spacing: 6) {
                ForEach(desk.groups[name] ?? [], id: \.path) { url in
                    IconTile(desk: desk, url: url)
                }
            }
        }
    }
}
struct IconTile: View {
    @ObservedObject var desk: Desk
    let url: URL
    @State private var hover = false
    var body: some View {
        Button { NSWorkspace.shared.open(url) } label: {
            VStack(spacing: 5) {
                Image(nsImage: NSWorkspace.shared.icon(forFile: url.path)).resizable().frame(width: 32, height: 32)
                Text(Library.fm.displayName(atPath: url.path)).font(.caption).lineLimit(1)
            }
            .frame(maxWidth: .infinity).padding(.vertical, 7)
            .background(.white.opacity(hover ? 0.22 : 0), in: RoundedRectangle(cornerRadius: 10))
            .contentShape(Rectangle())
        }.buttonStyle(.plain).help(url.path).onHover { hover = $0 }
        .contextMenu {
            Button("打开") { NSWorkspace.shared.open(url) }
            Button("在访达中显示") { NSWorkspace.shared.activateFileViewerSelecting([url]) }
            Menu("移到分组") {
                ForEach(desk.groups.keys.sorted(), id: \.self) { group in
                    Button(group) { desk.move(url, to: group) }
                }
                Button("恢复自动分类") { desk.move(url, to: nil) }
            }
        }
        .onDrop(of: [.fileURL], isTargeted: $hover) { items in
            guard url.pathExtension.lowercased() == "app" else { return false }
            for item in items {
                item.loadObject(ofClass: NSURL.self) { object, _ in
                    guard let file = object as? URL, file.isFileURL else { return }
                    DispatchQueue.main.async {
                        NSWorkspace.shared.open([file], withApplicationAt: url, configuration: NSWorkspace.OpenConfiguration())
                    }
                }
            }
            return true
        }
    }
}

private struct StatusCard: View {
    @ObservedObject var tools: DesktopTools
    var body: some View {
        ScrollView {
            VStack(spacing: 12) {
                if let report = tools.system {
                    if let cpu = report.utilization(since: tools.previousSystem) { line("CPU", cpu) }
                    if let memory = report.memory { line("内存", memory) }
                    if let (down, up) = report.rates(since: tools.previousSystem) {
                        HStack {
                            Label(down, systemImage: "arrow.down")
                            Spacer()
                            Label(up, systemImage: "arrow.up")
                        }.monospacedDigit().lineLimit(1).minimumScaleFactor(0.75)
                    }
                    ForEach(report.disks.indices, id: \.self) { i in
                        line(report.disks[i].name, report.disks[i].used)
                    }
                } else { ProgressView().controlSize(.small) }
            }
        }
    }
    func line(_ name: String, _ value: Double) -> some View {
        VStack {
            HStack { Text(name).lineLimit(1); Spacer(); Text(value, format: .percent.precision(.fractionLength(0))) }
            ProgressView(value: value).tint(.mint)
        }
    }
}

struct GlassCard: View {
    @ObservedObject var desk: Desk
    let key: String
    let desktop: Bool
    @State private var day = Date()
    @FocusState private var editingNote: Bool
    static let types = ["时钟", "日历", "便签", "系统状态", "天气", "待办事项", "倒计时", "番茄钟", "媒体控制", "GPU 监控"]
    static let icons = ["时钟":"clock", "日历":"calendar", "便签":"note.text", "系统状态":"waveform.path.ecg",
        "天气":"cloud.sun", "待办事项":"checklist", "倒计时":"timer", "番茄钟":"hourglass", "媒体控制":"music.note", "GPU 监控":"cpu"]
    var title: String { key.hasPrefix("group:") ? String(key.dropFirst(6)) : key }
    var body: some View {
        let theme = desk.studio.styles[key] ?? CardTheme()
        let shape = RoundedRectangle(cornerRadius: theme.radius, style: .continuous)
        VStack(spacing: 10) {
            HStack {
                Label(title, systemImage: Self.icons[key] ?? "folder").font(.system(.headline, design: theme.design))
                Spacer()
                if desktop {
                    Button { desk.toggle(key) } label: { Image(systemName: "xmark").padding(4) }.buttonStyle(.plain)
                } else {
                    Toggle("放到桌面", isOn: Binding(get: {desk.visible.contains(key)}, set: { _ in desk.toggle(key) }))
                        .labelsHidden().toggleStyle(.switch).help("放到桌面")
                }
            }
            Divider()
            Group {
                switch key {
                case "时钟":
                    TimelineView(.periodic(from: .now, by: 1)) { now in
                        VStack {
                            Text(now.date, style: .time).font(.system(size: 38, weight: .semibold, design: theme.design)).monospacedDigit()
                            Text(now.date.formatted(.dateTime.month().day().weekday(.wide))).foregroundStyle(.secondary)
                        }
                    }
                case "日历":
                    ScrollView { DatePicker("日期", selection: $day, displayedComponents: .date).labelsHidden().datePickerStyle(.graphical) }
                case "便签":
                    TextEditor(text: $desk.note).scrollContentBackground(.hidden).padding(6)
                        .focused($editingNote).onChange(of: editingNote) { focused in
                            if !focused { desk.flush() }
                        }
                        .background(.black.opacity(0.1), in: RoundedRectangle(cornerRadius: 9))
                case "系统状态": StatusCard(tools: desk.tools)
                case "天气", "待办事项", "倒计时", "番茄钟", "媒体控制", "GPU 监控":
                    ToolCard(desk: desk, tools: desk.tools, key: key)
                default: IconGrid(desk: desk, name: title)
                }
            }.frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding(16)
        .font(.system(.body, design: theme.design))
        .foregroundColor(theme.foreground.map { Color(rgb: $0) } ?? .white)
        .background {
            ZStack {
                shape.fill(.ultraThinMaterial).opacity(theme.glass)
                shape.fill(Color(rgb: theme.background ?? 0x222942))
                    .opacity(1 - theme.glass * (theme.background == nil ? 0.76 : 0.55))
            }
        }
        .overlay(shape.stroke(desk.editing && desktop ? Color.mint : Color.white.opacity(0.32), lineWidth: desk.editing && desktop ? 3 : 1))
        .clipShape(shape)
        .opacity(theme.opacity).preferredColorScheme(.dark)
    }
}
