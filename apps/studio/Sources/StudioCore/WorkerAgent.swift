import Foundation

/// "Make this Mac a worker": everything `scripts/install.sh worker` does,
/// owned by the app (docs/onboarding-log.md sections 3, 17, 19).
public enum WorkerAgent {
    public static let label = "com.maccluster.agent"
    static let firewall = "/usr/libexec/ApplicationFirewall/socketfilterfw"

    public static var plistURL: URL { MC.launchAgents.appendingPathComponent("\(label).plist") }
    public static var logURL: URL { MC.home.appendingPathComponent("logs/agent.log") }
    static var domain: String { "gui/\(getuid())" }

    public struct Status: Equatable, Sendable {
        public var installed = false
        public var running = false
        public var pid: Int?
        /// Binary the LaunchAgent starts.
        public var program: String?
        /// mc-agent that this app would install.
        public var available: String?
        public var pairingCode: String?
        public var firewall: Firewall = .unknown
        public var blockAll = false
        public var xcode: XcodeState = .unknown
        public var clients: [PairedWorker] = []
        public var logTail: [String] = []
        public init() {}

        /// The service runs a different mc-agent than the one in this app.
        public var outdated: Bool {
            guard let p = program, let a = available else { return false }
            return URL(fileURLWithPath: p).standardizedFileURL != URL(fileURLWithPath: a).standardizedFileURL
        }
    }

    public enum Firewall: Equatable, Sendable { case unknown, off, allowed, blocked, notListed }

    public enum XcodeState: Equatable, Sendable {
        case unknown
        case selected(String)
        /// Xcode.app exists but the Command Line Tools are selected.
        case commandLineTools
        case missing
    }

    // MARK: Status

    public static func status() async -> Status {
        await Task.detached { statusSync() }.value
    }

    static func statusSync() -> Status {
        var s = Status()
        s.available = MC.binary("mc-agent")?.path
        s.installed = FileManager.default.fileExists(atPath: plistURL.path)
        if let plist = NSDictionary(contentsOf: plistURL),
           let args = plist["ProgramArguments"] as? [String] {
            s.program = args.first
        }
        if let r = try? MC.runSync("/bin/launchctl", ["print", "\(domain)/\(label)"], timeout: 5), r.ok {
            s.running = r.stdout.contains("state = running")
            if let line = r.stdout.split(separator: "\n").first(where: { $0.trimmingCharacters(in: .whitespaces).hasPrefix("pid = ") }) {
                s.pid = Int(line.split(separator: "=").last?.trimmingCharacters(in: .whitespaces) ?? "")
            }
        }
        let log = tail(logURL, lines: 200)
        s.pairingCode = pairingCode(in: log)
        s.logTail = Array(log.suffix(8))
        if let agent = s.program ?? s.available {
            (s.firewall, s.blockAll) = firewallState(agent)
        }
        s.xcode = xcodeState()
        s.clients = MC.pairedClients()
        return s
    }

    /// The agent prints a new code at start, after each pairing, and after
    /// three wrong tries; the last one printed is the current one.
    public static func pairingCode(in lines: [String]) -> String? {
        for line in lines.reversed() {
            guard let r = line.range(of: "pairing code: ") else { continue }
            let code = line[r.upperBound...].prefix { $0.isNumber }
            if code.count >= 4 { return String(code) }
        }
        return nil
    }

    static func tail(_ url: URL, lines n: Int) -> [String] {
        guard let h = try? FileHandle(forReadingFrom: url) else { return [] }
        defer { try? h.close() }
        let size = (try? h.seekToEnd()) ?? 0
        try? h.seek(toOffset: size > 32_768 ? size - 32_768 : 0)
        let text = String(decoding: h.readDataToEndOfFile(), as: UTF8.self)
        return text.split(separator: "\n").map(String.init).suffix(n).map { $0 }
    }

    static func firewallState(_ agent: String) -> (Firewall, Bool) {
        guard let g = try? MC.runSync(firewall, ["--getglobalstate"], timeout: 5) else { return (.unknown, false) }
        let blockAll = (try? MC.runSync(firewall, ["--getblockall"], timeout: 5))?.stdout.contains("ENABLED") ?? false
        if g.stdout.contains("disabled") || g.stdout.contains("State = 0") { return (.off, blockAll) }
        guard let a = try? MC.runSync(firewall, ["--getappblocked", agent], timeout: 5) else { return (.unknown, blockAll) }
        let out = a.stdout + a.stderr
        if out.contains("permitted") { return (.allowed, blockAll) }
        if out.contains("blocked") { return (.blocked, blockAll) }
        return (.notListed, blockAll)
    }

