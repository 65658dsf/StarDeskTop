import AppKit
import AVFoundation
import CoreImage
import Metal
import QuartzCore

// Each independent wallpaper has one clock and one decoded frame. The mirror
// and span modes feed that same frame to every output, including mixed-DPI
// screens and displays to the left or below the primary display.
@MainActor
final class FrameSurface: NSView {
    private let viewport: CGRect
    private let canvas: CGSize
    private var metal: CAMetalLayer?
    private static let device = MTLCreateSystemDefaultDevice()
    private static let queue = device?.makeCommandQueue()
    private static let context = device.map { CIContext(mtlDevice: $0, options: [.cacheIntermediates: false]) } ?? CIContext()
    private static let space = CGColorSpaceCreateDeviceRGB()

    init(screen: CGRect, canvas: CGRect) {
        self.canvas = canvas.size
        viewport = screen.offsetBy(dx: -canvas.minX, dy: -canvas.minY)
        super.init(frame: CGRect(origin: .zero, size: screen.size))
        wantsLayer = true
        if let device = Self.device, Self.queue != nil {
            let destination = CAMetalLayer()
            destination.device = device
            destination.pixelFormat = .bgra8Unorm
            destination.framebufferOnly = false
            destination.isOpaque = true
            destination.allowsNextDrawableTimeout = true
            metal = destination
            layer = destination
        }
    }
    required init?(coder: NSCoder) { nil }
    // SwiftUI may attach or size the preview after the first frame arrives.
    // Keep one shared image to repaint paused media after layout/DPI changes.
    private var lastFrame: CIImage?
    override func layout() {
        super.layout()
        if let frame = lastFrame { drawFrame(frame) }
    }
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if let frame = lastFrame { drawFrame(frame) }
    }
    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        if let frame = lastFrame { drawFrame(frame) }
    }
    func drawFrame(_ frame: CIImage) {
        lastFrame = frame
        guard window != nil else { return }
        let viewport = self.viewport.isEmpty ? bounds : self.viewport
        let canvas = self.canvas == .zero ? bounds.size : self.canvas
        let scale = window?.backingScaleFactor ?? 1
        let region = CGRect(origin: .zero, size: CGSize(width: (bounds.width * scale).rounded(), height: (bounds.height * scale).rounded()))
        guard region.width > 0, region.height > 0, viewport.width > 0, viewport.height > 0,
              frame.extent.width > 0, frame.extent.height > 0 else { return }
        let fill = max(canvas.width / frame.extent.width, canvas.height / frame.extent.height)
        let left = canvas.width * 0.5 - frame.extent.midX * fill - viewport.minX
        let bottom = canvas.height * 0.5 - frame.extent.midY * fill - viewport.minY
        let sx = region.width / viewport.width, sy = region.height / viewport.height
        let transform = CGAffineTransform(a: fill * sx, b: 0, c: 0, d: fill * sy, tx: left * sx, ty: bottom * sy)
        let cropped = frame.transformed(by: transform).cropped(to: region)
        if let layer = metal, let command = Self.queue?.makeCommandBuffer() {
            if layer.drawableSize != region.size { layer.drawableSize = region.size }
            guard let drawable = layer.nextDrawable() else { return }
            Self.context.render(cropped, to: drawable.texture, commandBuffer: command, bounds: region, colorSpace: Self.space)
            command.present(drawable)
            command.commit()
        } else {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            layer?.contents = Self.context.createCGImage(cropped, from: region)
            CATransaction.commit()
        }
    }
}

@MainActor
final class FrameStream {
    let url: URL
    var surfaces = [FrameSurface]() {
        didSet {
            if let lastFrame { for view in surfaces { view.drawFrame(lastFrame) } }
        }
    }
    private var lastFrame: CIImage?
    private var stopped = false
    private var player: AVPlayer?
    private var output: AVPlayerItemVideoOutput?
    private var transform: CGAffineTransform = .identity
    private var loop: NSObjectProtocol?
    private var timer: Timer?
    private var images: CGImageSource?
    private var delays = [Double]()
    private var index = 0
    private var due = 0.0
    private var remaining = 0.0
    private var paused = true
    private var rate = -1
    private var sourceRate = 60
    private var displayed = false

