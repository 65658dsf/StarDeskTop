import SwiftUI
import AppKit
import IOKit

private func gpuUtilization() -> Double? {
    var devices: io_iterator_t = 0
    guard IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("IOAccelerator"), &devices) == KERN_SUCCESS else { return nil }
    defer { IOObjectRelease(devices) }
    var busiest: Double?
    while true {
        let item = IOIteratorNext(devices)
        guard item != 0 else { break }
        defer { IOObjectRelease(item) }
        guard let data = IORegistryEntryCreateCFProperty(item, "PerformanceStatistics" as CFString,
                  kCFAllocatorDefault, 0)?.takeRetainedValue() as? [String: Any] else { continue }
        for key in ["Device Utilization %", "GPU Activity(%)", "Renderer Utilization %"] {
            if let n = data[key] as? NSNumber {
                busiest = min(100, max(busiest ?? 0, n.doubleValue))
                break
            }
        }
    }
    return busiest
}

@MainActor
final class DesktopTools: ObservableObject {
    @Published var countdown = FocusTimer()
    @Published var focus = FocusTimer()
    @Published var gpu: Double?
    @Published var system: SystemSample?
    private(set) var previousSystem: SystemSample?
    @Published var weather: WeatherReading?
    @Published var weatherError = ""
    private var city = ""
    private var location: WeatherReading.Place?
    private var nextUpdate = Date.distantPast
    private var lookup: Task<Void, Never>?
    private var nextSample = Date.distantPast
    private var sampling = false

    func refreshWeather() {
        nextUpdate = .distantPast
        lookup?.cancel()
        lookup = nil
        weatherError = ""
    }
    func update(enabled: Set<String>, city: String) {
        let now = ProcessInfo.processInfo.systemUptime
        if countdown.running && countdown.finish(at: now, pomodoro: false) { signal() }
        if focus.running && focus.finish(at: now, pomodoro: true) { signal() }
        let measureGPU = enabled.contains("GPU 监控")
        let measureSystem = enabled.contains("系统状态")
        if (measureGPU || measureSystem) && !sampling && Date() >= nextSample {
            nextSample = Date().addingTimeInterval(2)
            sampling = true
            Task {
                let (value, sample) = await Task.detached(priority: .utility) {
                    (measureGPU ? gpuUtilization() : nil, measureSystem ? SystemSample.read() : nil)
                }.value
                if gpu != value { gpu = value }
                previousSystem = system
                system = sample
                sampling = false
            }
        } else if !measureSystem && system != nil {
            system = nil
            previousSystem = nil
        }
        if self.city != city {
            self.city = city
            location = nil
            weather = nil
            refreshWeather()
        }
        guard enabled.contains("天气"), !city.isEmpty else {
            if lookup != nil { refreshWeather() }
            return
        }
        guard lookup == nil && Date() >= nextUpdate else { return }
        let cached = location
        lookup = Task { [weak self] in
            do {
                let (place, report) = try await WeatherReading.fetch(city, cached: cached)
                guard !Task.isCancelled, let self, self.city == city else { return }
                self.location = place
                self.weather = report
                self.weatherError = ""
                self.nextUpdate = Date().addingTimeInterval(1800)
            } catch {
                guard !Task.isCancelled, let self else { return }
                self.weatherError = self.weather == nil ? "查询失败，请检查网络或城市名" : "更新失败，显示上次结果"
                self.nextUpdate = Date().addingTimeInterval(300)
            }
            self?.lookup = nil
        }
    }
    private func signal() {
        NSSound.beep()
        NSApp.requestUserAttention(.informationalRequest)
    }
    func media(_ key: Int) -> Bool {
        guard CGPreflightPostEventAccess() else { return false }
        for state in [0xA, 0xB] {
            guard let event = NSEvent.otherEvent(with: .systemDefined, location: .zero,
                modifierFlags: NSEvent.ModifierFlags(rawValue: UInt(state << 8)), timestamp: 0,
                windowNumber: 0, context: nil, subtype: 8, data1: (key << 16) | (state << 8), data2: -1)?.cgEvent else { return false }
            event.post(tap: .cghidEventTap)
        }
        return true
    }
}

