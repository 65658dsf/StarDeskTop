import AppKit
import CryptoKit

@MainActor
final class Updates: ObservableObject {
    private struct Package: Decodable {
        let filename, sha256: String
        let size: Int
    }
    private struct Release: Decodable {
        let version: String
        let packages: [String:Package]
    }
    private struct Listing: Decodable {
        struct Entry: Decodable { let name: String; let sign: String? }
        let code: Int
        let data: Entry?
    }
    static let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "0.0.0"
    @Published var message = "当前版本 " + Updates.version
    @Published var available = false
    @Published var busy = false
    private var release: Release?
    private var routes = [Bool]()
    private let github = "https://github.com/65658dsf/StarDeskTop/releases/"
    private let mirror = "https://oss.xzncraft.cn"
    private let folder = "/xzn/StarDesktop/"
    private let session = URLSession(configuration: .ephemeral)
    private func sources() async -> [Bool] {
        switch UserDefaults.standard.string(forKey: "downloadSource") {
        case "中国大陆": return [true]
        case "GitHub": return [false]
        default:
            var china = Locale.current.region?.identifier == "CN"
            let request = URLRequest(url: URL(string: "https://www.cloudflare.com/cdn-cgi/trace")!, timeoutInterval: 4)
            if let (data, _) = try? await session.data(for: request),
               let line = String(data: data, encoding: .utf8)?.components(separatedBy: .newlines).first(where: { $0.hasPrefix("loc=") && $0.count == 6 }) {
                china = line == "loc=CN"
            }
            return china ? [true,false] : [false]
        }
    }
    private func address(_ name: String, version: String?, mainland: Bool) async throws -> URL {
        if !mainland {
            let prefix = version.map { "download/v\($0)/" } ?? "latest/download/"
            return URL(string: github + prefix + name)!
        }
        var request = URLRequest(url: URL(string: mirror + "/api/fs/get")!, timeoutInterval: 10)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try JSONEncoder().encode(["path": folder + name])
        let (data, _) = try await session.data(for: request)
        let listing = try JSONDecoder().decode(Listing.self, from: data)
        guard listing.code == 200, listing.data?.name == name else { throw URLError(.fileDoesNotExist) }
        var components = URLComponents(string: mirror + "/d" + folder + name)!
        if let sign = listing.data?.sign, !sign.isEmpty { components.queryItems = [URLQueryItem(name: "sign", value: sign)] }
        guard let address = components.url else { throw URLError(.badURL) }
        return address
    }
    func check() {
        guard !busy else { return }
        busy = true
        available = false
        message = "正在检查更新…"
        Task {
            defer { busy = false }
            routes = await sources()
            for mainland in routes {
                do {
                    let url = try await address("latest.json", version: nil, mainland: mainland)
                    let (data, response) = try await session.data(for: URLRequest(url: url, timeoutInterval: 12))
                    guard (response as? HTTPURLResponse)?.statusCode == 200, data.count < 65536 else { continue }
                    let latest = try JSONDecoder().decode(Release.self, from: data)
                    let parts = latest.version.components(separatedBy: ".")
                    guard parts.count == 3, parts.allSatisfy({ UInt16($0).map { String($0) } == $0 }) else { continue }
                    release = latest
                    available = latest.version.compare(Self.version, options: .numeric) == .orderedDescending
                    message = available ? "发现新版本 \(latest.version)" : "已是最新版本 \(Self.version)"
                    return
                } catch { continue }
            }
            message = "暂时无法检查更新，请稍后重试。"
        }
    }
    func download(installer: Bool) {
        guard let release, available, !busy else { return }
        #if arch(arm64)
        let arch = "arm64"
        #else
        let arch = "x64"
        #endif
        let suffix = installer ? arch + ".pkg" : "universal.zip"
        let key = installer ? "macos_\(arch)_installer" : "macos_portable"
        guard let pkg = release.packages[key],
              pkg.filename == "StarDesk-\(release.version)-macos-" + suffix,
              (1...536870912).contains(pkg.size), pkg.sha256.count == 64 else {
            message = "没有匹配的更新包。"
            return
        }
        let save = NSSavePanel()
        save.nameFieldStringValue = pkg.filename
        guard save.runModal() == .OK, let destination = save.url else { return }
        busy = true
        message = "正在下载并校验…"
        Task {
            defer { busy = false }
            routes = await sources()
            for mainland in routes {
                do {
                    let url = try await address(pkg.filename, version: release.version, mainland: mainland)
                    let (file, response) = try await session.download(from: url)
                    defer { try? FileManager.default.removeItem(at: file) }
                    guard (response as? HTTPURLResponse)?.statusCode == 200 else { continue }
                    try await Task.detached(priority: .utility) {
                        let handle = try FileHandle(forReadingFrom: file)
                        defer { try? handle.close() }
                        var digest = SHA256(), size = 0
                        while let part = try handle.read(upToCount: 1024 * 1024), !part.isEmpty {
                            digest.update(data: part)
                            size += part.count
                        }
                        let hex = digest.finalize().map { String(format: "%02x",$0) }.joined()
                        guard size == pkg.size && hex == pkg.sha256 else { throw URLError(.badServerResponse) }
                        if FileManager.default.fileExists(atPath: destination.path) {
                            _ = try FileManager.default.replaceItemAt(destination, withItemAt: file)
                        } else { try FileManager.default.moveItem(at: file, to: destination) }
                    }.value
                    message = "已下载，SHA-256 校验通过。"
                    NSWorkspace.shared.activateFileViewerSelecting([destination])
                    return
                } catch { continue }
            }
            message = "下载或校验失败，请检查网络和保存位置。"
        }
    }
}