    init(_ url: URL) {
        self.url = url
        if Library.videos.contains(url.pathExtension.lowercased()) {
            let asset = AVURLAsset(url: url)
            let item = AVPlayerItem(asset: asset)
            let sink = AVPlayerItemVideoOutput(pixelBufferAttributes: [
                kCVPixelBufferPixelFormatTypeKey as String: Int(kCVPixelFormatType_32BGRA),
                kCVPixelBufferMetalCompatibilityKey as String: true
            ])
            item.add(sink)
            let video = AVPlayer(playerItem: item)
            video.isMuted = true
            video.actionAtItemEnd = .none
            player = video
            output = sink
            loop = NotificationCenter.default.addObserver(forName: .AVPlayerItemDidPlayToEndTime, object: item, queue: .main) { [weak self] _ in
                Task { @MainActor in
                    guard let self else { return }
                    self.player?.seek(to: .zero, toleranceBefore: .zero, toleranceAfter: .zero)
                    if !self.paused { self.player?.play() }
                }
            }
            Task { [weak self] in
                guard let track = try? await asset.loadTracks(withMediaType: .video).first else { return }
                let t = try? await track.load(.preferredTransform)
                let fps = try? await track.load(.nominalFrameRate)
                guard let self else { return }
                guard !self.stopped else { return }
                self.transform = t ?? .identity
                if let fps, fps.isFinite, fps > 0, fps <= 240 { self.sourceRate = Int(ceil(fps)) }
                self.schedule()
            }
        } else if let source = CGImageSourceCreateWithURL(url as CFURL, nil) {
            images = source
            let count = url.pathExtension.lowercased() == "gif" ? CGImageSourceGetCount(source) : min(CGImageSourceGetCount(source), 1)
            for i in 0..<count {
                let props = CGImageSourceCopyPropertiesAtIndex(source, i, nil) as? [CFString: Any]
                let gif = props?[kCGImagePropertyGIFDictionary] as? [CFString: Any]
                let seconds = (gif?[kCGImagePropertyGIFUnclampedDelayTime] ?? gif?[kCGImagePropertyGIFDelayTime]) as? Double ?? 0.1
                delays.append(seconds < 0.011 ? 0.1 : seconds)
            }
        }
    }
    func start(muted: Bool, pause: Bool, fps: Int) {
        player?.isMuted = muted
        guard pause != paused || fps != rate else { return }
        if pause != paused {
            let now = CACurrentMediaTime()
            if pause { remaining = max(0, due - now) }
            else { due = now + remaining }
        }
        paused = pause
        rate = fps
        if paused { player?.pause() } else { player?.play() }
        schedule()
    }
    func stop() {
        stopped = true
        lastFrame = nil
        timer?.invalidate()
        timer = nil
        player?.pause()
    }
    private func schedule() {
        timer?.invalidate()
        timer = nil
        tick()
        if paused && displayed || (player == nil && delays.count <= 1) { return }
        let fps = max(1, min(rate > 0 ? rate : sourceRate, sourceRate))
        let clock = Timer(timeInterval: 1 / Double(fps), repeats: true) { [weak self] timer in
            Task { @MainActor in
                guard let self else { timer.invalidate(); return }
                self.tick()
            }
        }
        timer = clock
        RunLoop.main.add(clock, forMode: .common)
    }
    private func tick() {
        guard !stopped, !surfaces.isEmpty else { return }
        if player?.currentItem?.status == .failed { timer?.invalidate(); return }
        if paused && displayed { timer?.invalidate(); return }
        let now = CACurrentMediaTime()
        let image: CIImage
        if let output {
            let time = output.itemTime(forHostTime: now)
            guard time.isValid, output.hasNewPixelBuffer(forItemTime: time),
                  let buffer = output.copyPixelBuffer(forItemTime: time, itemTimeForDisplay: nil) else { return }
            image = CIImage(cvPixelBuffer: buffer).transformed(by: transform)
        } else if let images, !delays.isEmpty {
            if displayed {
                guard delays.count > 1, now >= due else { return }
                repeat {
                    index = (index + 1) % delays.count
                    due += delays[index]
                    if now - due > 2 { due = now + delays[index] }
                } while due <= now
            } else {
                due = now + delays[index]
                if paused { remaining = delays[index] }
            }
            guard let cg = CGImageSourceCreateImageAtIndex(images, index, nil) else { return }
            let props = CGImageSourceCopyPropertiesAtIndex(images, index, nil) as? [CFString: Any]
            image = CIImage(cgImage: cg).oriented(forExifOrientation: (props?[kCGImagePropertyOrientation] as? NSNumber)?.int32Value ?? 1)
        } else { return }
        displayed = true
        lastFrame = image
        for surface in surfaces { surface.drawFrame(image) }
    }
    deinit {
        timer?.invalidate()
        if let loop { NotificationCenter.default.removeObserver(loop) }
    }
}