struct ToolCard: View {
    @ObservedObject var desk: Desk
    @ObservedObject var tools: DesktopTools
    let key: String
    @State private var task = ""
    @State private var editing: UUID?
    @State private var needsAccess = false
    var body: some View {
        switch key {
        case "天气": weather
        case "待办事项": todos
        case "倒计时": timer(clock: $tools.countdown, focus: false)
        case "番茄钟": timer(clock: $tools.focus, focus: true)
        case "媒体控制":
            VStack(spacing: 14) {
                HStack(spacing: 14) {
                    media("上一首", "backward.fill", 18)
                    media("播放或暂停", "playpause.fill", 16)
                    media("下一首", "forward.fill", 17)
                }.font(.title2)
                if needsAccess {
                    Text("请在系统设置的「隐私与安全性 → 辅助功能」允许控制。").font(.caption)
                    Button("打开系统设置") {
                        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility") {
                            NSWorkspace.shared.open(url)
                        }
                    }
                } else { Text("控制系统播放器").font(.caption).foregroundStyle(.secondary) }
            }
        default:
            VStack(alignment: .leading, spacing: 12) {
                if let value = tools.gpu {
                    Text(String(format: "%.0f%%", value)).font(.largeTitle.bold()).monospacedDigit()
                    ProgressView(value: value, total: 100).tint(.mint)
                    Text("GPU 利用率").font(.caption)
                } else {
                    Text(desk.visible.contains(key) ? "等待数据，部分显卡不提供利用率" : "放到桌面后开始监测")
                        .foregroundStyle(.secondary)
                }
            }
        }
    }
    private func media(_ title: String, _ symbol: String, _ command: Int) -> some View {
        Button { needsAccess = !tools.media(command) } label: { Image(systemName: symbol).frame(width: 38, height: 30) }
            .buttonStyle(.borderless).help(title)
    }
    private var weather: some View {
        VStack(alignment: .leading, spacing: 7) {
            if let info = tools.weather {
                HStack {
                    Text(info.name).font(.headline)
                    Spacer()
                    Text(info.temp).font(.title.bold())
                }
                Text(info.text)
            } else if tools.weatherError.isEmpty {
                Text(desk.studio.city.isEmpty ? "设置城市，查看当地天气" :
                     desk.visible.contains(key) ? "正在查询天气…" : "放到桌面后更新天气")
            }
            if !tools.weatherError.isEmpty { Text(tools.weatherError).font(.caption) }
            HStack {
                Button("设置城市") { desk.tab = 5; desk.page = .studio; desk.showManager?() }
                Button { tools.refreshWeather(); desk.refreshTools() } label: { Image(systemName: "arrow.clockwise") }
            }
            Link("Open-Meteo · GeoNames", destination: URL(string: "https://open-meteo.com/")!)
                .font(.caption2).foregroundColor(.secondary)
        }.frame(maxWidth: .infinity, alignment: .leading)
    }
    private var todos: some View {
        VStack {
            ScrollView {
                VStack(alignment: .leading) {
                    ForEach(desk.studio.tasks) { item in
                        HStack {
                            Button {
                                if let index = desk.studio.tasks.firstIndex(where: { $0.id == item.id }) {
                                    desk.studio.tasks[index].done.toggle()
                                }
                            } label: { Image(systemName: item.done ? "checkmark.circle.fill" : "circle") }
                            Button { editing = item.id; task = item.text } label: {
                                Text(item.text).strikethrough(item.done).lineLimit(2).frame(maxWidth: .infinity, alignment: .leading)
                            }
                            Button {
                                if editing == item.id { editing = nil; task = "" }
                                desk.studio.tasks.removeAll { $0.id == item.id }
                            } label: { Image(systemName: "xmark") }
                        }.buttonStyle(.plain)
                    }
                }
            }
            HStack {
                TextField(editing == nil ? "添加待办" : "修改待办", text: $task).onSubmit(saveTask)
                if editing != nil { Button("取消") { editing = nil; task = "" } }
                Button(editing == nil ? "添加" : "保存", action: saveTask)
                    .disabled(task.isEmpty || task.count > 100 || (desk.studio.tasks.count >= 512 && editing == nil))
            }
        }
    }
    private func saveTask() {
        let text = task.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, text.count <= 100 else { return }
        if let editing, let i = desk.studio.tasks.firstIndex(where: { $0.id == editing }) {
            desk.studio.tasks[i].text = text
        } else if desk.studio.tasks.count < 512 { desk.studio.tasks.insert(Todo(text: text), at: 0) }
        editing = nil
        task = ""
    }
    private func timer(clock: Binding<FocusTimer>, focus: Bool) -> some View {
        let rest = clock.wrappedValue.rest
        let minutes = focus ? (rest ? desk.studio.rest : desk.studio.focus) : desk.studio.countdown
        return VStack(spacing: 8) {
            Button {
                desk.page = .studio
                desk.tab = 5
                desk.showManager?()
            } label: {
                let phase = focus ? (rest ? "休息" : "专注") : (clock.wrappedValue.completed ? "时间到" : "倒计时")
                Text("\(phase) · \(minutes) 分钟").font(.caption)
            }.buttonStyle(.plain)
            TimelineView(.periodic(from: .now, by: 1)) { _ in
                Text(clock.wrappedValue.text(at: ProcessInfo.processInfo.systemUptime, minutes: minutes))
                    .font(.system(size: 34, weight: .bold, design: (desk.studio.styles[key] ?? CardTheme()).design)).monospacedDigit()
            }
            HStack {
                Button(clock.wrappedValue.running ? "暂停" : "开始") {
                    clock.wrappedValue.toggle(at: ProcessInfo.processInfo.systemUptime, minutes: minutes)
                }.buttonStyle(.borderedProminent)
                Button("重置") { clock.wrappedValue = FocusTimer() }
                if focus {
                    Button("切换") {
                        var next = FocusTimer()
                        next.rest = !rest
                        clock.wrappedValue = next
                    }
                }
            }
        }
    }
}
