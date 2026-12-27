import AppKit
import AVFoundation
import UniformTypeIdentifiers

func owned(_ value: UnsafeMutablePointer<CChar>?) -> String? {
    guard let value else { return nil }
    defer { sd_release(value) }
    return String(cString: value)
}

struct Wall: Codable, Identifiable {
    let id, title, path: String
    let preview: String?
    var url: URL { URL(fileURLWithPath: path) }
    var video: Bool { Library.videos.contains(url.pathExtension.lowercased()) }
    var imported: Bool { id.hasPrefix("import-") }
    var dynamic: Bool { video || url.pathExtension.lowercased() == "gif" }
}

struct MediaCatalog: Decodable {
    struct Asset: Decodable {
        let path, sha256: String
        let size: Int
    }
    let files: [Asset]
    let folder, revision: String

    static func read() throws -> MediaCatalog {
        guard let raw = owned(sd_default_media()) else { throw CocoaError(.fileReadCorruptFile) }
        return try JSONDecoder().decode(MediaCatalog.self, from: Data(raw.utf8))
    }

    static func firstUse(_ folder: URL) -> Bool {
        let marker = folder.appendingPathComponent(".defaults-initialized")
        do {
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try Data().write(to: marker, options: .withoutOverwriting)
            return !FileManager.default.fileExists(atPath: folder.appendingPathComponent("Default").path)
        } catch { return false }
    }
}

