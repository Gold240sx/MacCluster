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
        case .healthy: return .mcRemote
        case .tight: return .mcCompressed
        case .swapping: return .mcSwap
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
    /// Show the app in the Dock; off = menu bar only.
    @Published var showInDock: Bool = UserDefaults.standard.object(forKey: "showInDock") as? Bool ?? true {
        didSet {
            UserDefaults.standard.set(showInDock, forKey: "showInDock")
            applyDockPolicy()
        }
    }

    /// MC_STUDIO_DEMO=1: sample data, no `mc` (screenshots, UI work).
    let demo = ProcessInfo.processInfo.environment["MC_STUDIO_DEMO"] == "1"

    let server = DashboardServer()
    private var lastSwap: (date: Date, inOut: UInt64)?
    private var pollTask: Task<Void, Never>?
    private var slowTask: Task<Void, Never>?
    private var failures = 0

    var role: Role? {
        if demo { return Role(rawValue: ProcessInfo.processInfo.environment["MC_STUDIO_ROLE"] ?? "") ?? .both }
        return Role(rawValue: roleRaw)
    }

    var health: Health {
        guard connectedToDashboard else { return .unknown }
        if let r = swapRate, r > Double(4 << 20) { return .swapping }
        if let p = snapshot.local.pressureFreePct, p < 20 { return .tight }
        return .healthy
    }

    init() {
        if demo {
            loadDemo()
            return
        }
        missingBinaries = MC.binary("mc") == nil
        if Bundle.main.bundleIdentifier != nil {
            notifications = PauseNotifications(model: self)
        }
        // Our private `mc ui` goes with us. Moved jobs live in their own
        // detached movers, so quitting never touches them.
        NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: nil) { [server] _ in
            server.stop()
        }
        start()
    }

    func applyDockPolicy() {
        NSApp?.setActivationPolicy(showInDock ? .regular : .accessory)
        if !showInDock { NSApp?.activate(ignoringOtherApps: true) }
    }

    private func loadDemo() {
        let json = role == .worker ? Snapshot.demoWorkerJSON : Snapshot.demoJSON
        guard let s = try? Snapshot.decode(Data(json.utf8)) else { return }
        snapshot = s
        connectedToDashboard = true
        swapRate = role == .worker ? 0 : 9_400_000
        swapAtOpen = s.local.swapUsed + 1_300_000_000
        let now = Date()
        let offMax = Double(s.worker?.offloaded ?? s.hosting?.poolIn ?? 0)
        let swapMax = Double(s.local.swapUsed)
        var points: [HistoryPoint] = []
        for i in 0..<300 {
            let t = Double(i) / 299
            let ramp: Double = min(1, max(0, t - 0.35) * 3)
            let off = UInt64(offMax * ramp)
            let swap = UInt64(swapMax * (1.12 - 0.12 * ramp))
            let time = now.addingTimeInterval(Double(i - 299) * 2)
            points.append(HistoryPoint(time: time, swap: swap, offloaded: off))
        }
        history = points
        status.workers = [PairedWorker(name: "Michaels-iMac", fingerprint: "demo", address: "169.254.132.52:7420")]
        status.guardInstalled = true
        status.shimsInstalled = true
        machines = [FoundMachine(name: "Michaels-iMac", arch: "x86_64", memoryBytes: 128 << 30, paired: true, address: "169.254.132.52:7420")]
        worker.running = true
        worker.installed = true
        worker.pairingCode = "048215"
        worker.firewall = .allowed
        worker.xcode = .selected("26.3 (17C529)")
        nodeScan = try? Cleanup.parseScan(Cleanup.demoScanJSON)
        var r = Cleanup.Result()
        r.diskFreedBytes = 18_400_000_000
        r.snapshotsBefore = 6
        r.snapshotsAfter = 0
        r.steps = ["Released cached memory (purge)", "Flushed the DNS cache", "Thinned local Time Machine snapshots (6 → 0)"]
        cleanResult = r
        ramFreed = 1_900_000_000
    }

    func start() {
        pollTask?.cancel()
        slowTask?.cancel()
        // Every role gets the dashboard: the helper shows its own memory,
        // the work it carries and its SSD wear too.
        startDashboard()
        pollTask = Task { [weak self] in
            while !Task.isCancelled {
                await self?.poll()
                try? await Task.sleep(nanoseconds: 2_000_000_000)
            }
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
            if let req = s.pauseRequest, req.answer == nil, req.id != lastPauseAsked {
                lastPauseAsked = req.id
                announce(req)
            }
            if s.wear.smartctlMissing { await installSmartTools() }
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
        history.append(HistoryPoint(time: now, swap: s.local.swapUsed, offloaded: s.worker?.offloaded ?? s.hosting?.poolIn ?? 0))
        if history.count > 300 { history.removeFirst(history.count - 300) }
    }

    @Published var smartTools: SmartToolsState = .unknown
    enum SmartToolsState: Equatable { case unknown, installing, installed, noHomebrew, failed(String) }

    /// SSD wear needs smartctl until mc reads SMART natively. Install it
    /// once through Homebrew, without asking, as Michael requested.
    func installSmartTools() async {
        guard smartTools == .unknown else { return }
        let brew = ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"].first { FileManager.default.isExecutableFile(atPath: $0) }
        guard let brew else { smartTools = .noHomebrew; return }
        smartTools = .installing
        do {
            let r = try await MC.runAsync(brew, ["install", "--quiet", "smartmontools"], timeout: 900)
            smartTools = r.ok ? .installed : .failed(r.message)
        } catch {
            smartTools = .failed(error.localizedDescription)
        }
    }

    func refreshStatus() async {
        if demo { return }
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

    // MARK: Guard's pause questions

    private var lastPauseAsked: String?
    private var notifications: PauseNotifications?

    /// A banner with the four answers, plus a Dock bounce.
    private func announce(_ r: PauseRequest) {
        _ = NSApp?.requestUserAttention(.criticalRequest)
        notifications?.post(r)
    }

    func answerPause(_ id: String, _ choice: String) async {
        do {
            banner = try await server.pauseAnswer(id: id, choice: choice)
            if let s = try? await server.snapshot() { snapshot = s }
        } catch {
            banner = error.localizedDescription
        }
        notifications?.clear(id)
    }

    func setPausePolicy(_ name: String, _ policy: String) async {
        do {
            banner = try await server.setPausePolicy(name: name, policy: policy)
            if let s = try? await server.snapshot() { snapshot = s }
        } catch {
            banner = error.localizedDescription
        }
    }

    // MARK: Cleanup

    @Published var cleanOptions = Cleanup.Options()
    @Published var cleaning = false
    @Published var cleanResult: Cleanup.Result?
    @Published var ramFreed: UInt64?
    @Published var nodeScan: Cleanup.Scan?
    @Published var scanningNodeModules = false
    @Published var deletingNodeModules = false

    func cleanUp() async {
        cleaning = true
        defer { cleaning = false }
        let freeBefore = snapshot.local.free
        do {
            cleanResult = try await Cleanup.run(cleanOptions)
            try? await Task.sleep(nanoseconds: 3_000_000_000)
            if let s = try? await server.snapshot() { snapshot = s }
            ramFreed = snapshot.local.free > freeBefore ? snapshot.local.free - freeBefore : 0
            banner = "Cleaned up: \(fmt(ramFreed ?? 0)) memory released, \(fmt(UInt64(cleanResult?.diskFreedBytes ?? 0))) disk freed."
        } catch {
            banner = error.localizedDescription
        }
    }

    func scanNodeModules() async {
        scanningNodeModules = true
        defer { scanningNodeModules = false }
        if demo { nodeScan = try? Cleanup.parseScan(Cleanup.demoScanJSON); return }
        do { nodeScan = try await Cleanup.scanNodeModules() } catch { banner = error.localizedDescription }
    }

    func deleteNodeModules(_ paths: [String]) async {
        deletingNodeModules = true
        defer { deletingNodeModules = false }
        do {
            let r = try await Cleanup.delete(paths)
            var msg = "Deleted \(r.deleted.count) node_modules folder\(r.deleted.count == 1 ? "" : "s"), freed \(fmt(r.freedBytes))."
            if !r.refused.isEmpty { msg += " Skipped \(r.refused.count): \(r.refused.map(\.reason).joined(separator: "; "))." }
            banner = msg
            await scanNodeModules()
        } catch {
            banner = error.localizedDescription
        }
    }

    func restartHere(_ m: InterruptedMove) async {
        await act(m.mover) { try await self.server.restartHere(mover: m.mover) }
    }

    func dismissMove(_ m: InterruptedMove) async {
        await act(m.mover) { try await self.server.dismissMove(mover: m.mover) }
    }

    func kill(_ unit: ProcessUnit, force: Bool) async {
        await act(unit.pid) { try await self.server.kill(pid: unit.pid, force: force) }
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

/// Guard's "pause this?" question as a notification with answer buttons,
/// so it can be answered while Studio is in the background.
final class PauseNotifications: NSObject, UNUserNotificationCenterDelegate {
    weak var model: AppModel?
    static let category = "MC_PAUSE"
    static let choices: [(id: String, title: String)] = [
        ("once", "Pause just this once"),
        ("always", "Always auto-pause"),
        ("never", "Don't auto-pause this app"),
        ("skip", "Not now"),
    ]

    init(model: AppModel) {
        self.model = model
        super.init()
        let c = UNUserNotificationCenter.current()
        c.delegate = self
        let actions = Self.choices.map {
            UNNotificationAction(identifier: $0.id, title: $0.title, options: $0.id == "skip" ? [] : [.destructive])
        }
        c.setNotificationCategories([UNNotificationCategory(identifier: Self.category, actions: actions, intentIdentifiers: [])])
        c.requestAuthorization(options: [.alert, .sound]) { _, _ in }
    }

    func post(_ r: PauseRequest) {
        let content = UNMutableNotificationContent()
        content.title = "Pause \(r.name)?"
        content.body = "It's using \(Format.bytes(r.memory)) and growing \(Format.bytes(r.growthPerMin))/min: \(r.reason). Paused apps freeze but lose nothing."
        content.sound = .default
        content.categoryIdentifier = Self.category
        content.userInfo = ["id": r.id]
        UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "pause-\(r.id)", content: content, trigger: nil))
    }

    func clear(_ id: String) {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: ["pause-\(id)"])
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification,
                                withCompletionHandler completionHandler: @escaping (UNNotificationPresentationOptions) -> Void) {
        completionHandler([.banner, .sound])
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
                                withCompletionHandler completionHandler: @escaping () -> Void) {
        let id = response.notification.request.content.userInfo["id"] as? String
        let choice = response.actionIdentifier
        if let id, Self.choices.contains(where: { $0.id == choice }) {
            Task { @MainActor in await self.model?.answerPause(id, choice) }
        } else {
            // Clicked the banner itself: bring Studio forward to answer there.
            Task { @MainActor in NSApp.activate(ignoringOtherApps: true) }
        }
        completionHandler()
    }
}
