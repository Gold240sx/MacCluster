import StudioCore
import SwiftUI

// MARK: - Theme
// Colours come from the app icon: deep navy, mint nodes, an orange core.

extension Color {
    static let mcBackgroundTop = Color(red: 0.07, green: 0.09, blue: 0.15)
    static let mcBackgroundBottom = Color(red: 0.03, green: 0.04, blue: 0.08)
    static let mcCard = Color.white.opacity(0.045)
    static let mcStroke = Color.white.opacity(0.08)
    static let mcLocal = Color(red: 0.38, green: 0.58, blue: 1.0)
    static let mcWired = Color(red: 0.65, green: 0.48, blue: 1.0)
    static let mcCompressed = Color(red: 1.0, green: 0.64, blue: 0.27)
    static let mcCache = Color.white.opacity(0.22)
    static let mcRemote = Color(red: 0.24, green: 0.88, blue: 0.66)
    static let mcSwap = Color(red: 1.0, green: 0.42, blue: 0.45)
    static let mcAccent = Color(red: 1.0, green: 0.62, blue: 0.2)
}

func fmt(_ b: UInt64) -> String { Format.bytes(b) }

/// "Michaels-iMac" -> "iMac", for buttons.
func shortName(_ name: String?) -> String {
    guard let name, !name.isEmpty else { return "worker" }
    return name.split(separator: "-").last.map(String.init) ?? name
}

/// Branded backdrop for every screen.
struct StudioBackground: View {
    var body: some View {
        ZStack {
            LinearGradient(colors: [.mcBackgroundTop, .mcBackgroundBottom], startPoint: .top, endPoint: .bottom)
            RadialGradient(colors: [Color.mcRemote.opacity(0.13), .clear], center: .topTrailing, startRadius: 10, endRadius: 520)
            RadialGradient(colors: [Color.mcLocal.opacity(0.10), .clear], center: .bottomLeading, startRadius: 10, endRadius: 600)
        }
        .ignoresSafeArea()
    }
}

/// Page title with an icon.
struct PageHeader: View {
    let title: String
    let subtitle: String
    var symbol: String?

    var body: some View {
        HStack(alignment: .center, spacing: 14) {
            if let symbol {
                Image(systemName: symbol)
                    .font(.system(size: 22, weight: .semibold))
                    .foregroundStyle(LinearGradient(colors: [.mcRemote, .mcLocal], startPoint: .topLeading, endPoint: .bottomTrailing))
                    .frame(width: 46, height: 46)
                    .background(RoundedRectangle(cornerRadius: 12).fill(Color.mcCard))
                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(Color.mcStroke))
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(title).font(.system(size: 28, weight: .bold, design: .rounded))
                Text(subtitle).font(.callout).foregroundStyle(.secondary)
            }
            Spacer()
        }
    }
}

struct Card<Content: View>: View {
    var title: String?
    var subtitle: String?
    var accent: Color?
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let title {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    if let accent { Circle().fill(accent).frame(width: 7, height: 7) }
                    Text(title).font(.system(.headline, design: .rounded)).lineLimit(1).truncationMode(.middle)
                    if let subtitle { Text(subtitle).font(.subheadline).foregroundStyle(.secondary).lineLimit(1) }
                    Spacer()
                }
            }
            content
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .glassCard()
    }
}

extension View {
    func glassCard(highlight: Color? = nil) -> some View {
        background(
            RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color.mcCard)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 16, style: .continuous)
                .stroke(highlight.map { $0.opacity(0.55) } ?? Color.mcStroke, lineWidth: highlight == nil ? 1 : 1.5)
        )
    }
}

struct StatTile: View {
    let label: String
    let value: String
    var detail: String?
    var color: Color = .primary
    var symbol: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 6) {
                if let symbol { Image(systemName: symbol).foregroundStyle(color == .primary ? Color.secondary : color) }
                Text(label).font(.caption.weight(.semibold)).foregroundStyle(.secondary).textCase(.uppercase).kerning(0.6)
            }
            Text(value).font(.system(size: 30, weight: .bold, design: .rounded)).foregroundStyle(color)
                .monospacedDigit().lineLimit(1).minimumScaleFactor(0.6)
                .contentTransition(.numericText())
            if let detail { Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(2) }
        }
        .padding(16)
        .frame(maxWidth: .infinity, minHeight: 118, alignment: .topLeading)
        .glassCard()
    }
}

