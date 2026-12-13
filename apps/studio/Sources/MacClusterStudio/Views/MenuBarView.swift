import StudioCore
import SwiftUI

struct MenuBarLabel: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        if model.role?.sendsWork ?? false {
            let off = model.snapshot.worker?.offloaded ?? 0
            Image(systemName: model.health == .swapping ? "memorychip.fill" : "memorychip")
            if off > 0 { Text(fmt(off)) }
        } else {
            Image(systemName: model.worker.running ? "server.rack" : "desktopcomputer")
        }
    }
}

struct MenuBarView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        let s = model.snapshot
        VStack(alignment: .leading, spacing: 10) {
            if model.role?.sendsWork ?? false {
                HStack {
                    Circle().fill(model.health.color).frame(width: 9, height: 9)
                    Text(model.health.title).font(.headline)
                    Spacer()
                    if let p = s.local.pressureFreePct { Text("\(p)% free").foregroundStyle(.secondary) }
                }
                KeyValue(key: "Swap", value: fmt(s.local.swapUsed), color: s.local.swapUsed > 1 << 30 ? .mcSwap : .primary)
                if let r = model.swapRate { KeyValue(key: "Swap traffic", value: "\(fmt(UInt64(r)))/s") }
                if let w = s.worker {
                    KeyValue(key: "Pool out → \(w.name)", value: fmt(w.offloaded), color: .mcRemote)
                    Text("\(w.link) · \(w.jobs.count) job\(w.jobs.count == 1 ? "" : "s")").font(.caption).foregroundStyle(.secondary)
                } else {
                    Text("Worker not connected").font(.caption).foregroundStyle(.secondary)
                }
                if let p = s.moveProgress, p.stage != "running" {
                    Divider()
                    Text(p.title).font(.callout.weight(.medium))
                    ProgressView(value: Double(p.percent ?? 10), total: 100).tint(p.stage == "failed" ? Color.red : Color.mcRemote)
                }
                if !s.paused.isEmpty {
                    Divider()
                    ForEach(s.paused) { p in
                        HStack {
                            Text("Paused: \(p.name)").font(.callout)
                            Spacer()
                            Button("Resume") { Task { await model.resume(p) } }
                        }
                    }
                }
                let movable = s.units.filter { $0.kind == .movable }.prefix(3)
                if !movable.isEmpty, s.worker != nil {
                    Divider()
                    Text("Can move").font(.caption).foregroundStyle(.secondary)
                    ForEach(Array(movable)) { u in
                        HStack {
                            Text(u.name).font(.callout).lineLimit(1)
                            Spacer()
                            Text(fmt(u.memory)).font(.caption).monospacedDigit()
                            Button(model.busy.contains(u.pid) ? "…" : "Move") { Task { await model.move(u) } }
                                .disabled(model.busy.contains(u.pid))
                        }
                    }
                }
            }
            if model.role?.runsWork ?? false {
                if model.role == .both { Divider() }
                HStack {
                    Circle().fill(model.worker.running ? Color.green : Color.secondary).frame(width: 9, height: 9)
                    Text(model.worker.running ? "Accepting work" : "Worker off").font(.headline)
                }
                if model.worker.running, let code = model.worker.pairingCode {
                    KeyValue(key: "Pairing code", value: code)
                }
            }
            Divider()
            HStack {
                Button("Open MacCluster Studio") {
                    NSApp.activate(ignoringOtherApps: true)
                    openWindow(id: "main")
                }
                Spacer()
                Button("Quit") { NSApp.terminate(nil) }
            }
        }
        .padding(14)
        .frame(width: 300)
    }
}
