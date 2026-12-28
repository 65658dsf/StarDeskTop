import AppKit
import CryptoKit

@MainActor
final class Updates: ObservableObject {
    private struct Package: Decodable {
        let filename, sha256: String
        let size: Int
        let signature: String?
    }
    private struct Release: Decodable {
        let version: String
        let packages: [String:Package]
        // Reject corrupt metadata before falling through to the next mirror.
        var hasValidPackages: Bool {
            let mac = packages.filter { $0.key.hasPrefix("macos_") }
            return !mac.isEmpty && mac.values.allSatisfy { pkg in
                guard (1...536870912).contains(pkg.size), let signature = pkg.signature else { return false }
                return sd_verify_update(version, pkg.filename, UInt64(pkg.size), pkg.sha256, signature) == 1
            }
        }
    }
    private struct Listing: Decodable {
        struct Entry: Decodable { let name: String; let is_dir: Bool; let sign: String? }
        let code: Int
        let data: Entry?
    }
    static let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.0.0"
    @Published var message = "当前版本 " + Updates.version
    @Published var available = false
    @Published var busy = false
    private(set) var restarting = false
    var canRestart: () -> Bool = { true }
    private var release: Release?
    private enum Route: String {
        case cnb = "CNB", githubMirror = "GitHub-Mirror", github = "GitHub"
        var label: String {
            switch self {
            case .cnb: return "CNB"
            case .githubMirror: return "GitHub 镜像"
            case .github: return "GitHub 直连"
            }
        }
    }
    private let github = "https://github.com/65658dsf/StarDeskTop/releases/"
    private let mirror = "https://oss.xzncraft.cn"
    private let folder = "/xzn/StarDesktop/"
    private let session = URLSession(configuration: .ephemeral)
    private func sources() async -> [Route] {
        let mainland: [Route] = [.cnb, .githubMirror]
        switch UserDefaults.standard.string(forKey: "downloadSource") {
        case "中国大陆": return mainland
        case "GitHub": return [.github]
        default:
            var china = Locale.current.region?.identifier == "CN"
            let request = URLRequest(url: URL(string: "https://www.cloudflare.com/cdn-cgi/trace")!, timeoutInterval: 4)
            if let (data, _) = try? await session.data(for: request),
               let line = String(data: data, encoding: .utf8)?.components(separatedBy: .newlines).first(where: { $0.hasPrefix("loc=") && $0.count == 6 }) {
                china = line == "loc=CN"
            }
            return china ? mainland : [.github]
        }
    }
    private func openList(_ endpoint: String, _ body: [String: Any]) async throws -> Data {
        var request = URLRequest(url: URL(string: mirror + "/api/fs/" + endpoint)!, timeoutInterval: 10)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await session.data(for: request)
        guard (response as? HTTPURLResponse)?.statusCode == 200, data.count <= 256 * 1024 else {
            throw URLError(.badServerResponse)
        }
        return data
    }
    private func latest(_ route: Route) async -> String? {
        guard let data = try? await openList("list", ["path": folder + route.rawValue, "page": 1, "per_page": 0]),
              let body = String(data: data, encoding: .utf8), !body.utf8.contains(0) else { return nil }
        return owned(sd_latest_directory(body))
    }
    private func newest() async -> String? {
        async let cnb = latest(.cnb)
        async let mirror = latest(.githubMirror)
        let versions = await [cnb, mirror]
        return versions.compactMap { $0 }.max { $0.compare($1, options: .numeric) == .orderedAscending }
    }
    private func address(_ name: String, version: String?, route: Route) async throws -> URL {
        if route == .github {
            let prefix = version.map { "download/v\($0)/" } ?? "latest/download/"
            return URL(string: github + prefix + name)!
        }
        guard let version else { throw URLError(.fileDoesNotExist) }
        return try await mirrorFile("\(route.rawValue)/v\(version)/\(name)")
    }
    private func mirrorFile(_ name: String) async throws -> URL {
        let data = try await openList("get", ["path": folder + name])
        let listing = try JSONDecoder().decode(Listing.self, from: data)
        guard listing.code == 200, listing.data?.is_dir == false, listing.data?.name == (name as NSString).lastPathComponent else { throw URLError(.fileDoesNotExist) }
        var components = URLComponents(string: mirror + "/d" + folder + name)!
        if let sign = listing.data?.sign, !sign.isEmpty { components.queryItems = [URLQueryItem(name: "sign", value: sign)] }
        guard let address = components.url else { throw URLError(.badURL) }
        return address
    }
    private nonisolated static func verify(_ file: URL, size expected: Int, digest sha256: String) throws {
        let handle = try FileHandle(forReadingFrom: file)
        defer { try? handle.close() }
        var digest = SHA256(), size = 0
        while let part = try handle.read(upToCount: 1024 * 1024), !part.isEmpty {
            size += part.count
            guard size <= expected else { throw URLError(.dataLengthExceedsMaximum) }
            digest.update(data: part)
        }
        let hex = digest.finalize().map { String(format: "%02x",$0) }.joined()
        guard size == expected && hex == sha256 else { throw URLError(.badServerResponse) }
    }

