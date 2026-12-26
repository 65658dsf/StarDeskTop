import SwiftUI
import AppKit

private final class CardPanel: NSPanel {
    override var canBecomeKey: Bool { true }
}

@MainActor
final class Panels {
    private var windows = [String:NSPanel]()
    func close(_ key: String) {
        guard let panel = windows.removeValue(forKey: key) else { return }
        panel.saveFrame(usingName: "StarDesk-" + key)
        panel.setFrameAutosaveName("")
        panel.close()
    }
    func show(_ key: String, desk: Desk) {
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
        window.minSize = NSSize(width: 236, height: 138)
        window.setFrameAutosaveName("StarDesk-" + key)
        window.orderFrontRegardless()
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
    static func memory() -> Double {
        var vm = vm_statistics64()
        var count = mach_msg_type_number_t(MemoryLayout<vm_statistics64>.size / MemoryLayout<integer_t>.size)
        let code = withUnsafeMutablePointer(to: &vm) { p in
            p.withMemoryRebound(to: integer_t.self, capacity: Int(count)) {
                host_statistics64(mach_host_self(), HOST_VM_INFO64, $0, &count)
            }
        }
        guard code == KERN_SUCCESS else { return 0 }
        let pages = Double(vm.active_count) + Double(vm.wire_count) + Double(vm.compressor_page_count)
        return min(1, pages * Double(vm_kernel_page_size) / Double(ProcessInfo.processInfo.physicalMemory))
    }
    var body: some View {
        TimelineView(.periodic(from: .now, by: 4)) { _ in
            ScrollView {
                VStack(spacing: 14) {
                    line("内存", Self.memory())
                    ForEach(Library.fm.mountedVolumeURLs(includingResourceValuesForKeys: [.volumeNameKey], options: .skipHiddenVolumes) ?? [], id: \.path) { url in
                        if let info = try? url.resourceValues(forKeys: [.volumeTotalCapacityKey,.volumeAvailableCapacityKey,.volumeNameKey]),
                           let total = info.volumeTotalCapacity, total > 0, let free = info.volumeAvailableCapacity {
                            line(info.volumeName ?? url.lastPathComponent, 1 - Double(free)/Double(total))
                        }
                    }
                }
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
    @AppStorage("note") private var note = ""
    @State private var day = Date()
    static let types = ["时钟", "日历", "便签", "系统状态"]
    static let icons = ["时钟":"clock", "日历":"calendar", "便签":"note.text", "系统状态":"waveform.path.ecg"]
    var title: String { key.hasPrefix("group:") ? String(key.dropFirst(6)) : key }
    var body: some View {
        VStack(spacing: 10) {
            HStack {
                Label(title, systemImage: Self.icons[key] ?? "folder").font(.headline)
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
                            Text(now.date, style: .time).font(.system(size: 38, weight: .semibold, design: .rounded)).monospacedDigit()
                            Text(now.date.formatted(.dateTime.month().day().weekday(.wide))).foregroundStyle(.secondary)
                        }
                    }
                case "日历":
                    ScrollView { DatePicker("日期", selection: $day, displayedComponents: .date).labelsHidden().datePickerStyle(.graphical) }
                case "便签":
                    TextEditor(text: $note).scrollContentBackground(.hidden).padding(6)
                        .background(.black.opacity(0.1), in: RoundedRectangle(cornerRadius: 9))
                case "系统状态": StatusCard()
                default: IconGrid(desk: desk, name: title)
                }
            }.frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .padding(16).glass().preferredColorScheme(.dark)
    }
}