struct Chip: View {
    let text: String
    var color: Color = .secondary
    var symbol: String?

    var body: some View {
        HStack(spacing: 4) {
            if let symbol { Image(systemName: symbol).font(.caption2.weight(.bold)) }
            Text(text).font(.caption.weight(.semibold))
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(color.opacity(0.16), in: Capsule())
        .overlay(Capsule().stroke(color.opacity(0.25)))
        .foregroundStyle(color)
    }
}

/// Ring gauge, e.g. memory used.
struct RingGauge: View {
    let fraction: Double
    let color: Color
    var lineWidth: CGFloat = 10
    var label: String
    var sublabel: String?

    var body: some View {
        ZStack {
            Circle().stroke(Color.white.opacity(0.08), lineWidth: lineWidth)
            Circle()
                .trim(from: 0, to: max(0.005, min(1, fraction)))
                .stroke(AngularGradient(colors: [color.opacity(0.55), color], center: .center),
                        style: StrokeStyle(lineWidth: lineWidth, lineCap: .round))
                .rotationEffect(.degrees(-90))
                .animation(.easeInOut(duration: 0.6), value: fraction)
            VStack(spacing: 0) {
                Text(label).font(.system(size: 20, weight: .bold, design: .rounded)).monospacedDigit()
                if let sublabel { Text(sublabel).font(.caption2).foregroundStyle(.secondary) }
            }
        }
    }
}

/// Diagonal stripes for the unused part of a bar.
struct Stripes: View {
    var color: Color = .white.opacity(0.09)
    var spacing: CGFloat = 7
    var width: CGFloat = 2.5

    var body: some View {
        Canvas { ctx, size in
            var path = Path()
            var x = -size.height
            while x < size.width + size.height {
                path.move(to: CGPoint(x: x, y: size.height))
                path.addLine(to: CGPoint(x: x + size.height, y: 0))
                x += spacing
            }
            ctx.stroke(path, with: .color(color), lineWidth: width)
        }
        .background(Color.white.opacity(0.03))
    }
}

/// A thick bar: filled segments from the left, diagonal stripes where unused.
struct SegmentBar: View {
    let segments: [(UInt64, Color)]
    let total: UInt64
    var height: CGFloat = 22

    var body: some View {
        GeometryReader { g in
            let t = Double(max(total, 1))
            ZStack(alignment: .leading) {
                Stripes()
                HStack(spacing: 2) {
                    ForEach(segments.indices, id: \.self) { i in
                        let w = g.size.width * CGFloat(min(1, Double(segments[i].0) / t))
                        if w > 0.5 {
                            LinearGradient(colors: [segments[i].1.opacity(0.78), segments[i].1], startPoint: .top, endPoint: .bottom)
                                .frame(width: w)
                        }
                    }
                }
            }
        }
        .frame(height: height)
        .clipShape(RoundedRectangle(cornerRadius: height / 3, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: height / 3, style: .continuous).stroke(Color.mcStroke))
        .animation(.easeInOut(duration: 0.5), value: segments.map(\.0))
    }
}

/// App / wired / compressed / cache, to scale; the rest is free.
struct MemoryBar: View {
    let m: MemoryStats
    var height: CGFloat = 22

    var body: some View {
        SegmentBar(segments: [(m.app, .mcLocal), (m.wired, .mcWired), (m.compressed, .mcCompressed), (m.cached, .mcCache)],
                   total: m.total, height: height)
    }
}

/// One value out of a maximum, e.g. swap used of swap size.
struct LevelBar: View {
    let value: UInt64
    let total: UInt64
    var color: Color
    var height: CGFloat = 16

