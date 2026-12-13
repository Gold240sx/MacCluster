import StudioCore
import SwiftUI

/// What's using this Mac's memory, what can move, what's running twice,
/// and a kill switch for each (log sections 4, 18, 20).
struct ProcessesView: View {
    @EnvironmentObject var model: AppModel
    @State private var confirmMove: ProcessUnit?
    @State private var confirmKill: ProcessUnit?
    @State private var filter: Filter = .all

    enum Filter: String, CaseIterable, Identifiable {
        case all = "All", movable = "Can move", duplicates = "Running twice", apps = "Apps"
        var id: String { rawValue }
    }

    var body: some View {
        let s = model.snapshot
        let dups = s.units.duplicateGroups
        let maxMem = s.units.map(\.memory).max() ?? 1
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                PageHeader(title: "Memory & Moves",
                           subtitle: "Footprint per app, including compressed and swapped memory.",
                           symbol: "list.bullet.rectangle.portrait")
                PauseRequestCard()
                InterruptedMovesCard()
                ShimsHint()
                summary(s, dups)
                if !s.paused.isEmpty { pausedCard(s.paused) }
                if !dups.isEmpty { duplicatesCard(dups) }
                if let m = s.lastMove { lastMoveCard(m, s.moveTail) }

                Picker("", selection: $filter) {
                    ForEach(Filter.allCases) { Text($0.rawValue).tag($0) }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .frame(maxWidth: 460)

                VStack(spacing: 8) {
                    if s.units.isEmpty {
                        Text("Reading processes…").foregroundStyle(.secondary).padding()
                    }
                    ForEach(filtered(s.units, dups)) { u in
                        UnitRow(unit: u,
                                duplicates: max(dups[u.duplicateKey]?.count ?? 1, Int(u.instances ?? 1)),
                                maxMemory: maxMem,
                                workerName: s.worker?.name,
                                busy: model.busy.contains(u.pid),
                                canMove: s.worker != nil,
                                move: { confirmMove = u },
                                stop: { Task { await model.stopDaemon(u) } },
                                kill: { confirmKill = u })
                    }
                }
            }
            .padding(24)
        }
        .confirmationDialog("Move \(confirmMove?.name ?? "") to \(s.worker?.name ?? "the worker")?",
                            isPresented: Binding(get: { confirmMove != nil }, set: { if !$0 { confirmMove = nil } }),
                            presenting: confirmMove) { u in
            Button("Move to \(s.worker?.name ?? "worker")") { Task { await model.move(u) } }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("It stops here and restarts on the worker with your current files. Its ports stay on localhost. If the move fails, it restarts on this Mac.")
        }
        .confirmationDialog(killTitle(confirmKill),
                            isPresented: Binding(get: { confirmKill != nil }, set: { if !$0 { confirmKill = nil } }),
                            presenting: confirmKill) { u in
            Button(u.isGUIApp ? "Quit \(u.name)" : "End Process", role: .destructive) {
                Task { await model.kill(u, force: false) }
            }
            Button("Force Quit", role: .destructive) { Task { await model.kill(u, force: true) } }
            Button("Cancel", role: .cancel) {}
        } message: { u in
            Text(killMessage(u))
        }
    }

    private func filtered(_ units: [ProcessUnit], _ dups: [String: [ProcessUnit]]) -> [ProcessUnit] {
        switch filter {
        case .all: return units
        case .movable: return units.filter { $0.kind == .movable }
        case .duplicates: return units.filter { dups[$0.duplicateKey] != nil }
        case .apps: return units.filter(\.isGUIApp)
        }
    }

    private func killTitle(_ u: ProcessUnit?) -> String {
        guard let u else { return "" }
        return u.isGUIApp ? "Quit \(u.name)?" : "End \(u.name)?"
    }

    private func killMessage(_ u: ProcessUnit) -> String {
        let n = u.processes > 1 ? " and its \(u.processes - 1) helper processes" : ""
        if u.isGUIApp {
            return "This ends \(u.name)\(n). Unsaved work in it will be lost. If you can, save first or quit it from the app itself. Force Quit skips the app's own clean-up."
        }
        return "This ends \(u.name)\(n) (\(fmt(u.memory))). Whatever started it may restart it. Force Quit is for processes that don't respond."
    }

    private func summary(_ s: Snapshot, _ dups: [String: [ProcessUnit]]) -> some View {
        let movable = s.units.filter { $0.kind == .movable }.reduce(UInt64(0)) { $0 + $1.memory }
        let stoppable = s.units.filter { $0.kind == .stoppable }.reduce(UInt64(0)) { $0 + $1.memory }
        // Memory in the extra copies (all but the biggest of each group).
        let extra = dups.values.reduce(UInt64(0)) { acc, g in
            acc + g.map(\.memory).reduce(0, +) - (g.map(\.memory).max() ?? 0)
        }
        return LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 12), count: 4), spacing: 12) {
            StatTile(label: "Tracked", value: fmt(s.units.reduce(0) { $0 + $1.memory }),
                     detail: "\(s.units.count) apps and processes", symbol: "memorychip")
            StatTile(label: "Can move", value: fmt(movable), detail: "dev servers and test runs",
                     color: .mcRemote, symbol: "arrow.right.circle")
            StatTile(label: "Running twice", value: fmt(extra),
                     detail: dups.isEmpty ? "no duplicates" : "in extra copies of \(dups.count) thing\(dups.count == 1 ? "" : "s")",
                     color: dups.isEmpty ? .primary : .mcAccent, symbol: "square.on.square")
            StatTile(label: "Idle daemons", value: fmt(stoppable), detail: "safe to stop",
                     color: stoppable > 0 ? .mcCompressed : .primary, symbol: "moon.zzz")
        }
    }

    private func duplicatesCard(_ dups: [String: [ProcessUnit]]) -> some View {
        Card(title: "Running more than once", subtitle: "often one copy per editor or agent window", accent: .mcAccent) {
            ForEach(dups.keys.sorted(), id: \.self) { key in
                let g = dups[key]!
                HStack {
                    Chip(text: "×\(g.count)", color: .mcAccent, symbol: "square.on.square")
                    Text(g[0].name.components(separatedBy: " (from ").first ?? g[0].name)
                        .font(.callout.weight(.medium)).lineLimit(1)
                    Spacer()
                    Text(fmt(g.reduce(0) { $0 + $1.memory })).font(.callout).monospacedDigit().foregroundStyle(.secondary)
                }
            }
            Text("Close windows you don't need, or end the extra copies below.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    private func lastMoveCard(_ m: String, _ tail: [String]) -> some View {
        Card(title: "Last move", accent: .mcRemote) {
            Text(m).font(.callout).textSelection(.enabled)
            if !tail.isEmpty {
                Text(tail.joined(separator: "\n"))
                    .font(.caption.monospaced())
                    .foregroundStyle(.secondary)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
                    .background(Color.black.opacity(0.3), in: RoundedRectangle(cornerRadius: 8))
            }
        }
    }

    private func pausedCard(_ paused: [PausedProcess]) -> some View {
        Card(title: "Paused by guard", subtitle: "frozen, nothing lost", accent: .mcCompressed) {
            ForEach(paused) { p in
                HStack {
                    Image(systemName: "pause.circle.fill").font(.title3).foregroundStyle(Color.mcCompressed)
                    VStack(alignment: .leading) {
                        Text(p.name).font(.callout.weight(.medium))
                        Text("\(fmt(p.memory)) · paused \(ago(p.at)) ago").font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button(model.busy.contains(p.pid) ? "Resuming…" : "Resume") { Task { await model.resume(p) } }
                        .buttonStyle(.borderedProminent).tint(Color.mcCompressed)
                        .disabled(model.busy.contains(p.pid))
                }
            }
        }
    }

    private func ago(_ at: UInt64) -> String {
        let now = UInt64(Date().timeIntervalSince1970)
        return Format.duration(now - min(at, now))
    }
}

struct UnitRow: View {
    let unit: ProcessUnit
    let duplicates: Int
    let maxMemory: UInt64
    let workerName: String?
    let busy: Bool
    let canMove: Bool
    let move: () -> Void
    let stop: () -> Void
    let kill: () -> Void
    @State private var hover = false

    var body: some View {
        HStack(alignment: .center, spacing: 14) {
            Image(systemName: icon)
                .font(.system(size: 17, weight: .semibold))
                .foregroundStyle(color)
                .frame(width: 36, height: 36)
                .background(color.opacity(0.14), in: RoundedRectangle(cornerRadius: 9))
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(unit.name).font(.callout.weight(.semibold)).lineLimit(1)
                    if duplicates > 1 { Chip(text: "×\(duplicates) running", color: .mcAccent, symbol: "square.on.square") }
                    kindChip
                    if unit.processes > 1 { Chip(text: "\(unit.processes) processes") }
                }
                if !unit.hint.isEmpty {
                    Text(unit.hint).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                LevelBar(value: unit.memory, total: maxMemory, color: color == .secondary ? Color.mcLocal : color, height: 10)
                    .frame(maxWidth: 360)
            }
            Spacer(minLength: 12)
            Text(fmt(unit.memory)).font(.system(.body, design: .rounded).weight(.semibold)).monospacedDigit()
                .frame(width: 76, alignment: .trailing)
            action.frame(width: 150, alignment: .trailing)
            Button(action: kill) {
                Image(systemName: "xmark.circle.fill").font(.title3)
                    .foregroundStyle(hover ? Color.mcSwap : Color.secondary.opacity(0.6))
            }
            .buttonStyle(.plain)
            .disabled(busy)
            .help(unit.isGUIApp ? "Quit \(unit.name)" : "End this process")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .glassCard(highlight: duplicates > 1 ? .mcAccent : nil)
        .onHover { hover = $0 }
        .help(unit.detail)
    }

    @ViewBuilder private var action: some View {
        switch unit.kind {
        case .movable:
            Button {
                move()
            } label: {
                Label(busy ? "Moving…" : "Move to \(shortName(workerName))", systemImage: "arrow.right")
                    .lineLimit(1)
            }
            .buttonStyle(.borderedProminent).tint(Color.mcRemote)
            .disabled(busy || !canMove)
            .help(canMove ? "Stop it here and restart it on the worker" : "Pair a worker first")
        case .stoppable:
            Button(busy ? "Stopping…" : "Stop daemon", action: stop)
                .buttonStyle(.bordered)
                .disabled(busy)
                .help("Idle build daemon. The next build starts a new one.")
        default:
            EmptyView()
        }
    }

    @ViewBuilder private var kindChip: some View {
        switch unit.kind {
        case .movable: Chip(text: "can move", color: .mcRemote)
        case .restartable: Chip(text: "restart frees it", color: .mcCompressed)
        case .stoppable: Chip(text: "idle", color: .mcCompressed)
        default: EmptyView()
        }
    }

    private var icon: String {
        switch unit.kind {
        case .movable: return "bolt.horizontal.fill"
        case .stoppable: return "moon.zzz.fill"
        case .restartable: return "arrow.clockwise"
        default: return unit.isGUIApp ? "macwindow" : "terminal.fill"
        }
    }

    private var color: Color {
        switch unit.kind {
        case .movable: return .mcRemote
        case .stoppable, .restartable: return .mcCompressed
        default: return unit.isGUIApp ? .mcLocal : .secondary
        }
    }
}
