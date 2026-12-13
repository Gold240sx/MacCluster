import Foundation

// Mirrors of the JSON that `mc ui` serves at /api (cli/mc/src/ui.rs).
// Decoded with .convertFromSnakeCase. Every field the Rust side might add
// later is optional, so an older or newer `mc` never breaks the app.

public struct MemoryStats: Codable, Equatable, Sendable {
    public var total: UInt64 = 0
    public var app: UInt64 = 0
    public var wired: UInt64 = 0
    public var compressed: UInt64 = 0
    public var cached: UInt64 = 0
    public var free: UInt64 = 0
    public var swapUsed: UInt64 = 0
    public var swapTotal: UInt64 = 0
    public var pressureFreePct: Int?
    public var swappedIn: UInt64 = 0
    public var swappedOut: UInt64 = 0

    public init() {}

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        total = try c.decodeIfPresent(UInt64.self, forKey: .total) ?? 0
        app = try c.decodeIfPresent(UInt64.self, forKey: .app) ?? 0
        wired = try c.decodeIfPresent(UInt64.self, forKey: .wired) ?? 0
        compressed = try c.decodeIfPresent(UInt64.self, forKey: .compressed) ?? 0
        cached = try c.decodeIfPresent(UInt64.self, forKey: .cached) ?? 0
        free = try c.decodeIfPresent(UInt64.self, forKey: .free) ?? 0
        swapUsed = try c.decodeIfPresent(UInt64.self, forKey: .swapUsed) ?? 0
        swapTotal = try c.decodeIfPresent(UInt64.self, forKey: .swapTotal) ?? 0
        pressureFreePct = try c.decodeIfPresent(Int.self, forKey: .pressureFreePct)
        swappedIn = try c.decodeIfPresent(UInt64.self, forKey: .swappedIn) ?? 0
        swappedOut = try c.decodeIfPresent(UInt64.self, forKey: .swappedOut) ?? 0
    }

    /// App + wired + compressed, the same "used" Activity Monitor shows.
    public var used: UInt64 { app + wired + compressed }
}

public struct JobStats: Codable, Equatable, Identifiable, Sendable {
    public var jobId: String
    public var client: String
    public var program: String
    public var workspace: String?
    public var memory: UInt64
    public var processes: UInt32
    public var runningSecs: UInt64
    public var id: String { jobId }
}

/// A worker's capabilities, from the handshake (protocol MachineInfo).
public struct MachineInfo: Codable, Equatable, Sendable {
    public var name: String
    public var arch: String
    public var cpuCores: UInt32?
    public var memoryBytes: UInt64?
    public var macos: String?
    public var xcode: String?

    public init(name: String, arch: String, cpuCores: UInt32? = nil, memoryBytes: UInt64? = nil, macos: String? = nil, xcode: String? = nil) {
        self.name = name
        self.arch = arch
        self.cpuCores = cpuCores
        self.memoryBytes = memoryBytes
        self.macos = macos
        self.xcode = xcode
    }

    public var isIntel: Bool { arch.lowercased() == "x86_64" }

    /// Short labels for chips: "Intel", "macOS 15.6", "Xcode 26.3".
    public var labels: [String] {
        var l = [isIntel ? "Intel x86_64" : "Apple silicon"]
        if let c = cpuCores { l.append("\(c) cores") }
        if let m = macos { l.append("macOS \(m)") }
        l.append(xcode.map { "Xcode \($0)" } ?? "No Xcode")
        return l
    }

    /// What the router will and won't send to this worker (docs/onboarding-log.md 23).
    public var routingNotes: [String] {
        var n = ["Dev servers, Node tests and builds run here."]
        if xcode == nil {
            n.append("No Xcode selected: xcodebuild and swift tests stay on your Mac.")
        } else {
            n.append("Swift package tests and xcodebuild tests run here when the Xcode major version matches.")
        }
        if isIntel {
            n.append("Intel: Mac builds that link Apple-silicon-only frameworks stay on your Mac.")
        }
        return n
    }
}

public struct WorkerView: Codable, Equatable, Sendable {
    public var name: String
    public var address: String
    public var link: String
    public var memory: MemoryStats
    public var jobs: [JobStats]
    public var offloaded: UInt64
    public var poolIn: UInt64
    public var info: MachineInfo?
}

