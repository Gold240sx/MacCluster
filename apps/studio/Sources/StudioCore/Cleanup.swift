import Foundation

/// One-click cleanup: memory, purgeable disk space, DNS cache, and old
/// project node_modules (the scan and delete are done by `mc clean`).
public enum Cleanup {
    public struct Options: Equatable, Sendable {
        public var memory = true
        public var purgeable = true
        public var dns = true
        public init() {}
    }

    public struct Result: Equatable, Sendable {
        public var diskFreedBytes: Int64 = 0
        public var snapshotsBefore = 0
        public var snapshotsAfter = 0
        public var steps: [String] = []
        public init() {}
    }

    /// Free disk space including what macOS counts as purgeable.
    public static func diskAvailable() -> Int64 {
        let v = try? URL(fileURLWithPath: "/").resourceValues(forKeys: [.volumeAvailableCapacityKey])
        return Int64(v?.volumeAvailableCapacity ?? 0)
    }

    public static func localSnapshots() -> Int {
        let r = try? MC.runSync("/usr/bin/tmutil", ["listlocalsnapshots", "/"], timeout: 20)
        return r?.stdout.split(separator: "\n").filter { $0.contains("com.apple.TimeMachine") }.count ?? 0
    }

    /// Runs everything that needs root in one password prompt.
    public static func run(_ o: Options) async throws -> Result {
        try await Task.detached {
            var r = Result()
            let before = diskAvailable()
            r.snapshotsBefore = o.purgeable ? localSnapshots() : 0
            var cmds: [String] = []
            if o.memory { cmds.append("/usr/sbin/purge") }
            if o.dns { cmds.append("/usr/bin/dscacheutil -flushcache; /usr/bin/killall -HUP mDNSResponder") }
            if o.purgeable { cmds.append("/usr/bin/tmutil thinlocalsnapshots / 999999999999 4 >/dev/null") }
            guard !cmds.isEmpty else { return r }
            try WorkerAgent.runAsAdmin(cmds.map { "(\($0)) || true" }.joined(separator: "; "))
            if o.memory { r.steps.append("Released cached memory (purge)") }
            if o.dns { r.steps.append("Flushed the DNS cache") }
            if o.purgeable {
                r.snapshotsAfter = localSnapshots()
                r.steps.append("Thinned local Time Machine snapshots (\(r.snapshotsBefore) → \(r.snapshotsAfter))")
            }
            usleep(1_500_000)
            r.diskFreedBytes = max(0, diskAvailable() - before)
            return r
        }.value
    }

    // MARK: node_modules

    public struct Item: Codable, Equatable, Identifiable, Hashable, Sendable {
        public var path: String
        public var project: String?
        public var bytes: UInt64
        public var modified: UInt64?
        public var inUse: Bool?
        public var inUseBy: String?
        public var kind: String?
        public var id: String { path }
        public var busy: Bool { inUse ?? false }
    }

    public struct Skipped: Codable, Equatable, Sendable {
        public var path: String
        public var reason: String
    }

    public struct Scan: Codable, Equatable, Sendable {
        public var items: [Item]
        public var totalBytes: UInt64?
        public var skipped: [Skipped]?
    }

    public struct DeleteResult: Codable, Equatable, Sendable {
        public struct Deleted: Codable, Equatable, Sendable { public var path: String; public var bytes: UInt64 }
        public var deleted: [Deleted]
        public var refused: [Skipped]
        public var freedBytes: UInt64
    }

    static var decoder: JSONDecoder {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return d
    }

    public static func parseScan(_ s: String) throws -> Scan {
        try decoder.decode(Scan.self, from: Data(s.utf8))
    }

    public static func scanNodeModules() async throws -> Scan {
        let r = try await MC.run(["clean", "scan", "--json"], timeout: 600)
        guard r.ok else {
            if r.stderr.contains("unrecognized subcommand") {
                throw StudioError("This version of mc can't scan for node_modules yet. Pull the latest dev-offload and rebuild.")
            }
            throw StudioError(r.message)
        }
        return try parseScan(r.stdout)
    }

    public static func delete(_ paths: [String]) async throws -> DeleteResult {
        let r = try await MC.run(["clean", "delete", "--json"] + paths, timeout: 900)
        // Exit 2 means some paths were refused; the JSON says which.
        if let d = try? decoder.decode(DeleteResult.self, from: Data(r.stdout.utf8)) { return d }
        throw StudioError(r.message)
    }

    public static let demoScanJSON = """
    {"items":[
      {"path":"/Users/me/dev/old-landing/node_modules","project":"old-landing","bytes":1240000000,"modified":1726000000,"in_use":false,"kind":"project"},
      {"path":"/Users/me/dev/Business_In_A_Box/node_modules","project":"Business_In_A_Box","bytes":2900000000,"modified":1765600000,"in_use":true,"in_use_by":"next dev (pid 2002)","kind":"project"},
      {"path":"/Users/me/dev/zude-site/node_modules","project":"zude-site","bytes":860000000,"modified":1758000000,"in_use":false,"kind":"project"},
      {"path":"/Users/me/dev/experiments/rn-demo/node_modules","project":"rn-demo","bytes":1610000000,"modified":1719000000,"in_use":false,"kind":"project"},
      {"path":"/Users/me/Desktop/tmp-vite/node_modules","project":"tmp-vite","bytes":212000000,"modified":1762000000,"in_use":false,"kind":"project"}],
     "total_bytes":6822000000,
     "skipped":[{"path":"/Users/me/Library/pnpm/store","reason":"pnpm store"}]}
    """
}
