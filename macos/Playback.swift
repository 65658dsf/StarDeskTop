import SwiftUI
import AVFoundation
import AppKit
import Darwin

struct PreviewPlayer: NSViewRepresentable {
    let url: URL
    let paused: Bool
    let fps: Int
    @MainActor final class Coordinator {
        var stream: FrameStream?
    }
    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeNSView(context: Context) -> FrameSurface { FrameSurface(screen: .zero, canvas: .zero) }
    func updateNSView(_ view: FrameSurface, context: Context) {
        if context.coordinator.stream?.url != url {
            context.coordinator.stream?.stop()
            let stream = FrameStream(url)
            stream.surfaces = [view]
            context.coordinator.stream = stream
        }
        context.coordinator.stream?.start(muted: true, pause: paused, fps: fps)
    }
    static func dismantleNSView(_ view: FrameSurface, coordinator: Coordinator) {
        coordinator.stream?.stop()
        coordinator.stream = nil
    }
}

enum ExitBehavior: String, CaseIterable {
    case ask, stop, keep
    var title: String {
        switch self {
        case .ask: return "每次询问"
        case .stop: return "结束"
        case .keep: return "保留"
        }
    }
}

// The pipe belongs to this user and can only be opened once. Block only
// the command reader while waiting for a new manager, never AppKit playback.
private struct PlaybackSession: Codable {
    static let key = "retainedPlayback"
    let id: UUID
    let pid: Int32
    let path: String
    let paused: Bool

    static func fifo(_ id: UUID) -> String {
        FileManager.default.temporaryDirectory.appendingPathComponent("StarDesk-" + id.uuidString).path
    }
    static func waitForManager(_ id: UUID) -> Bool {
        let path = fifo(id)
        let fd = Darwin.open(path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else { return false }
        defer { Darwin.close(fd) }
        guard dup2(fd, STDIN_FILENO) >= 0 else { return false }
        clearerr(stdin)
        return true
    }
}

@MainActor
final class Desktop: NSObject, NSApplicationDelegate {
    let source: URL
    var muted: Bool
    var paused = false
    var screens: [NSWindow] = []
    private var feeds = [FrameStream]()
    private var plan = EnginePlan()
    private let energy = EnergySensor()
    private var poll: Timer?
    init(_ source: URL, muted: Bool) {
        self.source = source
        self.muted = muted
    }
    func applicationDidFinishLaunching(_ notification: Notification) {
        if let raw = ProcessInfo.processInfo.environment["STARDESK_PLAN"] { configure(raw, initial: true) }
        rebuild()
        poll = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.update() }
        }
        DispatchQueue.global(qos: .utility).async {
            while let instruction = readLine() {
                if instruction.hasPrefix("keep ") {
                    guard let id = UUID(uuidString: String(instruction.dropFirst(5))),
                          PlaybackSession.waitForManager(id) else { break }
                    continue
                }
                DispatchQueue.main.async {
                    switch instruction {
                    case "mute": self.muted = true
                    case "sound": self.muted = false
                    case "pause": self.paused = true
                    case "play": self.paused = false
                    default:
                        if instruction.hasPrefix("plan ") { self.configure(String(instruction.dropFirst(5))) }

                    }
                    self.update()
                }
            }
            DispatchQueue.main.async { NSApp.terminate(nil) }
        }
    }
    func applicationDidChangeScreenParameters(_ notification: Notification) { rebuild() }
    private func configure(_ message: String, initial: Bool = false) {
        guard let bytes = Data(base64Encoded: message),
              let next = try? JSONDecoder().decode(EnginePlan.self, from: bytes) else { return }
        let changed = next.mode != plan.mode || next.paths != plan.paths
        plan = next
        if changed && !initial { rebuild() }
    }
    func rebuild() {
        let previous = feeds
        previous.forEach { $0.surfaces.removeAll() }
        feeds.removeAll()
        screens.forEach { $0.close() }
        screens.removeAll()
        let displays = NSScreen.screens
        let canvas = displays.reduce(CGRect.null) { $0.union($1.frame) }
        for (i, screen) in displays.enumerated() {
            if i > 0 && plan.mode == .primary { continue }
            var url = source
            if plan.mode == .separate {
                if let path = plan.paths[Monitor.identifier(screen)], Library.fm.fileExists(atPath: path) {
                    url = URL(fileURLWithPath: path)
                } else if i > 0 { continue }
            }
            let window = NSWindow(contentRect: screen.frame, styleMask: .borderless, backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.level = .init(rawValue: Int(CGWindowLevelForKey(.desktopWindow)) + 1)
            window.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]
            window.ignoresMouseEvents = true
            window.hasShadow = false
            window.backgroundColor = .black
            let surface = FrameSurface(screen: screen.frame, canvas: plan.mode == .span ? canvas : screen.frame)
            window.contentView = surface
            window.setFrame(screen.frame, display: true)
            window.orderFrontRegardless()
            screens.append(window)
            if let feed = feeds.first(where: { $0.url == url }) {
                feed.surfaces.append(surface)
            } else {
                let feed = previous.first { $0.url == url } ?? FrameStream(url)
                feed.surfaces = [surface]
                feeds.append(feed)
            }
        }
        for feed in previous where feed.surfaces.isEmpty { feed.stop() }
        update()
    }
    func update() {
        let status = energy.sample(plan.policy)
        let fps = plan.policy.rate(preview: false, onBattery: status.battery)
        for (index, feed) in feeds.enumerated() {
            feed.start(muted: muted || index > 0, pause: paused || status.reason != nil, fps: fps)
        }
    }
}