public enum UnitKind: String, Codable, Sendable {
    case movable, restartable, stoppable, local
    case unknown

    public init(from d: Decoder) throws {
        self = UnitKind(rawValue: try d.singleValueContainer().decode(String.self)) ?? .unknown
    }
}

/// A process (or app with its helpers) using memory on this Mac.
public struct ProcessUnit: Codable, Equatable, Identifiable, Sendable {
    public var pid: UInt32
    public var name: String
    public var detail: String
    public var kind: UnitKind
    public var memory: UInt64
    public var processes: UInt32
    public var hint: String
    /// Every process in this unit (newer mc).
    public var pids: [UInt32]?
    /// From mc when it knows; otherwise guessed from the command line.
    public var isApp: Bool?
    /// Same value for duplicates of the same thing (newer mc).
    public var group: String?
    /// Copies of an app open at once (newer mc).
    public var instances: UInt32?
    public var id: UInt32 { pid }

    /// GUI apps live in an .app bundle (detail is the command line).
    public var isGUIApp: Bool { isApp ?? detail.contains(".app/Contents/") }

    /// Key for spotting the same thing running more than once.
    public var duplicateKey: String {
        if let g = group, !g.isEmpty { return g }
        var n = name
        if let r = n.range(of: " (from ") { n = String(n[..<r.lowerBound]) }
        return n.trimmingCharacters(in: .whitespaces).lowercased()
    }
}

extension Array where Element == ProcessUnit {
    /// Units whose duplicateKey appears more than once, keyed by it.
    public var duplicateGroups: [String: [ProcessUnit]] {
        Dictionary(grouping: self, by: \.duplicateKey).filter { $0.value.count > 1 }
    }
}

public struct PausedProcess: Codable, Equatable, Identifiable, Sendable {
    public var pid: UInt32
    public var name: String
    public var pids: [UInt32]
    public var memory: UInt64
    public var at: UInt64
    public var id: UInt32 { pid }
}

public struct Ssd: Codable, Equatable, Sendable {
    public var dataWritten: UInt64
    public var dataRead: UInt64
    public var percentUsed: UInt32?
    public var powerOnHours: UInt64?
    /// nvme, sata or smartctl.
    public var source: String?
}

public struct Wear: Codable, Equatable, Sendable {
    public var swapWritten: UInt64 = 0
    public var uptimeSecs: UInt64 = 0
    public var ssd: Ssd?
    public var smartctlMissing: Bool = false
    public init() {}
}

public struct MoveProgress: Codable, Equatable, Sendable {
    public var stage: String
    public var percent: Int?
    public var detail: String

    public var title: String {
        switch stage {
        case "stopping": return "Stopping the local copy"
        case "connecting": return "Connecting to the worker"
        case "scanning": return "Checking files"
        case "sending": return "Copying changed files"
        case "starting": return "Starting on the worker"
        case "installing": return "Installing dependencies on the worker"
        case "running": return "Running on the worker"
        case "failed": return "Move failed"
        default: return stage.capitalized
        }
    }
}

/// Work this Mac's own agent runs for other Macs (when it's a worker).
public struct Hosting: Codable, Equatable, Sendable {
    public var jobs: [JobStats] = []
    public var poolIn: UInt64 = 0
    public var clients: [String] = []

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        jobs = try c.decodeIfPresent([JobStats].self, forKey: .jobs) ?? []
        poolIn = try c.decodeIfPresent(UInt64.self, forKey: .poolIn) ?? 0
        clients = try c.decodeIfPresent([String].self, forKey: .clients) ?? []
    }
}

/// Guard asking whether to pause a runaway process (answered in Studio).
public struct PauseRequest: Codable, Equatable, Identifiable, Sendable {
    public var id: String
    public var pid: UInt32
    public var name: String
    public var key: String
    public var isApp: Bool
    public var memory: UInt64
    public var growthPerMin: UInt64
    public var reason: String
    public var at: UInt64
    public var expires: UInt64
    public var answer: String?

    public var secondsLeft: Int { max(0, Int(expires) - Int(Date().timeIntervalSince1970)) }
}

