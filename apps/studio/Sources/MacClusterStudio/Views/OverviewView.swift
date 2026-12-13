import Charts
import StudioCore
import SwiftUI

struct OverviewView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        if model.role == .worker {
            HelperOverview()
        } else {
            controller
        }
    }

    @ViewBuilder private var controller: some View {
        let s = model.snapshot
        let w = s.worker
        let off = w?.offloaded ?? 0
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                PageHeader(title: "Overview", subtitle: subtitle(s), symbol: "gauge.with.dots.needle.67percent")
                if let e = s.error, w == nil {
                    Label(e.contains("no paired") ? "No worker paired yet. Pair one in Macs & Pairing." : e,
                          systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(Color.mcCompressed).font(.callout).textSelection(.enabled)
                }
                PauseRequestCard()
                InterruptedMovesCard()
                ShimsHint()
                PoolHero(snapshot: s)
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 12), count: 4), spacing: 12) {
                    StatTile(label: "Health", value: model.health.title, detail: healthDetail,
                             color: model.health.color, symbol: "heart.text.square")
                    StatTile(label: "Pool out", value: fmt(off),
                             detail: "carried by \(w?.name ?? "the worker")", color: .mcRemote, symbol: "arrow.up.right.circle")
                    StatTile(label: "Pool in use", value: fmt(s.local.used + (w?.memory.used ?? 0)),
                             detail: "of \(fmt(s.local.total + (w?.memory.total ?? 0))) across \(w == nil ? 1 : 2) Mac\(w == nil ? "" : "s")",
                             symbol: "square.stack.3d.up")
                    StatTile(label: "Swap", value: fmt(s.local.swapUsed), detail: swapDetail,
                             color: s.local.swapUsed > 1 << 30 ? .mcSwap : .primary, symbol: "arrow.left.arrow.right")
                }
                HStack(alignment: .top, spacing: 12) {
                    MachineMemoryCard(title: s.localName.isEmpty ? "This Mac" : s.localName, symbol: "laptopcomputer",
                                      memory: s.local, tint: .mcLocal,
                                      extra: [("Own load (used + pool out)", fmt(s.local.used + off), Color.primary)])
                    MachineMemoryCard(title: w?.name ?? "Worker", symbol: "desktopcomputer", memory: w?.memory, tint: .mcRemote,
                                      extra: w.map { [("Carrying for \(s.localName)", fmt($0.offloaded), Color.mcRemote),
                                                      ("Pool in (all Macs)", fmt($0.poolIn), Color.mcRemote)] } ?? [],
                                      chips: w?.info?.labels ?? [])
                }
                Card(title: "Last 10 minutes", subtitle: "swap on this Mac vs memory carried by the worker") {
                    HistoryChart(points: model.history)
                }
                if let w, !w.jobs.isEmpty { JobsCard(worker: w) }
                CompareTable(s: s)
            }
            .padding(24)
        }
    }

    private func subtitle(_ s: Snapshot) -> String {
        if let w = s.worker { return "Connected to \(w.name) over \(w.link)" }
        return model.connectedToDashboard ? "Worker not connected" : "Starting…"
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
            return (model.swapRate ?? 0) > Double(4 << 20) ? "parked in swap" : "old pages; clear as apps touch them"
        }
        return "\(d < 0 ? "↓" : "↑") \(fmt(UInt64(abs(d)))) since opened"
    }
}

/// The two Macs as one pool: this Mac → link → worker, bars to scale.
struct PoolHero: View {
    let snapshot: Snapshot