enum Library {
    static let fm = FileManager.default
    static let videos = ["mp4","mov","m4v"]
    static let formats = videos + ["png","jpeg","jpg","gif","heic","webp","tif","tiff","bmp"]
    static let types = (formats + ["mpkg","json"]).compactMap { UTType(filenameExtension: $0) }
    static let adjacent = Bundle.main.bundleURL.deletingLastPathComponent().appendingPathComponent("Wallpapers")
    static let local = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0].appendingPathComponent("StarDesk/Wallpapers")
    static var root: URL { UserDefaults.standard.url(forKey: "wallpaperFolder") ?? adjacent }
    static var writable: URL {
        let check = fm.fileExists(atPath: root.path) ? root : root.deletingLastPathComponent()
        return fm.isWritableFile(atPath: check.path) && !check.path.contains("/AppTranslocation/") ? root : local
    }
    static func defaults(_ folder: URL) -> [Wall] {
        guard let json = owned(sd_defaults(folder.appendingPathComponent("Default").path)) else { return [] }
        return (try? JSONDecoder().decode([Wall].self, from: Data(json.utf8))) ?? []
    }
    static func read() -> [Wall] {
        var items: [Wall] = []
        var seen = Set<String>()
        for folder in [root, local] {
            let imports = folder.appendingPathComponent("Imports")
            let dirs = (try? fm.contentsOfDirectory(at: imports, includingPropertiesForKeys: nil, options: .skipsHiddenFiles)) ?? []
            for dir in dirs where UUID(uuidString: dir.lastPathComponent) != nil {
                guard let data = try? Data(contentsOf: dir.appendingPathComponent("media.json")),
                      let info = try? JSONDecoder().decode(Record.self, from: data),
                      formats.contains(info.ext) else { continue }
                let path = dir.appendingPathComponent("video." + info.ext).path
                let id = "import-" + dir.lastPathComponent
                if fm.fileExists(atPath: path), seen.insert(id).inserted {
                    items.append(Wall(id: id, title: info.title, path: path, preview: nil))
                }
            }
        }
        items.sort { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
        let primary = defaults(root)
        let fallback = writable != root ? defaults(writable).filter { item in !primary.contains { $0.id == item.id } } : []
        return items + primary + fallback
    }

    struct Record: Codable { let title, ext: String }
    enum Problem: Error { case unsupported }
    static func copyMedia(_ input: URL, to folder: URL) async throws -> String {
        var source = input
        var title = input.deletingPathExtension().lastPathComponent
        if input.lastPathComponent.lowercased() == "project.json" {
            let base = input.deletingLastPathComponent().resolvingSymlinksInPath()
            guard let info = try JSONSerialization.jsonObject(with: Data(contentsOf: input)) as? [String:Any],
                  let relative = info["file"] as? String else { throw Problem.unsupported }
            source = base.appendingPathComponent(relative).standardizedFileURL.resolvingSymlinksInPath()
            guard source.path.hasPrefix(base.path + "/") else { throw Problem.unsupported }
            title = info["title"] as? String ?? source.deletingPathExtension().lastPathComponent
        }
        let dir = folder.appendingPathComponent("Imports").appendingPathComponent(UUID().uuidString)
        try fm.createDirectory(at: dir, withIntermediateDirectories: true)
        do {
            var ext = source.pathExtension.lowercased()
            if ext == "mpkg" {
                guard let name = owned(sd_extract(source.path, dir.path)) else { throw Problem.unsupported }
                ext = (name as NSString).pathExtension
            } else {
                guard formats.contains(ext), (try source.resourceValues(forKeys: [.isRegularFileKey])).isRegularFile == true else {
                    throw Problem.unsupported
                }
                try fm.copyItem(at: source.resolvingSymlinksInPath(), to: dir.appendingPathComponent("video." + ext))
            }
            let url = dir.appendingPathComponent("video." + ext)
            if videos.contains(ext) {
                guard try await AVURLAsset(url: url).load(.isPlayable) else { throw Problem.unsupported }
            } else if CGImageSourceCreateWithURL(url as CFURL, nil) == nil { throw Problem.unsupported }
            try JSONEncoder().encode(Record(title: title, ext: ext)).write(to: dir.appendingPathComponent("media.json"), options: .atomic)
            return "import-" + dir.lastPathComponent
        } catch {
            // This UUID directory was just created for this import.
            try? fm.removeItem(at: dir)
            throw error
        }
    }

    static let cache: NSCache<NSString, CGImage> = {
        let cache = NSCache<NSString, CGImage>()
        cache.totalCostLimit = 32 * 1024 * 1024
        return cache
    }()
    static func image(_ item: Wall, maxPixels: Int) async -> CGImage? {
        let key = "\(item.path)-\(maxPixels)" as NSString
        if let hit = cache.object(forKey: key) { return hit }
        let cg: CGImage?
        if item.video && item.preview == nil {
            let generator = AVAssetImageGenerator(asset: AVURLAsset(url: item.url))
            generator.appliesPreferredTrackTransform = true
            generator.maximumSize = CGSize(width: maxPixels, height: maxPixels)
            cg = try? await generator.image(at: .zero).image
        } else {
            let path = item.preview ?? item.path
            guard let data = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, nil) else { return nil }
            let options: [CFString: Any] = [
                kCGImageSourceCreateThumbnailFromImageAlways: true,
                kCGImageSourceThumbnailMaxPixelSize: maxPixels,
                kCGImageSourceCreateThumbnailWithTransform: true,
                kCGImageSourceShouldCacheImmediately: true
            ]
            cg = CGImageSourceCreateThumbnailAtIndex(data, 0, options as CFDictionary)
        }
        guard let cg else { return nil }
        cache.setObject(cg, forKey: key, cost: cg.bytesPerRow * cg.height)
        return cg
    }

    static func selfTest() async throws {
        let listing = #"{"code":200,"data":{"content":[{"name":"v1.9.0","is_dir":true},{"name":"v1.10.0","is_dir":true}]}}"#
        precondition(owned(sd_latest_directory(listing)) == "1.10.0")
        precondition(owned(sd_latest_directory("{}")) == nil)
        let catalog = try MediaCatalog.read()
        precondition(catalog.files.count == 7)
        let walls = defaults(adjacent)
        if walls.isEmpty && !fm.fileExists(atPath: adjacent.appendingPathComponent("Default").path) {
            print("Checked lightweight package and media inventory")
            return
        }
        precondition(walls.count == 6 && walls.filter(\.video).count == 1)
        for wall in walls {
            let bitmap = await image(wall, maxPixels: 320)
            precondition(bitmap != nil)
            if wall.video {
                let playable = try await AVURLAsset(url: wall.url).load(.isPlayable)
                precondition(playable)
                let thumb = try await AVAssetImageGenerator(asset: AVURLAsset(url: wall.url)).image(at: .zero)
                precondition(thumb.image.width >= 3840)
            }
        }
        precondition(owned(sd_category("/Applications/Xcode.app")) == "开发工具")
        precondition(owned(sd_category("report.xlsx")) == "办公学习")
        let folder = fm.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        defer { try? fm.removeItem(at: folder) }
        let still = walls.first { !$0.video }!
        let id = try await copyMedia(still.url, to: folder)
        precondition(id.hasPrefix("import-") && defaults(folder).isEmpty)
        precondition(!fm.fileExists(atPath: folder.appendingPathComponent("Default").path))
        print("StarDesk \(Bundle.main.infoDictionary?["CFBundleShortVersionString"] ?? "") – checked Rust bridge, video, images, import and groups")
    }
}