    // Both the installer and first portable launch use this same catalog.
    struct PartialDownload: Error { let paths: [String] }
    func fetchDefaults(in folder: URL, progress: (Int, Int) -> Void = { _,_ in }, onFile: () -> Void) async throws -> Int {
        let fm = FileManager.default
        let catalog = try MediaCatalog.read()
        let root = folder.appendingPathComponent("Default")
        let missing = catalog.files.filter { !fm.fileExists(atPath: root.appendingPathComponent($0.path).path) }
        if missing.isEmpty { return 0 }
        let order: [Bool]
        switch UserDefaults.standard.string(forKey: "downloadSource") {
        case "中国大陆": order = [true]
        case "GitHub": order = [false]
        default: order = [true, false]
        }
        var failed = [String]()
        progress(0, missing.count)
        for (index, item) in missing.enumerated() {
            try Task.checkCancellation()
            defer { progress(index + 1, missing.count) }
            let target = root.appendingPathComponent(item.path)
            let dir = target.deletingLastPathComponent()
            do { try fm.createDirectory(at: dir, withIntermediateDirectories: true) }
            catch { failed.append(item.path); continue }
            var saved = false
            let start = ProcessInfo.processInfo.systemUptime
            for (attempt, mainland) in (order + order).enumerated() {
                if attempt == order.count {
                    if index == 0 && ProcessInfo.processInfo.systemUptime - start >= 12 { break }
                    try await Task.sleep(nanoseconds: 800_000_000)
                }
                do {
                    let url: URL
                    if mainland {
                        url = try await mirrorFile(catalog.folder + "/" + item.path)
                    } else {
                        url = URL(string: "https://raw.githubusercontent.com/65658dsf/StarDeskTop/\(catalog.revision)/ui/\(item.path)")!
                    }
                    let timeout: TimeInterval = item.size > 4 * 1024 * 1024 ? 45 : 20
                    let (temp,response) = try await session.download(for: URLRequest(url: url, timeoutInterval: timeout))
                    defer { try? fm.removeItem(at: temp) }
                    guard (response as? HTTPURLResponse)?.statusCode == 200 else { continue }
                    try await Task.detached(priority: .utility) {
                        let staged = dir.appendingPathComponent("." + UUID().uuidString + ".part")
                        try fm.moveItem(at: temp, to: staged)
                        defer { try? fm.removeItem(at: staged) }
                        try Self.verify(staged, size: item.size, digest: item.sha256)
                        try fm.moveItem(at: staged, to: target)
                    }.value
                    saved = true
                    onFile()
                    break
                } catch { continue }
            }
            if !saved { failed.append(item.path) }
        }
        if !failed.isEmpty { throw PartialDownload(paths: failed) }
        return missing.count
    }

