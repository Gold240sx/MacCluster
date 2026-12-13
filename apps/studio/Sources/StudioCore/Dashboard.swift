import Foundation
import Security

/// Keeps a private `mc ui --no-open` running and talks to its JSON API.
/// That process owns the worker connection, process classification, SSD
/// figures and moves, exactly as the browser dashboard did.
public final class DashboardServer: @unchecked Sendable {
    public private(set) var port: Int = 0
    private var process: Process?
    private let token: String
    private let lock = NSLock()
    private let session: URLSession

    public init() {
        var bytes = [UInt8](repeating: 0, count: 24)
        _ = SecRandomCopyBytes(kSecRandomDefault, bytes.count, &bytes)
        token = bytes.map { String(format: "%02x", $0) }.joined()
        let cfg = URLSessionConfiguration.ephemeral
        cfg.timeoutIntervalForRequest = 8
        cfg.connectionProxyDictionary = [:]
        session = URLSession(configuration: cfg)
    }

    deinit { stop() }

    public var isRunning: Bool {
        lock.lock(); defer { lock.unlock() }
        return process?.isRunning ?? false
    }

    /// Start `mc ui` on a free local port (7431 and up, away from the
    /// browser dashboard's 7421).
    public func start(worker: String? = nil) throws {
        stop()
        guard let mc = MC.binary("mc") else { throw MC.Failure.missing("mc") }
        for candidate in 7431...7450 where portIsFree(candidate) {
            let p = Process()
            p.executableURL = mc
            var args = ["ui", "--no-open", "--port", String(candidate)]
            if let w = worker { args += ["--on", w] }
            p.arguments = args
            var env = MC.environment
            env["MC_UI_TOKEN"] = token
            p.environment = env
            p.standardOutput = FileHandle.nullDevice
            let log = MC.home.appendingPathComponent("logs/studio-ui.log")
            try? FileManager.default.createDirectory(at: log.deletingLastPathComponent(), withIntermediateDirectories: true)
            FileManager.default.createFile(atPath: log.path, contents: nil)
            p.standardError = (try? FileHandle(forWritingTo: log)) ?? FileHandle.nullDevice
            try p.run()
            lock.lock()
            process = p
            port = candidate
            lock.unlock()
            return
        }
        throw StudioError("No free local port for the dashboard (7431-7450).")
    }

    public func stop() {
        lock.lock()
        let p = process
        process = nil
        lock.unlock()
        if let p, p.isRunning { p.terminate() }
    }

    private func portIsFree(_ port: Int) -> Bool {
        let fd = socket(AF_INET, SOCK_STREAM, 0)
        guard fd >= 0 else { return false }
        defer { close(fd) }
        var addr = sockaddr_in()
        addr.sin_family = sa_family_t(AF_INET)
        addr.sin_port = in_port_t(UInt16(port).bigEndian)
        addr.sin_addr.s_addr = inet_addr("127.0.0.1")
        let r = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(fd, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        return r == 0
    }

    private func url(_ path: String) -> URL {
        URL(string: "http://127.0.0.1:\(port)\(path)")!
    }

    /// Polls are authenticated: guard only sends its pause questions to
    /// the app while authed polls keep arriving.
    public func snapshot() async throws -> Snapshot {
        var req = URLRequest(url: url("/api"))
        req.setValue(token, forHTTPHeaderField: "X-MC-Token")
        let (data, _) = try await session.data(for: req)
        return try Snapshot.decode(data)
    }

    /// POST /api/<path>?<query> with the token; returns the reply message.
    public func post(_ path: String, _ query: [String: String]) async throws -> String {
        var c = URLComponents(url: url("/api/\(path)"), resolvingAgainstBaseURL: false)!
        c.queryItems = query.map { URLQueryItem(name: $0.key, value: $0.value) }
        var req = URLRequest(url: c.url!)
        req.httpMethod = "POST"
        req.setValue(token, forHTTPHeaderField: "X-MC-Token")
        let (data, _) = try await session.data(for: req)
        struct Reply: Decodable { var message: String }
        if let m = try? JSONDecoder().decode(Reply.self, from: data).message { return m }
        throw StudioError("This version of mc doesn't support \(path) yet. Rebuild with the latest dev-offload.")
    }

    /// once | always | never | skip
    public func pauseAnswer(id: String, choice: String) async throws -> String {
        try await post("pause_answer", ["id": id, "choice": choice])
    }

    /// ask | always | never
    public func setPausePolicy(name: String, policy: String) async throws -> String {
        try await post("pause_policy", ["name": name, "policy": policy])
    }

    /// POST /api/<action>?pid=N and return the message the dashboard sends back.
    public func action(_ name: String, pid: UInt32, extra: String = "", key: String = "pid") async throws -> String {
        var req = URLRequest(url: url("/api/\(name)?\(key)=\(pid)\(extra)"))
        req.httpMethod = "POST"
        req.setValue(token, forHTTPHeaderField: "X-MC-Token")
        req.timeoutInterval = 120
        let (data, _) = try await session.data(for: req)
        struct Reply: Decodable { var message: String }
        if let m = try? JSONDecoder().decode(Reply.self, from: data).message { return m }
        // An older mc answers unknown actions with the snapshot.
        if (try? Snapshot.decode(data)) != nil {
            throw StudioError("This version of mc can't \(name) processes yet. Rebuild with the latest dev-offload.")
        }
        return String(decoding: data, as: UTF8.self)
    }

    public func move(pid: UInt32) async throws -> String { try await action("move", pid: pid) }
    public func resume(pid: UInt32) async throws -> String { try await action("resume", pid: pid) }
    public func stopDaemon(pid: UInt32) async throws -> String { try await action("stop", pid: pid) }
    public func restartHere(mover: UInt32) async throws -> String { try await action("restart_here", pid: mover, key: "mover") }
    public func dismissMove(mover: UInt32) async throws -> String { try await action("dismiss_move", pid: mover, key: "mover") }
    public func kill(pid: UInt32, force: Bool) async throws -> String {
        try await action("kill", pid: pid, extra: force ? "&force=1" : "")
    }
}
