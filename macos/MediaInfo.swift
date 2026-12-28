import SwiftUI
import AVFoundation
import ImageIO

struct MediaInfo: Equatable {
    var width = 0
    var height = 0
    var fps = 0.0
    var seconds = 0.0
    var bytes: Int64 = 0
    var codec = ""
    var area: Int { width * height }
    var summary: String {
        var items = [String]()
        if area > 0 { items.append("\(width) × \(height)") }
        if fps > 0 { items.append(String(format: "%.2f FPS", fps)) }
        if seconds > 0 { items.append(String(format: "%.1f 秒", seconds)) }
        if !codec.isEmpty { items.append(codec) }
        if bytes > 0 { items.append(ByteCountFormatter.string(fromByteCount: bytes, countStyle: .file)) }
        return items.joined(separator: "   ·   ")
    }

    static func read(_ wall: Wall) async -> MediaInfo {
        let url = wall.url
        var info = MediaInfo()
        info.bytes = Int64((try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0)
        info.codec = url.pathExtension.uppercased()
        if wall.video {
            let asset = AVURLAsset(url: url)
            if let duration = try? await asset.load(.duration), duration.seconds.isFinite { info.seconds = duration.seconds }
            if let track = try? await asset.loadTracks(withMediaType: .video).first {
                let transform = (try? await track.load(.preferredTransform)) ?? .identity
                if let size = try? await track.load(.naturalSize).applying(transform),
                   size.width.isFinite, size.height.isFinite, abs(size.width) < 1_000_000, abs(size.height) < 1_000_000 {
                    info.width = Int(abs(size.width).rounded())
                    info.height = Int(abs(size.height).rounded())
                }
                if let fps = try? await track.load(.nominalFrameRate) { info.fps = Double(fps) }
                if let format = try? await track.load(.formatDescriptions).first {
                    let code = CMFormatDescriptionGetMediaSubType(format)
                    let chars = [24,16,8,0].map { UInt8(truncatingIfNeeded: code >> $0) }
                    if let name = String(bytes: chars, encoding: .ascii) { info.codec = name.uppercased() }
                }
            }
        } else if let source = CGImageSourceCreateWithURL(url as CFURL, nil) {
            let props = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any]
            info.width = props?[kCGImagePropertyPixelWidth] as? Int ?? 0
            info.height = props?[kCGImagePropertyPixelHeight] as? Int ?? 0
            let count = CGImageSourceGetCount(source)
            if info.codec == "GIF" && count > 1 {
                for i in 0..<count {
                    let frame = CGImageSourceCopyPropertiesAtIndex(source, i, nil) as? [CFString: Any]
                    let gif = frame?[kCGImagePropertyGIFDictionary] as? [CFString: Any]
                    let seconds = (gif?[kCGImagePropertyGIFUnclampedDelayTime] ?? gif?[kCGImagePropertyGIFDelayTime]) as? Double ?? 0.1
                    info.seconds += seconds < 0.011 ? 0.1 : seconds
                }
                if info.seconds > 0 { info.fps = Double(count) / info.seconds }
            }
        }
        return info
    }
}

@MainActor
extension Desk {
    func loadInfo() {
        metadataTask?.cancel()
        let pending = walls.filter { mediaDetails[$0.id] == nil }
        metadataTask = Task { [weak self] in
            var updates = [String: MediaInfo]()
            for item in pending {
                guard !Task.isCancelled else { return }
                updates[item.id] = await MediaInfo.read(item)
                guard !Task.isCancelled else { return }
                if updates.count >= 16 {
                    self?.mediaDetails.merge(updates) { _, last in last }
                    updates.removeAll()
                }
            }
            if !Task.isCancelled && !updates.isEmpty { self?.mediaDetails.merge(updates) { _, last in last } }
        }
    }
    func queue(_ id: String) {
        if studio.playlist.items.contains(id) { studio.playlist.items.removeAll { $0 == id } }
        else { studio.playlist.items.append(id) }
    }
}

struct WallDetails: View {
    @ObservedObject var desk: Desk
    let wall: Wall
    @State private var tags = ""
    @State private var error = ""
    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(wall.title).font(.title2.bold())
            Text(wall.imported ? "本地导入" : "默认壁纸").foregroundStyle(.secondary)
            Text(desk.mediaDetails[wall.id]?.summary ?? "正在读取媒体信息…")
            Text(wall.path).lineLimit(2).truncationMode(.middle).textSelection(.enabled).foregroundStyle(.secondary)
            TextField("壁纸标签，用逗号分隔", text: $tags)
            if !error.isEmpty { Text(error).foregroundStyle(.orange) }
            HStack {
                Button("在访达中显示") { NSWorkspace.shared.activateFileViewerSelecting([wall.url]) }
                Button(desk.studio.playlist.items.contains(wall.id) ? "移出播放列表" : "加入播放列表") {
                    desk.queue(wall.id)
                }
                Spacer()
                Button("取消") { desk.detail = nil }.keyboardShortcut(.cancelAction)
                Button("保存") {
                    var seen = Set<String>()
                    let values = tags.components(separatedBy: CharacterSet(charactersIn: ",，、"))
                        .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
                        .filter { !$0.isEmpty && seen.insert($0).inserted }
                    guard values.count <= 12, values.allSatisfy({ $0.count <= 24 }) else {
                        error = "最多 12 个标签，每个不超过 24 个字符。"
                        return
                    }
                    desk.studio.tags[wall.id] = values.isEmpty ? nil : values
                    desk.detail = nil
                }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(24).frame(width: 550)
        .task(id: wall.id) {
            tags = (desk.studio.tags[wall.id] ?? []).joined(separator: "，")
            if desk.mediaDetails[wall.id] == nil {
                let info = await MediaInfo.read(wall)
                if !Task.isCancelled { desk.mediaDetails[wall.id] = info }
            }
        }
    }
}

struct WallThumbnail: View {
    let wall: Wall
    let hoverEnabled: Bool
    @State private var hovering = false
    @State private var preview = false
    var body: some View {
        ZStack {
            Picture(wall: wall, size: 512)
            if preview && hoverEnabled { PreviewPlayer(url: wall.url, paused: false, fps: 15).allowsHitTesting(false) }
        }
        .onHover { hovering = $0 && wall.video && hoverEnabled }
        .task(id: hovering) {
            preview = false
            guard hovering, hoverEnabled else { return }
            do {
                try await Task.sleep(nanoseconds: 450_000_000)
                preview = true
                try await Task.sleep(nanoseconds: 4_000_000_000)
                preview = false
            } catch { preview = false }
        }
    }
}
