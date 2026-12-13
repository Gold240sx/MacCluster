import Foundation

/// Runs the bundled Rust binaries. Studio has no cluster logic of its own:
/// everything goes through `mc` (CLI and its JSON dashboard API) and
/// `mc-agent`, so the app and the terminal always agree.
public enum MC {
    /// Folder holding `mc` and `mc-agent`: next to the app's own executable
    /// (Contents/MacOS), then the places `scripts/install.sh` uses.
    public static func binary(_ name: String) -> URL? {
        let fm = FileManager.default
        var candidates: [URL] = []
        if let override = ProcessInfo.processInfo.environment["MC_BIN_DIR"] {
            candidates.append(URL(fileURLWithPath: override).appendingPathComponent(name))
        }
        if let exe = Bundle.main.executableURL {
            candidates.append(exe.deletingLastPathComponent().appendingPathComponent(name))
        }
        let home = fm.homeDirectoryForCurrentUser
        candidates += [
            home.appendingPathComponent(".cargo/bin/\(name)"),
            URL(fileURLWithPath: "/usr/local/bin/\(name)"),
            URL(fileURLWithPath: "/opt/homebrew/bin/\(name)"),
        ]
        return candidates.first { fm.isExecutableFile(atPath: $0.path) }
    }

    /// True when `mc` comes from inside this app (not a separate install).
    public static var isBundled: Bool {
        guard let mc = binary("mc"), let exe = Bundle.main.executableURL else { return false }
        return mc.deletingLastPathComponent().standardizedFileURL == exe.deletingLastPathComponent().standardizedFileURL
    }

    /// The PATH a login shell would have. Apps started from Finder get a
    /// bare PATH, and jobs need node, pnpm and Xcode tools.
    public static let shellPath: String = {
        let r = try? runSync("/bin/zsh", ["-l", "-i", "-c", "printf '__MCPATH__%s__MCEND__' \"$PATH\""], timeout: 8)
        if let out = r?.stdout,
           let a = out.range(of: "__MCPATH__"),
           let b = out.range(of: "__MCEND__", range: a.upperBound..<out.endIndex) {
            let p = String(out[a.upperBound..<b.lowerBound])
            if !p.isEmpty { return p }
        }
        return "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
    }()

    public static var environment: [String: String] {
        var env = ProcessInfo.processInfo.environment
        env["PATH"] = shellPath
        env.removeValue(forKey: "MC_BIN_DIR")
        return env
    }

    public struct Output: Sendable {
        public var status: Int32
        public var stdout: String
        public var stderr: String
        public var ok: Bool { status == 0 }
        /// The most useful line to show a person when it failed.
        public var message: String {
            let s = (stderr.isEmpty ? stdout : stderr).trimmingCharacters(in: .whitespacesAndNewlines)
            return s.components(separatedBy: "\n").last(where: { !$0.isEmpty }) ?? "exit \(status)"
        }
    }

    public enum Failure: LocalizedError {
        case missing(String)
        case timeout(String)
        public var errorDescription: String? {
            switch self {
            case .missing(let n): return "\(n) isn't installed. Rebuild MacCluster Studio with apps/studio/build.sh, or run scripts/install.sh."
            case .timeout(let c): return "\(c) took too long."
            }
        }
    }

    /// Run `mc <args>` and collect its output.
    public static func run(_ args: [String], stdin: String? = nil, timeout: TimeInterval = 60) async throws -> Output {
        guard let mc = binary("mc") else { throw Failure.missing("mc") }
        return try await runAsync(mc.path, args, stdin: stdin, timeout: timeout)
    }

    public static func runAsync(_ path: String, _ args: [String], stdin: String? = nil, timeout: TimeInterval = 60) async throws -> Output {
        try await Task.detached(priority: .userInitiated) {
            try runSync(path, args, stdin: stdin, timeout: timeout)
        }.value
    }

