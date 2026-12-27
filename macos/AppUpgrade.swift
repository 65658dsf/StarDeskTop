import Darwin
import Foundation

// Both editions can replace their own bundle in place. Never copy the package's
// Wallpapers directory over a user's library or re-install removed defaults.
enum AppUpgrade {
    private static func run(_ path: String, _ args: [String]) throws {
        let process = Process()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = args
        try process.run()
        process.waitUntilExit()
        guard process.terminationStatus == 0 else { throw CocoaError(.fileReadCorruptFile) }
    }

    static func prepare(_ package: URL, nextTo current: URL, version: String, installer: Bool) throws -> URL {
        let fm = FileManager.default
        let folder = current.deletingLastPathComponent().appendingPathComponent(".StarDesk-" + UUID().uuidString)
        try fm.createDirectory(at: folder, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
        do {
            let next = folder.appendingPathComponent("StarDesk.app")
            if installer {
                // Extract only the signed app. Never run install scripts, request
                // elevation or write to /Applications during an in-place upgrade.
                let expanded = folder.appendingPathComponent("expanded")
                let pkg = folder.appendingPathComponent("update.pkg")
                try fm.copyItem(at: package, to: pkg)
                try run("/usr/sbin/pkgutil", ["--expand-full", pkg.path, expanded.path])
                try fm.moveItem(at: expanded.appendingPathComponent("application.pkg/Payload/StarDesk.app"), to: next)
                try fm.removeItem(at: expanded)
                try fm.removeItem(at: pkg)
            } else {
                try run("/usr/bin/ditto", ["-x", "-k", package.path, folder.path])
            }
            let plist = try Data(contentsOf: next.appendingPathComponent("Contents/Info.plist"))
            guard let info = try PropertyListSerialization.propertyList(from: plist, format: nil) as? [String:Any],
                  info["CFBundleIdentifier"] as? String == "cn.xzncraft.StarDesk",
                  info["CFBundleShortVersionString"] as? String == version,
                  fm.isExecutableFile(atPath: next.appendingPathComponent("Contents/MacOS/StarDesk").path)
            else { throw CocoaError(.fileReadCorruptFile) }
            try run("/usr/bin/codesign", ["--verify", "--strict", next.path])
            return next
        } catch {
            try? fm.removeItem(at: folder)
            throw error
        }
    }

    static func swap(_ current: URL, _ next: URL) throws {
        let result = current.withUnsafeFileSystemRepresentation { original in
            next.withUnsafeFileSystemRepresentation { replacement in
                renamex_np(original!, replacement!, UInt32(RENAME_SWAP))
            }
        }
        guard result == 0 else { throw POSIXError(POSIXErrorCode(rawValue: errno) ?? .EIO) }
    }

    static func test(_ package: URL, version: String) throws {
        let fm = FileManager.default
        let folder = fm.temporaryDirectory.appendingPathComponent("更新测试 " + UUID().uuidString)
        let current = folder.appendingPathComponent("StarDesk.app")
        try fm.createDirectory(at: current, withIntermediateDirectories: true)
        defer { try? fm.removeItem(at: folder) }
        let marker = current.appendingPathComponent("old")
        try Data().write(to: marker)
        let next = try prepare(package, nextTo: current, version: version, installer: package.pathExtension == "pkg")
        try swap(current, next)
        try run("/usr/bin/codesign", ["--verify", "--strict", current.path])
        precondition(!fm.fileExists(atPath: marker.path))
        precondition(!fm.fileExists(atPath: folder.appendingPathComponent("Wallpapers").path))
        try swap(current, next)
        precondition(fm.fileExists(atPath: marker.path))
        print("Verified in-place app upgrade and rollback")
    }
}