/// A move whose background mover died before finishing.
public struct InterruptedMove: Codable, Equatable, Identifiable, Sendable {
    public var mover: UInt32
    public var tool: String
    public var args: [String]
    public var cwd: String
    public var ports: [UInt16]
    public var at: UInt64
    public var id: UInt32 { mover }
    public var command: String { ([tool] + args).joined(separator: " ") }
}

public struct Snapshot: Codable, Equatable, Sendable {
    public var localName: String = ""
    public var local: MemoryStats = .init()
    public var units: [ProcessUnit] = []
    public var wear: Wear = .init()
    public var paused: [PausedProcess] = []
    public var lastMove: String?
    public var moveTail: [String] = []
    public var moveProgress: MoveProgress?
    public var worker: WorkerView?
    public var hosting: Hosting?
    public var interruptedMoves: [InterruptedMove] = []
    public var pauseRequest: PauseRequest?
    /// App name → "always" | "never". Missing means ask.
    public var pausePolicy: [String: String] = [:]
    public var error: String?

    public init() {}

    public init(from d: Decoder) throws {
        let c = try d.container(keyedBy: CodingKeys.self)
        localName = try c.decodeIfPresent(String.self, forKey: .localName) ?? ""
        local = try c.decodeIfPresent(MemoryStats.self, forKey: .local) ?? .init()
        units = try c.decodeIfPresent([ProcessUnit].self, forKey: .units) ?? []
        wear = try c.decodeIfPresent(Wear.self, forKey: .wear) ?? .init()
        paused = try c.decodeIfPresent([PausedProcess].self, forKey: .paused) ?? []
        lastMove = try c.decodeIfPresent(String.self, forKey: .lastMove)
        moveTail = try c.decodeIfPresent([String].self, forKey: .moveTail) ?? []
        moveProgress = try c.decodeIfPresent(MoveProgress.self, forKey: .moveProgress)
        worker = try c.decodeIfPresent(WorkerView.self, forKey: .worker)
        hosting = try c.decodeIfPresent(Hosting.self, forKey: .hosting)
        interruptedMoves = try c.decodeIfPresent([InterruptedMove].self, forKey: .interruptedMoves) ?? []
        pauseRequest = try c.decodeIfPresent(PauseRequest.self, forKey: .pauseRequest)
        pausePolicy = try c.decodeIfPresent([String: String].self, forKey: .pausePolicy) ?? [:]
        error = try c.decodeIfPresent(String.self, forKey: .error)
    }

    public static func decode(_ data: Data) throws -> Snapshot {
        let dec = JSONDecoder()
        dec.keyDecodingStrategy = .convertFromSnakeCase
        return try dec.decode(Snapshot.self, from: data)
    }
}

/// An agent found on the network (`mc machines`).
public struct FoundMachine: Codable, Equatable, Identifiable, Hashable, Sendable {
    public var name: String
    public var arch: String?
    public var memoryBytes: UInt64?
    public var paired: Bool
    public var address: String?
    public var id: String { name }

    public init(name: String, arch: String?, memoryBytes: UInt64?, paired: Bool, address: String?) {
        self.name = name
        self.arch = arch
        self.memoryBytes = memoryBytes
        self.paired = paired
        self.address = address
    }
}

/// A worker in this Mac's trust store (trust.json, written by `mc pair`).
public struct PairedWorker: Codable, Equatable, Identifiable, Sendable {
    public var name: String
    public var fingerprint: String
    public var address: String?
    public var id: String { fingerprint }

    public init(name: String, fingerprint: String, address: String?) {
        self.name = name
        self.fingerprint = fingerprint
        self.address = address
    }
}

public enum Format {
    /// "1.4 GB", "512 MB", like the web dashboard.
    public static func bytes(_ b: UInt64) -> String {
        let gb = Double(1 << 30)
        let v = Double(b)
        if v >= 1000 * gb {
            return String(format: "%.1f TB", v / (gb * 1024))
        }
        if v >= gb {
            return v >= 10 * gb ? String(format: "%.0f GB", v / gb) : String(format: "%.1f GB", v / gb)
        }
        return String(format: "%.0f MB", v / Double(1 << 20))
    }

    public static func duration(_ s: UInt64) -> String {
        if s >= 3600 { return "\(s / 3600)h \(s % 3600 / 60)m" }
        if s >= 60 { return "\(s / 60)m \(s % 60)s" }
        return "\(s)s"
    }
}