    /// Blocking run with a timeout. Call off the main thread.
    public static func runSync(_ path: String, _ args: [String], stdin: String? = nil, timeout: TimeInterval = 60) throws -> Output {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: path)
        p.arguments = args
        if path != "/bin/zsh" { p.environment = environment }
        let out = Pipe(), err = Pipe()
        p.standardOutput = out
        p.standardError = err
        let input = Pipe()
        p.standardInput = input
        // Read both pipes while it runs so a chatty command can't block.
        let outData = DataBox(), errData = DataBox()
        let group = DispatchGroup()
        group.enter()
        DispatchQueue.global().async { outData.data = out.fileHandleForReading.readDataToEndOfFile(); group.leave() }
        group.enter()
        DispatchQueue.global().async { errData.data = err.fileHandleForReading.readDataToEndOfFile(); group.leave() }
        try p.run()
        if let s = stdin { input.fileHandleForWriting.write(Data(s.utf8)) }
        try? input.fileHandleForWriting.close()
        let deadline = Date().addingTimeInterval(timeout)
        while p.isRunning && Date() < deadline { usleep(50_000) }
        if p.isRunning {
            p.terminate()
            _ = group.wait(timeout: .now() + 2)
            throw Failure.timeout(([URL(fileURLWithPath: path).lastPathComponent] + args.prefix(2)).joined(separator: " "))
        }
        group.wait()
        return Output(
            status: p.terminationStatus,
            stdout: String(decoding: outData.data, as: UTF8.self),
            stderr: String(decoding: errData.data, as: UTF8.self)
        )
    }

    // MARK: - Discovery and pairing

    /// Agents on the network. Uses `mc machines --json` when this `mc` has
    /// it, otherwise reads the table.
    public static func machines(wait: Int = 3) async throws -> [FoundMachine] {
        let json = try await run(["machines", "--json", "--wait", String(wait)], timeout: TimeInterval(wait + 10))
        if json.ok, let list = parseMachinesJSON(json.stdout) { return list }
        let text = try await run(["machines", "--wait", String(wait)], timeout: TimeInterval(wait + 10))
        guard text.ok else { throw StudioError(text.message) }
        return parseMachinesTable(text.stdout)
    }

    public static func parseMachinesJSON(_ s: String) -> [FoundMachine]? {
        struct Row: Decodable {
            var name: String
            var arch: String?
            var memoryBytes: UInt64?
            var paired: Bool?
            var addrs: [String]?
        }
        let dec = JSONDecoder()
        dec.keyDecodingStrategy = .convertFromSnakeCase
        guard let rows = try? dec.decode([Row].self, from: Data(s.utf8)) else { return nil }
        return rows.map {
            FoundMachine(name: $0.name, arch: $0.arch, memoryBytes: $0.memoryBytes, paired: $0.paired ?? false, address: $0.addrs?.first)
        }
    }

    /// `NAME ARCH MEMORY PAIRED ADDRESS` as printed by `mc machines`.
    public static func parseMachinesTable(_ s: String) -> [FoundMachine] {
        var found: [FoundMachine] = []
        for line in s.split(separator: "\n") {
            let t = line.split(separator: " ", omittingEmptySubsequences: true).map(String.init)
            guard t.count >= 2, t[0] != "NAME", !line.hasPrefix("No MacCluster") else { continue }
            guard let pi = t.lastIndex(where: { $0 == "yes" || $0 == "no" }), pi > 0 else { continue }
            let address = pi + 1 < t.count ? t[pi + 1] : nil
            var memory: UInt64?
            var archEnd = pi
            if pi >= 2, t[pi - 1] == "GB", let n = UInt64(t[pi - 2]) {
                memory = n << 30
                archEnd = pi - 2
            }
            let arch = archEnd >= 2 ? t[archEnd - 1] : nil
            found.append(FoundMachine(name: t[0], arch: arch, memoryBytes: memory, paired: t[pi] == "yes", address: address))
        }
        return found
    }

    /// Pair with an agent using the 6-digit code it shows.
    public static func pair(machine: String, code: String) async throws {
        let r = try await run(["pair", machine, "--code", code], timeout: 30)
        if !r.ok { throw StudioError(r.message.replacingOccurrences(of: "mc: ", with: "")) }
    }

    // MARK: - Files the Rust side writes

    /// `~/Library/Application Support/MacCluster` (mc_security::default_home).
    public static var home: URL {
        if let h = ProcessInfo.processInfo.environment["MACCLUSTER_HOME"] { return URL(fileURLWithPath: h) }
        return FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("MacCluster")
    }

    public static func pairedWorkers() -> [PairedWorker] {
        struct Trust: Decodable { var workers: [PairedWorker]? }
        guard let data = try? Data(contentsOf: home.appendingPathComponent("trust.json")),
              let t = try? JSONDecoder().decode(Trust.self, from: data) else { return [] }
        return t.workers ?? []
    }

    public static func pairedClients() -> [PairedWorker] {
        struct Trust: Decodable { var clients: [PairedWorker]? }
        guard let data = try? Data(contentsOf: home.appendingPathComponent("trust.json")),
              let t = try? JSONDecoder().decode(Trust.self, from: data) else { return [] }
        return t.clients ?? []
    }

    static var launchAgents: URL {
        FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/LaunchAgents")
    }

    public static var guardInstalled: Bool {
        FileManager.default.fileExists(atPath: launchAgents.appendingPathComponent("com.maccluster.guard.plist").path)
    }

    /// Whether guard was installed with --auto (reads its LaunchAgent).
    public static var guardAuto: Bool {
        let p = launchAgents.appendingPathComponent("com.maccluster.guard.plist")
        return (try? String(contentsOf: p, encoding: .utf8))?.contains("<string>--auto</string>") ?? false
    }

    public static var shimsInstalled: Bool {
        FileManager.default.isExecutableFile(
            atPath: FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".maccluster/shims/pnpm").path)
    }
}

/// Collects a pipe's output on another thread.
final class DataBox: @unchecked Sendable {
    var data = Data()
}

public struct StudioError: LocalizedError {
    public var message: String
    public init(_ m: String) { message = m }
    public var errorDescription: String? { message }
}

/// `mc status --json`, with a fallback to reading the same files directly
/// for an older `mc`.
public struct ClusterStatus: Decodable, Equatable, Sendable {
    public var workers: [PairedWorker] = []
    public var guardInstalled = false
    public var shimsInstalled = false
    public var agentServiceInstalled = false

    public init() {}

    public static func load() async -> ClusterStatus {
        if let r = try? await MC.run(["status", "--json"], timeout: 10), r.ok {
            let dec = JSONDecoder()
            dec.keyDecodingStrategy = .convertFromSnakeCase
            if let s = try? dec.decode(ClusterStatus.self, from: Data(r.stdout.utf8)) { return s }
        }
        var s = ClusterStatus()
        s.workers = MC.pairedWorkers()
        s.guardInstalled = MC.guardInstalled
        s.shimsInstalled = MC.shimsInstalled
        s.agentServiceInstalled = FileManager.default.fileExists(
            atPath: MC.launchAgents.appendingPathComponent("com.maccluster.agent.plist").path)
        return s
    }
}
