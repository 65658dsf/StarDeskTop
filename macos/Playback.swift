import SwiftUI
import AVFoundation
import AppKit
import Darwin

final class PlayerView: NSView {
    private let player = AVQueuePlayer()
    private var looper: AVPlayerLooper?
    private let video = AVPlayerLayer()
    private var path = ""
    override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        video.videoGravity = .resizeAspectFill
        video.player = player
        layer?.addSublayer(video)
    }
    required init?(coder: NSCoder) { nil }
    override func layout() {
        super.layout()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        video.frame = bounds
        CATransaction.commit()
    }
    func load(_ url: URL, muted: Bool, paused: Bool) {
        if path != url.path {
            path = url.path
            looper?.disableLooping()
            player.removeAllItems()
            looper = AVPlayerLooper(player: player, templateItem: AVPlayerItem(url: url))
        }
        player.isMuted = muted
        if paused { player.pause() } else { player.play() }
    }
    deinit { player.pause() }
}

struct PreviewPlayer: NSViewRepresentable {
    let url: URL
    let paused: Bool
    func makeNSView(context: Context) -> PlayerView { PlayerView(frame: .zero) }
    func updateNSView(_ view: PlayerView, context: Context) {
        view.load(url, muted: true, paused: paused)
    }
}

final class CoverView: NSView {
    private let imageView = NSImageView()
    init(url: URL) {
        super.init(frame: .zero)
        wantsLayer = true
        layer?.masksToBounds = true
        imageView.image = NSImage(contentsOf: url)
        imageView.imageScaling = .scaleAxesIndependently
        imageView.animates = true
        addSubview(imageView)
    }
    required init?(coder: NSCoder) { nil }
    override func layout() {
        super.layout()
        guard let size = imageView.image?.size, size.width > 0, size.height > 0 else { return }
        let scale = max(bounds.width / size.width, bounds.height / size.height)
        let w = size.width * scale, h = size.height * scale
        imageView.frame = NSRect(x: (bounds.width - w)/2, y: (bounds.height - h)/2, width: w, height: h)
    }
    func setPaused(_ paused: Bool) { imageView.animates = !paused }
}

struct AnimatedCover: NSViewRepresentable {
    let url: URL
    let paused: Bool
    func makeNSView(context: Context) -> CoverView { CoverView(url: url) }
    func updateNSView(_ view: CoverView, context: Context) { view.setPaused(paused) }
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
    init(_ source: URL, muted: Bool) {
        self.source = source
        self.muted = muted
    }
    func applicationDidFinishLaunching(_ notification: Notification) {
        rebuild()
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
                    default: break
                    }
                    self.update()
                }
            }
            DispatchQueue.main.async { NSApp.terminate(nil) }
        }
    }
    func applicationDidChangeScreenParameters(_ notification: Notification) { rebuild() }
    func rebuild() {
        screens.forEach { $0.close() }
        screens = NSScreen.screens.map { screen in
            let w = NSWindow(contentRect: screen.frame, styleMask: .borderless, backing: .buffered, defer: false)
            w.isReleasedWhenClosed = false
            w.level = .init(rawValue: Int(CGWindowLevelForKey(.desktopWindow)) + 1)
            w.collectionBehavior = [.canJoinAllSpaces, .stationary, .ignoresCycle]
            w.ignoresMouseEvents = true
            w.hasShadow = false
            w.backgroundColor = .black
            if Library.videos.contains(source.pathExtension.lowercased()) {
                w.contentView = PlayerView(frame: w.contentLayoutRect)
            } else {
                w.contentView = CoverView(url: source)
            }
            w.setFrame(screen.frame, display: true)
            w.orderFrontRegardless()
            return w
        }
        update()
    }
    func update() {
        for (index, screen) in screens.enumerated() {
            (screen.contentView as? PlayerView)?.load(source, muted: muted || index > 0, paused: paused)
            (screen.contentView as? CoverView)?.setPaused(paused)
        }
    }
}

final class Engine {
    private var writer: FileHandle?
    private var process: Process?
    private var pid: Int32 = 0
    private var path = ""
    var running: Bool { writer != nil && pid > 1 && (process?.isRunning ?? (Darwin.kill(pid, 0) == 0)) }

    func play(_ wall: Wall, muted: Bool) throws {
        guard let exe = Bundle.main.executableURL, Library.fm.fileExists(atPath: wall.path) else { throw Library.Problem.unsupported }
        let child = Process(), pipe = Pipe()
        child.executableURL = exe
        child.arguments = ["--desktop", wall.path, muted ? "mute" : "sound"]
        child.standardInput = pipe
        try child.run()
        stop()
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
