import StudioCore
import SwiftUI

extension Color {
    static let mcLocal = Color(red: 0.36, green: 0.55, blue: 0.98)
    static let mcWired = Color(red: 0.62, green: 0.45, blue: 0.95)
    static let mcCompressed = Color(red: 0.95, green: 0.62, blue: 0.25)
    static let mcCache = Color.gray.opacity(0.45)
    static let mcRemote = Color(red: 0.18, green: 0.83, blue: 0.63)
    static let mcSwap = Color(red: 1.0, green: 0.42, blue: 0.42)
}

func fmt(_ b: UInt64) -> String { Format.bytes(b) }

struct Card<Content: View>: View {
    var title: String?
    var subtitle: String?
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let title {
                HStack(alignment: .firstTextBaseline) {
                    Text(title).font(.headline).lineLimit(1).truncationMode(.middle)
                    if let subtitle { Text(subtitle).font(.subheadline).foregroundStyle(.secondary) }
                    Spacer()
                }
            }
            content
        }
        .padding(16)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.background.secondary, in: RoundedRectangle(cornerRadius: 12))
    }
}

struct StatTile: View {
    let label: String
    let value: String
    var detail: String?
    var color: Color = .primary

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.caption).foregroundStyle(.secondary).textCase(.uppercase)
            Text(value).font(.system(size: 28, weight: .semibold, design: .rounded)).foregroundStyle(color)
                .monospacedDigit().lineLimit(1).minimumScaleFactor(0.6)
            if let detail { Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(2) }
        }
        .padding(14)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(.background.secondary, in: RoundedRectangle(cornerRadius: 12))
    }
}

struct Chip: View {
    let text: String
    var color: Color = .secondary

    var body: some View {
        Text(text)
            .font(.caption.weight(.medium))
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(color.opacity(0.15), in: Capsule())
            .foregroundStyle(color)
    }
}

/// App / wired / compressed / cache bar, to scale.
struct MemoryBar: View {
    let m: MemoryStats

    var body: some View {
        GeometryReader { g in
            let total = max(Double(m.total), 1)
            HStack(spacing: 0) {
                seg(m.app, .mcLocal, g.size.width, total)
                seg(m.wired, .mcWired, g.size.width, total)
                seg(m.compressed, .mcCompressed, g.size.width, total)
                seg(m.cached, .mcCache, g.size.width, total)
                Spacer(minLength: 0)
            }
        }
        .frame(height: 12)
        .background(Color.gray.opacity(0.15))
        .clipShape(RoundedRectangle(cornerRadius: 4))
    }

    private func seg(_ v: UInt64, _ c: Color, _ w: CGFloat, _ total: Double) -> some View {
        c.frame(width: max(0, w * CGFloat(Double(v) / total)))
    }
}

struct Legend: View {
    let items: [(String, Color)]
    var body: some View {
        HStack(spacing: 12) {
            ForEach(items.indices, id: \.self) { i in
                HStack(spacing: 4) {
                    RoundedRectangle(cornerRadius: 2).fill(items[i].1).frame(width: 9, height: 9)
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
            Text(value).monospacedDigit().foregroundStyle(color)
        }
        .font(.callout)
    }
}

/// One Mac's memory: bar, legend, swap and pressure.
struct MachineMemoryCard: View {
    let title: String
    let memory: MemoryStats?
    var extra: [(String, String, Color)] = []
    var chips: [String] = []

    var body: some View {
        Card(title: title, subtitle: memory.map { "\(fmt($0.total)) RAM" }) {
            if !chips.isEmpty {
                HStack { ForEach(chips, id: \.self) { Chip(text: $0) } }
            }
            if let m = memory, m.total > 0 {
                MemoryBar(m: m)
                Legend(items: [("App \(fmt(m.app))", Color.mcLocal), ("Wired \(fmt(m.wired))", Color.mcWired),
                               ("Compressed \(fmt(m.compressed))", Color.mcCompressed), ("Cache \(fmt(m.cached))", Color.mcCache)])
                KeyValue(key: "Swap", value: "\(fmt(m.swapUsed)) of \(fmt(m.swapTotal))",
                         color: m.swapUsed > 1 << 30 ? .mcSwap : .primary)
                ProgressView(value: Double(m.swapUsed), total: Double(max(m.swapTotal, 1))).tint(.mcSwap)
                if let p = m.pressureFreePct {
                    KeyValue(key: "Memory free (macOS)", value: "\(p)%", color: p < 20 ? .mcSwap : .primary)
                }
                ForEach(extra.indices, id: \.self) { i in
                    KeyValue(key: extra[i].0, value: extra[i].1, color: extra[i].2)
                }
            } else {
                Text("Not connected").foregroundStyle(.secondary)
            }
        }
    }
}

/// Sticky footer while a move is in progress (log section 20).
struct MoveProgressBar: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        if let p = model.snapshot.moveProgress, p.stage != "running" {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Image(systemName: p.stage == "failed" ? "exclamationmark.triangle.fill" : "arrow.right.circle.fill")
                        .foregroundStyle(p.stage == "failed" ? Color.red : Color.mcRemote)
                    Text(p.title).font(.callout.weight(.semibold))
                    Spacer()
                    if let pct = p.percent { Text("\(pct)%").monospacedDigit().font(.callout) }
                }
                if let pct = p.percent {
                    ProgressView(value: Double(pct), total: 100).tint(p.stage == "failed" ? Color.red : Color.mcRemote)
                } else {
                    ProgressView().progressViewStyle(.linear).tint(.mcRemote)
                }
                Text(p.detail).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            .padding(12)
            .background(.bar)
            .overlay(alignment: .top) { Divider() }
        }
    }
}
