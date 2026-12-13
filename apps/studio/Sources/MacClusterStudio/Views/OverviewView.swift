import Charts
import StudioCore
import SwiftUI

struct OverviewView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        let s = model.snapshot
        let w = s.worker
        let off = w?.offloaded ?? 0
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                header(s)
                if let e = s.error, w == nil {
                    Label(e.contains("no paired") ? "No worker paired yet. Pair one in Macs & Pairing." : e,
                          systemImage: "exclamationmark.triangle").foregroundStyle(.orange).font(.callout)
                        .textSelection(.enabled)
                }
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 12), count: 4), spacing: 12) {
                    StatTile(label: "Health", value: model.health.title, detail: healthDetail, color: model.health.color)
                    StatTile(label: "Pool out", value: fmt(off),
                             detail: "Memory \(w?.name ?? "the worker") carries for \(s.localName)", color: .mcRemote)
                    StatTile(label: "Pool in use", value: fmt(s.local.used + (w?.memory.used ?? 0)),
                             detail: "of \(fmt(s.local.total + (w?.memory.total ?? 0))) across \(w == nil ? 1 : 2) Mac\(w == nil ? "" : "s")")
                    StatTile(label: "Swap", value: fmt(s.local.swapUsed), detail: swapDetail,
                             color: s.local.swapUsed > 1 << 30 ? .mcSwap : .primary)
                }
                HStack(alignment: .top, spacing: 12) {
                    MachineMemoryCard(title: s.localName.isEmpty ? "This Mac" : s.localName, memory: s.local,
                                      extra: [("Own load (used + pool out)", fmt(s.local.used + off), Color.primary)])
                    MachineMemoryCard(title: w?.name ?? "Worker", memory: w?.memory,
                                      extra: w.map { [("Carrying for \(s.localName)", fmt($0.offloaded), Color.mcRemote),
                                                      ("Pool in (all Macs)", fmt($0.poolIn), Color.mcRemote)] } ?? [],
                                      chips: w?.info?.labels ?? [])
                }
                CompareTable(s: s)
                Card(title: "Last 10 minutes", subtitle: "swap on this Mac vs memory carried by the worker") {
                    HistoryChart(points: model.history)
                }
                if let w, !w.jobs.isEmpty { JobsCard(worker: w) }
            }
            .padding(20)
        }
    }

    private func header(_ s: Snapshot) -> some View {
        HStack {
            VStack(alignment: .leading) {
                Text("Overview").font(.largeTitle.weight(.semibold))
                if let w = s.worker {
                    Text("Connected to \(w.name) over \(w.link) · \(w.address)").foregroundStyle(.secondary)
                } else {
                    Text(model.connectedToDashboard ? "Worker not connected" : "Starting…").foregroundStyle(.secondary)
                }
            }
            Spacer()
        }
    }

    private var healthDetail: String {
        var parts: [String] = []
        if let p = model.snapshot.local.pressureFreePct { parts.append("\(p)% memory free") }
        if let r = model.swapRate { parts.append("swap traffic \(fmt(UInt64(r)))/s") }
        return parts.joined(separator: " · ")
    }

    /// Swap *used* lags: macOS leaves old pages parked until they're touched.
    private var swapDetail: String {
        let now = model.snapshot.local.swapUsed
        guard let start = model.swapAtOpen else { return "" }
        let d = Int64(now) - Int64(start)
        if abs(d) < 64 << 20 {
            return (model.swapRate ?? 0) > Double(4 << 20) ? "parked in swap" : "old pages; clears as apps touch them or restart"
        }
        return "\(d < 0 ? "↓" : "↑") \(fmt(UInt64(abs(d)))) since opened"
    }
}

struct CompareTable: View {
    let s: Snapshot

