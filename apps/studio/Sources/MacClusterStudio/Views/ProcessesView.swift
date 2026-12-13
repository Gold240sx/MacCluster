import StudioCore
import SwiftUI

/// What's using this Mac's memory and what can move (log sections 4, 18, 20).
struct ProcessesView: View {
    @EnvironmentObject var model: AppModel
    @State private var confirmMove: ProcessUnit?

    var body: some View {
        let s = model.snapshot
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading) {
                    Text("Memory & Moves").font(.largeTitle.weight(.semibold))
                    Text("Footprint per app, including compressed and swapped memory. Dev servers and test runs can move to \(s.worker?.name ?? "your worker").")
                        .foregroundStyle(.secondary)
                }
                if !s.paused.isEmpty { pausedCard(s.paused) }
                if let m = s.lastMove {
                    Card(title: "Last move") {
                        Text(m).font(.callout).textSelection(.enabled)
                        if !s.moveTail.isEmpty {
                            Text(s.moveTail.joined(separator: "\n"))
                                .font(.caption.monospaced())
                                .foregroundStyle(.secondary)
                                .textSelection(.enabled)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .padding(8)
                                .background(Color.black.opacity(0.15), in: RoundedRectangle(cornerRadius: 6))
                        }
                    }
                }
                Card(title: "Using memory on \(s.localName)") {
                    if s.units.isEmpty {
                        Text("Reading processes…").foregroundStyle(.secondary)
                    }
                    ForEach(s.units) { u in
                        UnitRow(unit: u, workerName: s.worker?.name, busy: model.busy.contains(u.pid),
                                canMove: s.worker != nil,
                                move: { confirmMove = u },
                                stop: { Task { await model.stopDaemon(u) } })
                        Divider()
                    }
                }
            }
            .padding(20)
        }
        .confirmationDialog("Move \(confirmMove?.name ?? "") to \(s.worker?.name ?? "the worker")?",
                            isPresented: Binding(get: { confirmMove != nil }, set: { if !$0 { confirmMove = nil } }),
                            presenting: confirmMove) { u in
            Button("Move to \(s.worker?.name ?? "worker")") { Task { await model.move(u) } }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("It stops here and restarts on the worker with your current files. Its ports stay on localhost. If the move fails, it restarts on this Mac.")
        }
    }

    private func pausedCard(_ paused: [PausedProcess]) -> some View {
        Card(title: "Paused by guard", subtitle: "frozen, nothing lost") {
            ForEach(paused) { p in
                HStack {
                    Image(systemName: "pause.circle.fill").foregroundStyle(.orange)
                    VStack(alignment: .leading) {
                        Text(p.name).font(.callout.weight(.medium))
                        Text("\(fmt(p.memory)) · paused \(Format.duration(UInt64(Date().timeIntervalSince1970) - min(p.at, UInt64(Date().timeIntervalSince1970)))) ago")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    Button(model.busy.contains(p.pid) ? "Resuming…" : "Resume") {
                        Task { await model.resume(p) }
                    }
                    .disabled(model.busy.contains(p.pid))
                }
            }
        }
    }
}

struct UnitRow: View {
    let unit: ProcessUnit
    let workerName: String?
    let busy: Bool
    let canMove: Bool
    let move: () -> Void
    let stop: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            Image(systemName: icon).foregroundStyle(color).frame(width: 20)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(unit.name).font(.callout.weight(.medium))
                    if unit.processes > 1 { Chip(text: "\(unit.processes) processes") }
                    kindChip
                }
                if !unit.hint.isEmpty {
                    Text(unit.hint).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                }
                Text(unit.detail).font(.caption2.monospaced()).foregroundStyle(.tertiary)
                    .lineLimit(1).truncationMode(.middle).help(unit.detail)
            }
            Spacer()
            Text(fmt(unit.memory)).font(.callout.monospacedDigit()).frame(width: 72, alignment: .trailing)
            action.frame(width: 130, alignment: .trailing)
        }
        .padding(.vertical, 2)
    }

    @ViewBuilder private var action: some View {
        switch unit.kind {
        case .movable:
            Button(busy ? "Moving…" : "Move to \(workerName ?? "worker")", action: move)
                .buttonStyle(.borderedProminent).tint(.mcRemote)
                .disabled(busy || !canMove)
                .help(canMove ? "Stop it here and restart it on the worker" : "Pair a worker first")
        case .stoppable:
            Button(busy ? "Stopping…" : "Stop", action: stop)
                .disabled(busy)
                .help("Idle build daemon. The next build starts a new one.")
        default:
            EmptyView()
        }
    }

    @ViewBuilder private var kindChip: some View {
        switch unit.kind {
        case .movable: Chip(text: "can move", color: .mcRemote)
        case .restartable: Chip(text: "restart frees it", color: .orange)
        case .stoppable: Chip(text: "idle, can stop", color: .orange)
        default: EmptyView()
        }
    }

    private var icon: String {
        switch unit.kind {
        case .movable: return "arrow.right.circle"
        case .stoppable: return "stop.circle"
        case .restartable: return "arrow.clockwise.circle"
        default: return unit.isApp ? "macwindow" : "gearshape"
        }
    }

    private var color: Color {
        switch unit.kind {
        case .movable: return .mcRemote
        case .stoppable, .restartable: return .orange
        default: return .secondary
        }
    }
}