    var body: some View {
        SegmentBar(segments: [(value, color)], total: total, height: height)
    }
}

struct Legend: View {
    let items: [(String, Color)]
    var body: some View {
        HStack(spacing: 14) {
            ForEach(items.indices, id: \.self) { i in
                HStack(spacing: 5) {
                    Circle().fill(items[i].1).frame(width: 8, height: 8)
                    Text(items[i].0).font(.caption).foregroundStyle(.secondary)
                }
            }
        }
    }
}

struct KeyValue: View {
    let key: String
    let value: String
    var color: Color = .primary
    var body: some View {
        HStack {
            Text(key).foregroundStyle(.secondary)
            Spacer()
            Text(value).monospacedDigit().foregroundStyle(color).fontWeight(.medium)
        }
        .font(.callout)
    }
}

/// One Mac's memory: ring, figures, bar and legend.
struct MachineMemoryCard: View {
    let title: String
    let symbol: String
    let memory: MemoryStats?
    var tint: Color = .mcLocal
    var extra: [(String, String, Color)] = []
    var chips: [String] = []

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 10) {
                Image(systemName: symbol).font(.title2).foregroundStyle(tint)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title).font(.system(.headline, design: .rounded)).lineLimit(1).truncationMode(.middle)
                    Text(memory.map { "\(fmt($0.total)) memory" } ?? "Not connected").font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
            }
            if !chips.isEmpty {
                HStack(spacing: 6) { ForEach(chips, id: \.self) { Chip(text: $0) } }
            }
            if let m = memory, m.total > 0 {
                HStack(spacing: 18) {
                    RingGauge(fraction: Double(m.used) / Double(m.total), color: tint,
                              label: "\(Int((Double(m.used) / Double(m.total) * 100).rounded()))%", sublabel: "used")
                        .frame(width: 92, height: 92)
                    VStack(alignment: .leading, spacing: 7) {
                        KeyValue(key: "Used", value: fmt(m.used))
                        KeyValue(key: "Cached files", value: fmt(m.cached))
                        KeyValue(key: "Swap", value: fmt(m.swapUsed), color: m.swapUsed > 1 << 30 ? Color.mcSwap : Color.primary)
                        if let p = m.pressureFreePct {
                            KeyValue(key: "Free (macOS)", value: "\(p)%", color: p < 20 ? Color.mcSwap : Color.primary)
                        }
                    }
                }
                MemoryBar(m: m)
                Legend(items: [("App", Color.mcLocal), ("Wired", Color.mcWired), ("Compressed", Color.mcCompressed), ("Cache", Color.mcCache), ("Free", Color.white.opacity(0.12))])
                if m.swapTotal > 0 {
                    HStack {
                        Text("Swap").font(.caption).foregroundStyle(.secondary)
                        Spacer()
                        Text("\(fmt(m.swapUsed)) of \(fmt(m.swapTotal))").font(.caption).monospacedDigit().foregroundStyle(.secondary)
                    }
                    LevelBar(value: m.swapUsed, total: m.swapTotal, color: Color.mcSwap, height: 14)
                }
                if !extra.isEmpty { Divider().opacity(0.4) }
                ForEach(extra.indices, id: \.self) { i in
                    KeyValue(key: extra[i].0, value: extra[i].1, color: extra[i].2)
                }
            } else {
                VStack(spacing: 8) {
                    Image(systemName: "bolt.horizontal.circle").font(.system(size: 34)).foregroundStyle(.tertiary)
                    Text("Pair a worker in Macs & Pairing").font(.callout).foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, minHeight: 170)
            }
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .glassCard()
    }
}

/// Sticky footer while a move is in progress (log section 20).
struct MoveProgressBar: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        if let p = model.snapshot.moveProgress, p.stage != "running" {
            let failed = p.stage == "failed"
            VStack(alignment: .leading, spacing: 8) {
                HStack {
                    Image(systemName: failed ? "exclamationmark.triangle.fill" : "arrow.right.circle.fill")
                        .foregroundStyle(failed ? Color.mcSwap : Color.mcRemote)
                    Text(p.title).font(.callout.weight(.semibold))
                    Spacer()
                    if let pct = p.percent { Text("\(pct)%").monospacedDigit().font(.callout.weight(.semibold)) }
                }
                if let pct = p.percent {
                    LevelBar(value: UInt64(pct), total: 100, color: failed ? Color.mcSwap : Color.mcRemote)
                } else {
                    LevelBar(value: 15, total: 100, color: Color.mcRemote)
                }
                Text(p.detail).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            .padding(14)
            .background(.ultraThinMaterial)
            .overlay(alignment: .top) { Rectangle().fill(failed ? Color.mcSwap : Color.mcRemote).frame(height: 2) }
        }
    }
}

/// Moves whose mover died hard: offer to run them here again or drop them.
struct InterruptedMovesCard: View {
    @EnvironmentObject var model: AppModel
    var compact = false