    var body: some View {
        let L = snapshot.local
        let W = snapshot.worker
        let total = Double(L.total + (W?.memory.total ?? 0))
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .center, spacing: 0) {
                node(name: snapshot.localName, symbol: "laptopcomputer", color: .mcLocal,
                     line: "\(fmt(L.used)) of \(fmt(L.total)) used")
                link(W)
                node(name: W?.name ?? "No worker", symbol: "desktopcomputer", color: W == nil ? .secondary : .mcRemote,
                     line: W.map { "\(fmt($0.memory.used)) of \(fmt($0.memory.total)) used" } ?? "pair one to share memory")
            }
            GeometryReader { g in
                HStack(alignment: .top, spacing: 6) {
                    VStack(alignment: .leading, spacing: 5) {
                        MemoryBar(m: L, height: 26)
                        Text(snapshot.localName).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                    }
                    .frame(width: max(80, g.size.width * CGFloat(Double(L.total) / max(total, 1)) - 3))
                    if let W {
                        VStack(alignment: .leading, spacing: 5) {
                            SegmentBar(segments: [(W.offloaded, Color.mcRemote),
                                                  (W.memory.used > W.offloaded ? W.memory.used - W.offloaded : 0, Color.white.opacity(0.3)),
                                                  (W.memory.cached, Color.mcCache)],
                                       total: W.memory.total, height: 26)
                            Text("\(W.name): \(fmt(W.offloaded)) of it is your work").font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                        }
                    }
                }
            }
            .frame(height: 48)
        }
        .padding(20)
        .background(
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .fill(LinearGradient(colors: [Color.mcRemote.opacity(0.10), Color.mcLocal.opacity(0.08)],
                                     startPoint: .topLeading, endPoint: .bottomTrailing))
        )
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).stroke(Color.mcStroke))
    }

    private func node(name: String, symbol: String, color: Color, line: String) -> some View {
        HStack(spacing: 12) {
            Image(systemName: symbol).font(.system(size: 26)).foregroundStyle(color)
                .frame(width: 58, height: 58)
                .background(Circle().fill(color.opacity(0.13)))
                .overlay(Circle().stroke(color.opacity(0.35)))
            VStack(alignment: .leading, spacing: 2) {
                Text(name).font(.system(.headline, design: .rounded)).lineLimit(1).truncationMode(.middle)
                Text(line).font(.caption).foregroundStyle(.secondary).monospacedDigit()
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func link(_ w: WorkerView?) -> some View {
        let c = w == nil ? Color.gray : Color.mcRemote
        return VStack(spacing: 6) {
            HStack(spacing: 0) {
                Rectangle().fill(LinearGradient(colors: [Color.mcLocal, c], startPoint: .leading, endPoint: .trailing))
                    .frame(height: 2)
                Image(systemName: "chevron.right").font(.caption.weight(.bold)).foregroundStyle(c)
            }
            .frame(width: 150)
            if let w {
                Chip(text: "\(fmt(w.offloaded)) out", color: .mcRemote, symbol: "arrow.up.right")
                Text(w.link).font(.caption2).foregroundStyle(.secondary)
            } else {
                Chip(text: "not connected", color: .secondary)
            }
        }
        .padding(.horizontal, 12)
    }
}

struct CompareTable: View {
    let s: Snapshot

    var body: some View {
        let L = s.local, W = s.worker?.memory
        let wn = s.worker?.name ?? "Worker"
        Card(title: "Side by side") {
            Grid(alignment: .trailing, horizontalSpacing: 24, verticalSpacing: 7) {
                GridRow {
                    Text("").gridColumnAlignment(.leading)
                    Text(s.localName).bold().lineLimit(1).truncationMode(.middle).frame(maxWidth: 220, alignment: .trailing)
                    Text(wn).bold().lineLimit(1)
                    Text("Pool total").bold()
                }
                Divider().opacity(0.4)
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
    var swapLabel = "Swap on this Mac"
    var carriedLabel = "Carried by worker"

    var body: some View {
        if points.count < 2 {
            Text("Collecting…").foregroundStyle(.secondary).frame(height: 180)
        } else {
            Chart {
                ForEach(points) { p in
                    AreaMark(x: .value("Time", p.time), y: .value("GB", gb(p.offloaded)))
                        .foregroundStyle(LinearGradient(colors: [Color.mcRemote.opacity(0.35), Color.mcRemote.opacity(0.02)],
                                                        startPoint: .top, endPoint: .bottom))
                        .interpolationMethod(.monotone)
                    LineMark(x: .value("Time", p.time), y: .value("GB", gb(p.offloaded)),
                             series: .value("Series", carriedLabel))
                        .foregroundStyle(Color.mcRemote)
                        .lineStyle(StrokeStyle(lineWidth: 2.5))
                        .interpolationMethod(.monotone)
                    LineMark(x: .value("Time", p.time), y: .value("GB", gb(p.swap)),
                             series: .value("Series", swapLabel))
                        .foregroundStyle(Color.mcSwap)
                        .lineStyle(StrokeStyle(lineWidth: 2.5))
                        .interpolationMethod(.monotone)
                }
            }
            .chartYAxisLabel("GB")
            .frame(height: 190)
            Legend(items: [(swapLabel, Color.mcSwap), (carriedLabel, Color.mcRemote)])
        }
    }

    private func gb(_ b: UInt64) -> Double { Double(b) / Double(1 << 30) }
}

struct JobsCard: View {
    let title: String
    let jobs: [JobStats]

    init(worker: WorkerView) {
        title = "Running on \(worker.name)"
        jobs = worker.jobs
    }

    init(title: String, jobs: [JobStats]) {
        self.title = title
        self.jobs = jobs
    }

    var body: some View {
        Card(title: title, accent: .mcRemote) {
            ForEach(jobs) { j in
                HStack(spacing: 12) {
                    Image(systemName: "shippingbox.fill").foregroundStyle(Color.mcRemote)
                        .frame(width: 32, height: 32).background(Color.mcRemote.opacity(0.13), in: RoundedRectangle(cornerRadius: 8))
                    VStack(alignment: .leading) {
                        Text(j.program).font(.callout.weight(.semibold))
                        Text("\(j.workspace ?? "") · from \(j.client) · \(j.processes) processes")
                            .font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                    }
                    Spacer()
                    Text(Format.duration(j.runningSecs)).font(.caption).foregroundStyle(.secondary)
                    Text(fmt(j.memory)).font(.system(.body, design: .rounded).weight(.semibold)).monospacedDigit()
                        .frame(width: 76, alignment: .trailing)
                }
            }
        }
    }
}

/// The helper's (iMac's) overview: its own memory, the work it carries
/// for other Macs, and for whom.
struct HelperOverview: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        let s = model.snapshot
        let h = s.hosting
        let jobs = h?.jobs ?? []
        let clients = h?.clients ?? model.worker.clients.map(\.name)
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                PageHeader(title: "Overview",
                           subtitle: model.worker.running || model.demo
                               ? "Helping \(clients.isEmpty ? "no Macs yet" : clients.joined(separator: ", "))"
                               : "The worker service is off. Turn it on in This Mac as Worker.",
                           symbol: "gauge.with.dots.needle.67percent")
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 12), count: 4), spacing: 12) {
                    StatTile(label: "Health", value: model.health.title,
                             detail: s.local.pressureFreePct.map { "\($0)% memory free" },
                             color: model.health.color, symbol: "heart.text.square")
                    StatTile(label: "Carrying", value: fmt(h?.poolIn ?? 0),
                             detail: "for other Macs (pool in)", color: .mcRemote, symbol: "arrow.down.left.circle")
                    StatTile(label: "Jobs", value: "\(jobs.count)",
                             detail: jobs.isEmpty ? "nothing running for others" : "running for \(Set(jobs.map(\.client)).count) Mac(s)",
                             symbol: "shippingbox")
                    StatTile(label: "Free", value: fmt(s.local.total > s.local.used ? s.local.total - s.local.used : 0),
                             detail: "room for more work", symbol: "square.dashed")
                }
                HStack(alignment: .top, spacing: 12) {
                    MachineMemoryCard(title: s.localName.isEmpty ? "This Mac" : s.localName, symbol: "desktopcomputer",
                                      memory: s.local, tint: .mcRemote,
                                      extra: [("Carrying for others", fmt(h?.poolIn ?? 0), Color.mcRemote),
                                              ("Own load", fmt(s.local.used > (h?.poolIn ?? 0) ? s.local.used - (h?.poolIn ?? 0) : 0), Color.primary)])
                    Card(title: "Macs this one helps", accent: .mcLocal) {
                        if clients.isEmpty {
                            Text("None yet. Pair from the other Mac with the code in This Mac as Worker.")
                                .font(.callout).foregroundStyle(.secondary)
                        }
                        ForEach(clients, id: \.self) { c in
                            let mine = jobs.filter { $0.client == c }
                            HStack(spacing: 10) {
                                Image(systemName: "laptopcomputer").foregroundStyle(Color.mcLocal)
                                    .frame(width: 32, height: 32).background(Color.mcLocal.opacity(0.13), in: RoundedRectangle(cornerRadius: 8))
                                VStack(alignment: .leading) {
                                    Text(c).font(.callout.weight(.semibold))
                                    Text("\(mine.count) job\(mine.count == 1 ? "" : "s")").font(.caption).foregroundStyle(.secondary)
                                }
                                Spacer()
                                Text(fmt(mine.reduce(0) { $0 + $1.memory })).font(.system(.body, design: .rounded).weight(.semibold))
                                    .monospacedDigit().foregroundStyle(Color.mcRemote)
                            }
                        }
                    }
                }
                Card(title: "Last 10 minutes", subtitle: "memory this Mac carries for others") {
                    HistoryChart(points: model.history, swapLabel: "Swap on this Mac", carriedLabel: "Carried for others")
                }
                if !jobs.isEmpty {
                    JobsCard(title: "Running here", jobs: jobs)
                }
            }
            .padding(24)
        }
    }
}
