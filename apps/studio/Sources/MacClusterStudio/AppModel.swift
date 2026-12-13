import Foundation
import StudioCore
import SwiftUI
import UserNotifications

/// What this Mac does in the cluster.
enum Role: String, CaseIterable, Identifiable {
    /// Sends work to a worker (the MacBook).
    case controller
    /// Runs work for other Macs (the iMac).
    case worker
    case both
    var id: String { rawValue }

    var sendsWork: Bool { self != .worker }
    var runsWork: Bool { self != .controller }

    var title: String {
        switch self {
        case .controller: return "This Mac needs help"
        case .worker: return "This Mac is the helper"
        case .both: return "Both"
        }
    }

    var subtitle: String {
        switch self {
        case .controller: return "Send dev servers, tests and builds to another Mac when memory runs out."
        case .worker: return "Run work for your other Macs. Usually the one with more memory that sits idle."
        case .both: return "Send work out and accept work from others."
        }
    }

    var symbol: String {
        switch self {
        case .controller: return "laptopcomputer"
        case .worker: return "desktopcomputer"
        case .both: return "arrow.left.arrow.right"
        }
    }
}

enum Health {
    case healthy, tight, swapping, unknown
    var title: String {
        switch self {
        case .healthy: return "Healthy"
        case .tight: return "Tight"
        case .swapping: return "Swapping"
        case .unknown: return "Starting…"
        }
    }
    var color: Color {
        switch self {
        case .healthy: return .green
        case .tight: return .orange
        case .swapping: return .red
        case .unknown: return .secondary
        }
    }
}

struct HistoryPoint: Identifiable {
    let id = UUID()
    let time: Date
    let swap: UInt64
    let offloaded: UInt64
}

@MainActor
final class AppModel: ObservableObject {
    @Published var roleRaw: String = UserDefaults.standard.string(forKey: "role") ?? "" {
        didSet { UserDefaults.standard.set(roleRaw, forKey: "role") }
    }
    @Published var onboarded: Bool = UserDefaults.standard.bool(forKey: "onboarded") {
        didSet { UserDefaults.standard.set(onboarded, forKey: "onboarded") }
    }

    @Published var snapshot = Snapshot()
    @Published var connectedToDashboard = false
    @Published var history: [HistoryPoint] = []
    @Published var swapRate: Double?
    @Published var swapAtOpen: UInt64?
    @Published var status = ClusterStatus()
    @Published var worker = WorkerAgent.Status()
    @Published var machines: [FoundMachine] = []
    @Published var scanning = false
    @Published var banner: String?
    @Published var busy: Set<UInt32> = []
    @Published var missingBinaries = false

    let server = DashboardServer()
    private var lastSwap: (date: Date, inOut: UInt64)?
    private var pollTask: Task<Void, Never>?
    private var slowTask: Task<Void, Never>?
    private var failures = 0

    var role: Role? { Role(rawValue: roleRaw) }

    var health: Health {
        guard connectedToDashboard else { return .unknown }
        if let r = swapRate, r > Double(4 << 20) { return .swapping }
        if let p = snapshot.local.pressureFreePct, p < 20 { return .tight }
        return .healthy
    }

    init() {
        missingBinaries = MC.binary("mc") == nil
        start()
    }

    func start() {
        pollTask?.cancel()
        slowTask?.cancel()
        if role?.sendsWork ?? true {
            startDashboard()
            pollTask = Task { [weak self] in
                while !Task.isCancelled {
                    await self?.poll()
                    try? await Task.sleep(nanoseconds: 2_000_000_000)
                }
            }
        } else {
            server.stop()
        }
        slowTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.refreshStatus()
                try? await Task.sleep(nanoseconds: 5_000_000_000)
            }
        }
    }

    private func startDashboard() {
        do {
            try server.start()
        } catch {
            banner = error.localizedDescription
        }
    }

    private func poll() async {
        do {
            let s = try await server.snapshot()
            failures = 0
            connectedToDashboard = true
            record(s)
            snapshot = s
        } catch {
            failures += 1
            if failures >= 3 || !server.isRunning {
                connectedToDashboard = false
                failures = 0
                startDashboard()
            }
        }
    }

    private func record(_ s: Snapshot) {
        let now = Date()
        let inOut = s.local.swappedIn + s.local.swappedOut
        if let last = lastSwap, inOut > 0, inOut >= last.inOut {
            let secs = max(1, now.timeIntervalSince(last.date))
            swapRate = Double(inOut - last.inOut) / secs
        }
        lastSwap = (now, inOut)
        if swapAtOpen == nil { swapAtOpen = s.local.swapUsed }
        history.append(HistoryPoint(time: now, swap: s.local.swapUsed, offloaded: s.worker?.offloaded ?? 0))
        if history.count > 300 { history.removeFirst(history.count - 300) }
    }

    func refreshStatus() async {
        status = await ClusterStatus.load()
        if role?.runsWork ?? false {
            worker = await WorkerAgent.status()
        }
    }

    // MARK: Actions

    func move(_ unit: ProcessUnit) async {
        await act(unit.pid) { try await self.server.move(pid: unit.pid) }
    }

    func resume(_ p: PausedProcess) async {
        await act(p.pid) { try await self.server.resume(pid: p.pid) }
    }

    func stopDaemon(_ unit: ProcessUnit) async {
        await act(unit.pid) { try await self.server.stopDaemon(pid: unit.pid) }
    }

    private func act(_ pid: UInt32, _ f: @escaping () async throws -> String) async {
        busy.insert(pid)
        defer { busy.remove(pid) }
        do {
            banner = try await f()
        } catch {
            banner = error.localizedDescription
        }
    }

    func scan() async {
        scanning = true
        defer { scanning = false }
        do {
            machines = try await MC.machines(wait: 3)
        } catch {
            banner = error.localizedDescription
        }
    }

    func pair(_ machine: FoundMachine, code: String) async throws {
        try await MC.pair(machine: machine.name, code: code)
        await refreshStatus()
        await scan()
        // Reconnect the dashboard so it picks up the new worker.
        if role?.sendsWork ?? true { startDashboard() }
    }

    func setGuard(_ on: Bool, auto: Bool) async {
        let args = on ? ["guard", "--install"] + (auto ? ["--auto"] : []) : ["guard", "--uninstall"]
        await runMC(args)
        if on { requestNotifications() }
    }

    func setShims(_ on: Bool) async {
        await runMC(["shims", on ? "install" : "uninstall"])
    }

    private func runMC(_ args: [String]) async {
        do {
            let r = try await MC.run(args, timeout: 60)
            let text = (r.stdout + r.stderr).trimmingCharacters(in: .whitespacesAndNewlines)
            banner = r.ok ? (text.split(separator: "\n").first.map(String.init) ?? "Done") : r.message
        } catch {
            banner = error.localizedDescription
        }
        await refreshStatus()
    }

    func requestNotifications() {
        // guard notifies through macOS; ask once so its alerts can show.
        guard Bundle.main.bundleIdentifier != nil else { return }
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) { _, _ in }
    }

    func setRole(_ r: Role) {
        roleRaw = r.rawValue
        start()
    }
}