    var body: some View {
        let L = s.local, W = s.worker?.memory
        let wn = s.worker?.name ?? "Worker"
        Card(title: "Side by side") {
            Grid(alignment: .trailing, horizontalSpacing: 24, verticalSpacing: 6) {
                GridRow {
                    Text("").gridColumnAlignment(.leading)
                    Text(s.localName).bold().lineLimit(1).truncationMode(.middle).frame(maxWidth: 220, alignment: .trailing)
                    Text(wn).bold().lineLimit(1)
                    Text("Pool total").bold()
                }
                Divider()
                row("Physical memory", L.total, W?.total)
                row("Used", L.used, W?.used)
                row("Cached files", L.cached, W?.cached)
                row("Free", L.free, W?.free)
                row("Swap used", L.swapUsed, W?.swapUsed)
                GridRow {
                    Text("Pool in (holding for other Macs)").foregroundStyle(.secondary)
                    Text("0 MB")
                    Text(s.worker.map { fmt($0.poolIn) } ?? "–").foregroundStyle(Color.mcRemote)
                    Text("")
                }
                GridRow {
                    Text("Pool out (held by other Macs)").foregroundStyle(.secondary)
                    Text(fmt(s.worker?.offloaded ?? 0)).foregroundStyle(Color.mcRemote)
                    Text(s.worker == nil ? "–" : "0 MB")
                    Text("")
                }
                GridRow {
                    Text("Own load").bold()
                    Text(fmt(L.used + (s.worker?.offloaded ?? 0))).bold()
                    Text(s.worker.map { fmt($0.memory.used > $0.poolIn ? $0.memory.used - $0.poolIn : 0) } ?? "–").bold()
                    Text("")
                }
            }
            .font(.callout.monospacedDigit())
        }
    }

    private func row(_ label: String, _ a: UInt64, _ b: UInt64?) -> some View {
        GridRow {
            Text(label).foregroundStyle(.secondary)
            Text(fmt(a))
            Text(b.map(fmt) ?? "–")
            Text(b.map { fmt(a + $0) } ?? "–")
        }
    }
}

struct HistoryChart: View {
    let points: [HistoryPoint]

    var body: some View {
        if points.count < 2 {
            Text("Collecting…").foregroundStyle(.secondary).frame(height: 160)
        } else {
            Chart {
                ForEach(points) { p in
                    AreaMark(x: .value("Time", p.time), y: .value("GB", gb(p.offloaded)))
                        .foregroundStyle(Color.mcRemote.opacity(0.25))
                        .interpolationMethod(.monotone)
                    LineMark(x: .value("Time", p.time), y: .value("GB", gb(p.offloaded)),
                             series: .value("Series", "Carried by worker"))
                        .foregroundStyle(Color.mcRemote)
                        .interpolationMethod(.monotone)
                    LineMark(x: .value("Time", p.time), y: .value("GB", gb(p.swap)),
                             series: .value("Series", "Swap on this Mac"))
                        .foregroundStyle(Color.mcSwap)
                        .interpolationMethod(.monotone)
                }
            }
            .chartYAxisLabel("GB")
            .frame(height: 180)
            Legend(items: [("Swap on this Mac", Color.mcSwap), ("Carried by worker", Color.mcRemote)])
        }
    }

    private func gb(_ b: UInt64) -> Double { Double(b) / Double(1 << 30) }
}

struct JobsCard: View {
    let worker: WorkerView

    var body: some View {
        Card(title: "Jobs on \(worker.name)") {
            ForEach(worker.jobs) { j in
                HStack {
                    VStack(alignment: .leading) {
                        Text(j.program).font(.callout.weight(.medium))
                        Text("from \(j.client)\(j.workspace.map { " · \($0)" } ?? "") · \(j.processes) processes")
                            .font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                    }
                    Spacer()
                    Text(Format.duration(j.runningSecs)).font(.caption).foregroundStyle(.secondary)
                    Text(fmt(j.memory)).monospacedDigit().frame(width: 70, alignment: .trailing)
                }
                Divider()
            }
        }
    }
}