    var body: some View {
        let moves = model.snapshot.interruptedMoves
        if !moves.isEmpty {
            VStack(alignment: .leading, spacing: 10) {
                Label(moves.count == 1 ? "A move was interrupted" : "\(moves.count) moves were interrupted",
                      systemImage: "exclamationmark.triangle.fill")
                    .font(.system(.headline, design: .rounded)).foregroundStyle(Color.mcSwap)
                if !compact {
                    Text("The move stopped before the job was running on the worker, so it may not be running anywhere.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                ForEach(moves) { m in
                    HStack(alignment: .center, spacing: 10) {
                        VStack(alignment: .leading, spacing: 2) {
                            Text(m.command).font(.callout.monospaced()).lineLimit(1).truncationMode(.middle)
                            if !compact {
                                Text(m.cwd + (m.ports.isEmpty ? "" : " · port \(m.ports.map(String.init).joined(separator: ", "))"))
                                    .font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                            }
                        }
                        Spacer()
                        Button("Restart Here") { Task { await model.restartHere(m) } }
                            .buttonStyle(.borderedProminent).tint(Color.mcSwap)
                            .controlSize(compact ? .small : .regular)
                            .disabled(model.busy.contains(m.mover))
                        Button("Dismiss") { Task { await model.dismissMove(m) } }
                            .controlSize(compact ? .small : .regular)
                            .disabled(model.busy.contains(m.mover))
                    }
                }
            }
            .padding(compact ? 10 : 16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .glassCard(highlight: .mcSwap)
        }
    }
}

/// Nudge to turn on automatic routing when the shims aren't installed:
/// without them, `pnpm build` in a terminal always runs on this Mac.
struct ShimsHint: View {
    @EnvironmentObject var model: AppModel
    @State private var working = false

    var body: some View {
        if !model.demo, !model.status.shimsInstalled, model.role?.sendsWork ?? true {
            HStack(spacing: 12) {
                Image(systemName: "arrow.triangle.branch").font(.title3).foregroundStyle(Color.mcCompressed)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Builds and tests you start in a terminal still run on this Mac").font(.callout.weight(.semibold))
                    Text("Turn on automatic routing so pnpm/npm/yarn/bun dev, build, test and lint start on the worker. Open a new terminal window afterwards.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
                Button(working ? "Turning on…" : "Turn On") {
                    Task { working = true; await model.setShims(true); working = false }
                }
                .buttonStyle(.borderedProminent).tint(Color.mcCompressed).disabled(working)
            }
            .padding(14)
            .glassCard(highlight: .mcCompressed)
        }
    }
}

/// Guard asks before auto-pausing; answer here, in the menu bar or in the
/// notification.
struct PauseRequestCard: View {
    @EnvironmentObject var model: AppModel
    var compact = false
    @State private var answering = false

    var body: some View {
        if let r = model.snapshot.pauseRequest, r.answer == nil, r.secondsLeft > 0 {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 10) {
                    Image(systemName: "pause.circle.fill").font(.title2).foregroundStyle(Color.mcCompressed)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Pause \(r.name)?").font(.system(.headline, design: .rounded))
                        Text("\(fmt(r.memory)), growing \(fmt(r.growthPerMin))/min · \(r.reason)")
                            .font(.caption).foregroundStyle(.secondary).lineLimit(compact ? 2 : 3)
                    }
                    Spacer()
                    if r.secondsLeft <= 120 {
                        TimelineView(.periodic(from: .now, by: 1)) { _ in
                            Text("\(r.secondsLeft)s").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                        }
                    }
                }
                if !compact {
                    Text("Pausing freezes it without losing anything; resume any time. If nobody answers, it keeps running.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                let layout = compact ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6)) : AnyLayout(HStackLayout(spacing: 8))
                layout {
                    Button("Pause just this once") { answer(r, "once") }
                        .buttonStyle(.borderedProminent).tint(Color.mcCompressed)
                    Button("Always auto-pause") { answer(r, "always") }
                    Button("Don't auto-pause this app") { answer(r, "never") }
                    Button("Not now") { answer(r, "skip") }
                }
                .controlSize(compact ? .small : .regular)
                .disabled(answering)
            }
            .padding(compact ? 12 : 16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .glassCard(highlight: .mcCompressed)
        }
    }

    private func answer(_ r: PauseRequest, _ choice: String) {
        answering = true
        Task {
            await model.answerPause(r.id, choice)
            answering = false
        }
    }
}
