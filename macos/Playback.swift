import SwiftUI
import AVFoundation
import AppKit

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

// The desktop process lives exactly as long as the manager's pipe. Even a
// manager crash closes stdin and removes the overlays without touching Finder.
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
    private var pipe: Pipe?
    private var process: Process?
    func play(_ wall: Wall, muted: Bool) throws {
        guard let exe = Bundle.main.executableURL, Library.fm.fileExists(atPath: wall.path) else { throw Library.Problem.unsupported }
        let child = Process(), pipe = Pipe()
        child.executableURL = exe
        child.arguments = ["--desktop", wall.path, muted ? "mute" : "sound"]
        child.standardInput = pipe
        try child.run()
        stop()
        self.pipe = pipe
        process = child
    }
    func send(_ instruction: String) {
        if process?.isRunning == true {
            try? pipe?.fileHandleForWriting.write(contentsOf: Data((instruction + "\n").utf8))
        }
    }
    func stop() {
        try? pipe?.fileHandleForWriting.close()
        pipe = nil
        process = nil
    }
    deinit { stop() }
}