final class Engine {
    var plan = EnginePlan() {
        didSet { if oldValue != plan { send("plan " + message) } }
    }
    private var message: String { (try? JSONEncoder().encode(plan).base64EncodedString()) ?? "" }
    private var writer: FileHandle?
    private var process: Process?
    private var pid: Int32 = 0
    private var path = ""
    var running: Bool { writer != nil && pid > 1 && (process?.isRunning ?? (Darwin.kill(pid, 0) == 0)) }

    func play(_ wall: Wall, muted: Bool, plan next: EnginePlan) throws {
        guard let exe = Bundle.main.executableURL, Library.fm.isReadableFile(atPath: wall.path) else { throw Library.Problem.unsupported }
        if running && path == wall.path {
            plan = next
            send(muted ? "mute" : "sound")
            send("play")
            return
        }
        let child = Process(), pipe = Pipe()
        child.executableURL = exe
        child.arguments = ["--desktop", wall.path, muted ? "mute" : "sound"]
        var environment = ProcessInfo.processInfo.environment
        environment["STARDESK_PLAN"] = try JSONEncoder().encode(next).base64EncodedString()
        child.environment = environment
        child.standardInput = pipe
        try child.run()
        stop()
        plan = next
        writer = pipe.fileHandleForWriting
        pid = child.processIdentifier
        process = child
        path = wall.path
    }
    func send(_ instruction: String) {
        if running { try? writer?.write(contentsOf: Data((instruction + "\n").utf8)) }
    }
    func keep(paused: Bool) throws {
        guard running, let writer else { return }
        let session = PlaybackSession(id: UUID(), pid: pid, path: path, paused: paused)
        let data = try JSONEncoder().encode(session)
        let fifo = PlaybackSession.fifo(session.id)
        guard mkfifo(fifo, 0o600) == 0 else { throw CocoaError(.fileWriteUnknown) }
        do {
            try writer.write(contentsOf: Data(("keep " + session.id.uuidString + "\n").utf8))
        } catch {
            unlink(fifo)
            throw error
        }
        UserDefaults.standard.set(data, forKey: PlaybackSession.key)
        stop()
    }
    // Return the existing pause state only when the same wallpaper is still selected.
    func resume(_ wall: Wall?, muted: Bool) throws -> Bool? {
        let prefs = UserDefaults.standard
        guard let data = prefs.data(forKey: PlaybackSession.key),
              let session = try? JSONDecoder().decode(PlaybackSession.self, from: data) else { return nil }
        let fifo = PlaybackSession.fifo(session.id)
        guard session.pid > 1, Darwin.kill(session.pid, 0) == 0 else {
            prefs.removeObject(forKey: PlaybackSession.key)
            unlink(fifo)
            return nil
        }
        let fd = Darwin.open(fifo, O_WRONLY | O_NONBLOCK | O_NOFOLLOW | O_CLOEXEC)
        guard fd >= 0 else { throw CocoaError(.fileWriteUnknown) }
        let handle = FileHandle(fileDescriptor: fd, closeOnDealloc: true)
        var info = stat()
        guard fstat(fd, &info) == 0, (info.st_mode & mode_t(S_IFMT)) == mode_t(S_IFIFO), info.st_uid == getuid() else {
            throw CocoaError(.fileWriteNoPermission)
        }
        unlink(fifo)
        prefs.removeObject(forKey: PlaybackSession.key)
        guard session.path == wall?.path else {
            try handle.close()
            return nil
        }
        writer = handle
        pid = session.pid
        path = session.path
        send("plan " + message)
        send(muted ? "mute" : "sound")
        return session.paused
    }
    func stop() {
        try? writer?.close()
        writer = nil
        process = nil
        pid = 0
    }
    deinit { stop() }
}