    func check() {
        guard !busy else { return }
        busy = true
        available = false
        message = "正在检查更新…"
        Task {
            defer {
                busy = false
                if available && UserDefaults.standard.bool(forKey: "autoInstallUpdates") {
                    download(installer: true, install: true, automatic: true)
                }
            }
            let routes = await sources()
            var expected: String?
            if routes.first != .github {
                guard let number = await newest() else {
                    message = "无法读取镜像版本列表，请重试或切换线路。"
                    return
                }
                expected = number
            }
            for route in routes {
                do {
                    let url = try await address("latest.json", version: expected, route: route)
                    let (data, response) = try await session.data(for: URLRequest(url: url, timeoutInterval: 12))
                    guard (response as? HTTPURLResponse)?.statusCode == 200, data.count < 65536 else { continue }
                    let latest = try JSONDecoder().decode(Release.self, from: data)
                    let parts = latest.version.components(separatedBy: ".")
                    guard parts.count == 3, parts.allSatisfy({ UInt16($0).map { String($0) } == $0 }),
                          route == .github || latest.version == expected else { continue }
                    let newer = latest.version.compare(Self.version, options: .numeric) == .orderedDescending
                    if newer && !latest.hasValidPackages { continue }
                    release = latest
                    available = newer
                    message = (newer ? "发现新版本 \(latest.version)" : "已是最新版本 \(Self.version)") + " · " + route.label
                    return
                } catch { continue }
            }
            message = "暂时无法检查更新，请稍后重试。"
        }
    }
    func download(installer: Bool, install: Bool = false, automatic: Bool = false) {
        guard let release, available, !busy else { return }
        #if arch(arm64)
        let arch = "arm64"
        #else
        let arch = "x64"
        #endif
        // Preserve both architectures when updating a universal app in place.
        let universal = install && (Bundle.main.executableArchitectures?.count ?? 1) > 1
        let preferred = universal ? "universal" : arch
        var candidates = [(String, String)]()
        if installer || install {
            candidates.append(("macos_\(preferred)_installer", preferred + ".pkg"))
            if !universal { candidates.append(("macos_universal_installer", "universal.pkg")) }
        }
        if install || !installer { candidates.append(("macos_portable", "universal.zip")) }
        guard let (key, suffix) = candidates.first(where: { release.packages[$0.0] != nil }) else {
            message = "没有匹配的更新包。"
            return
        }
        guard let pkg = release.packages[key],
              pkg.filename == "StarDesk-\(release.version)-macos-" + suffix,
              (1...536870912).contains(pkg.size), pkg.sha256.count == 64 else {
            message = "没有匹配的更新包。"
            return
        }
        guard let signature = pkg.signature,
              sd_verify_update(release.version, pkg.filename, UInt64(pkg.size), pkg.sha256, signature) == 1 else {
            message = "发布签名无效，请重新检查更新。"
            return
        }
        let destination: URL?
        if install {
            destination = nil
        } else {
            let save = NSSavePanel()
            save.nameFieldStringValue = pkg.filename
            guard save.runModal() == .OK, let url = save.url else { return }
            destination = url
        }
        busy = true
        message = "正在下载并校验…"
        Task {
            defer { busy = false }
            let routes = await sources()
            for route in routes {
                do {
                    message = "正在下载并校验… · " + route.label
                    let url = try await address(pkg.filename, version: release.version, route: route)
                    let (file, response) = try await session.download(from: url)
                    defer { try? FileManager.default.removeItem(at: file) }
                    guard (response as? HTTPURLResponse)?.statusCode == 200 else { continue }
                    try await Task.detached(priority: .utility) {
                        try Self.verify(file, size: pkg.size, digest: pkg.sha256)
                        guard let destination else { return }
                        if FileManager.default.fileExists(atPath: destination.path) {
                            _ = try FileManager.default.replaceItemAt(destination, withItemAt: file)
                        } else { try FileManager.default.moveItem(at: file, to: destination) }
                    }.value
                    if let destination {
                        message = "已下载，签名与 SHA-256 校验通过。"
                        NSWorkspace.shared.activateFileViewerSelecting([destination])
                    } else {
                        await apply(file, version: release.version, installer: suffix.hasSuffix(".pkg"), automatic: automatic)
                    }
                    return
                } catch { continue }
            }
            message = "下载或校验失败，请检查网络和保存位置。"
        }
    }

    private func apply(_ package: URL, version: String, installer: Bool, automatic: Bool) async {
        let current = Bundle.main.bundleURL
        guard current.pathExtension == "app", !current.path.contains("/AppTranslocation/"),
              FileManager.default.isWritableFile(atPath: current.deletingLastPathComponent().path) else {
            message = "当前位置不可写，请将 StarDesk 移到可写目录后再试。"
            return
        }
        do {
            message = "正在准备安装 " + version
            let next = try await Task.detached(priority: .utility) {
                try AppUpgrade.prepare(package, nextTo: current, version: version, installer: installer)
            }.value
            var cleanup = true
            defer { if cleanup { try? FileManager.default.removeItem(at: next.deletingLastPathComponent()) } }
            while !canRestart() {
                message = "等待导入或对话框操作完成后重启…"
                try await Task.sleep(nanoseconds: 500_000_000)
                if automatic && !UserDefaults.standard.bool(forKey: "autoInstallUpdates") { break }
            }
            if automatic && !UserDefaults.standard.bool(forKey: "autoInstallUpdates") {
                message = "已取消自动安装。"
                return
            }
            try AppUpgrade.swap(current, next)
            cleanup = false
            do {
                let options = NSWorkspace.OpenConfiguration()
                options.createsNewApplicationInstance = true
                options.arguments = ["--updated"]
                _ = try await NSWorkspace.shared.openApplication(at: current, configuration: options)
            } catch {
                try AppUpgrade.swap(current, next)
                cleanup = true
                throw error
            }
            try? FileManager.default.removeItem(at: next.deletingLastPathComponent())
            restarting = true
            NSApp.terminate(nil)
        } catch {
            message = "自动安装失败，请检查目录权限和磁盘空间，或手动下载。"
        }
    }
}