    static func xcodeState() -> XcodeState {
        let dir = (try? MC.runSync("/usr/bin/xcode-select", ["-p"], timeout: 5))?.stdout
            .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if dir.contains(".app/") {
            let v = (try? MC.runSync("/usr/bin/xcrun", ["xcodebuild", "-version"], timeout: 15))?.stdout ?? ""
            let lines = v.split(separator: "\n").map(String.init)
            let ver = lines.first?.replacingOccurrences(of: "Xcode ", with: "") ?? "selected"
            let build = lines.dropFirst().first?.replacingOccurrences(of: "Build version ", with: "")
            return .selected(build.map { "\(ver) (\($0))" } ?? ver)
        }
        if FileManager.default.fileExists(atPath: "/Applications/Xcode.app") { return .commandLineTools }
        return .missing
    }

    // MARK: Install / uninstall

    /// Install mc-agent as a login service and allow it through the
    /// firewall. Reports each step through `progress`.
    public static func install(progress: @escaping @Sendable (String) -> Void) async throws {
        try await Task.detached {
            guard let agent = MC.binary("mc-agent")?.path else { throw MC.Failure.missing("mc-agent") }
            progress("Stopping any running copy")
            _ = try? MC.runSync("/bin/launchctl", ["bootout", "\(domain)/\(label)"], timeout: 10)
            _ = try? MC.runSync("/usr/bin/pkill", ["-x", "mc-agent"], timeout: 5)
            Thread.sleep(forTimeInterval: 1)

            // A binary outside the app gets a stable ad hoc signature so the
            // firewall remembers its decision across rebuilds (log 3.4/3.5).
            if !MC.isBundled {
                progress("Signing mc-agent")
                _ = try? MC.runSync("/usr/bin/codesign", ["-s", "-", "-f", agent], timeout: 30)
            }

            let (fw, _) = firewallState(agent)
            if fw != .off && fw != .allowed {
                progress("Allowing mc-agent through the firewall (macOS asks for your password)")
                try runAsAdmin("\(shq(firewall)) --add \(shq(agent)) >/dev/null; \(shq(firewall)) --unblockapp \(shq(agent)) >/dev/null")
            }

            progress("Installing the login service")
            try writePlist(agent: agent)
            try? FileManager.default.createDirectory(at: logURL.deletingLastPathComponent(), withIntermediateDirectories: true)
            FileManager.default.createFile(atPath: logURL.path, contents: nil)
            let r = try MC.runSync("/bin/launchctl", ["bootstrap", domain, plistURL.path], timeout: 15)
            if !r.ok { throw StudioError("launchctl couldn't start mc-agent: \(r.message)") }

            progress("Waiting for the pairing code")
            for _ in 0..<40 {
                if pairingCode(in: tail(logURL, lines: 50)) != nil { break }
                Thread.sleep(forTimeInterval: 0.25)
            }
        }.value
    }

    public static func uninstall() async throws {
        try await Task.detached {
            _ = try? MC.runSync("/bin/launchctl", ["bootout", "\(domain)/\(label)"], timeout: 10)
            try? FileManager.default.removeItem(at: plistURL)
        }.value
    }

    public static func restart() async {
        _ = try? await MC.runAsync("/bin/launchctl", ["kickstart", "-k", "\(domain)/\(label)"], timeout: 15)
    }

    /// Select full Xcode for command-line builds (log 19).
    public static func selectXcode() async throws {
        try await Task.detached {
            try runAsAdmin("xcode-select -s /Applications/Xcode.app/Contents/Developer && xcodebuild -runFirstLaunch")
        }.value
    }

    static func writePlist(agent: String) throws {
        try FileManager.default.createDirectory(at: MC.launchAgents, withIntermediateDirectories: true)
        let plist: [String: Any] = [
            "Label": label,
            "ProgramArguments": [agent],
            // Jobs need the user's PATH (node, pnpm, Xcode tools).
            "EnvironmentVariables": ["PATH": MC.shellPath],
            "RunAtLoad": true,
            "KeepAlive": true,
            "StandardOutPath": logURL.path,
            "StandardErrorPath": logURL.path,
        ]
        let data = try PropertyListSerialization.data(fromPropertyList: plist, format: .xml, options: 0)
        try data.write(to: plistURL, options: .atomic)
    }

    /// Run a shell command as root with the standard macOS password prompt.
    static func runAsAdmin(_ command: String) throws {
        let escaped = command.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"")
        let script = "do shell script \"\(escaped)\" with prompt \"MacCluster needs to change a system setting.\" with administrator privileges"
        let r = try MC.runSync("/usr/bin/osascript", ["-e", script], timeout: 300)
        if !r.ok {
            if r.stderr.contains("-128") { throw StudioError("Cancelled.") }
            throw StudioError(r.message)
        }
    }

    /// Single-quote for /bin/sh.
    static func shq(_ s: String) -> String { "'" + s.replacingOccurrences(of: "'", with: "'\\''") + "'" }
}
