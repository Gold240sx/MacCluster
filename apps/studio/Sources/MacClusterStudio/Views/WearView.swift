import StudioCore
import SwiftUI

/// Swap writes wear the MacBook's soldered SSD (log section 8).
struct WearView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        let wear = model.snapshot.wear
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading) {
                    Text("SSD Wear").font(.largeTitle.weight(.semibold))
                    Text("On Apple silicon the SSD is soldered to the board. Every gigabyte written to swap wears a part that can't be replaced.")
                        .foregroundStyle(.secondary)
                }
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 12), count: 3), spacing: 12) {
                    StatTile(label: "Swap written since boot", value: fmt(wear.swapWritten),
                             detail: wear.uptimeSecs > 0 ? "over \(Format.duration(wear.uptimeSecs))" : nil,
                             color: wear.swapWritten > 10 << 30 ? .mcSwap : .primary)
                    StatTile(label: "Per day at this rate", value: perDay(wear),
                             detail: "swap writes, extrapolated from uptime")
                    StatTile(label: "Carried by the worker now", value: fmt(model.snapshot.worker?.offloaded ?? 0),
                             detail: "memory that isn't pushing this Mac into swap", color: .mcRemote)
                }
                Card(title: "Internal SSD") {
                    if let ssd = wear.ssd {
                        KeyValue(key: "Lifetime data written", value: fmt(ssd.dataWritten))
                        KeyValue(key: "Lifetime data read", value: fmt(ssd.dataRead))
                        if let p = ssd.percentUsed {
                            KeyValue(key: "Rated endurance used (drive's estimate)", value: "\(p)%",
                                     color: p >= 80 ? .mcSwap : .primary)
                            ProgressView(value: Double(min(p, 100)), total: 100).tint(p >= 80 ? Color.mcSwap : Color.accentColor)
                        }
                        if let h = ssd.powerOnHours { KeyValue(key: "Power-on hours", value: "\(h)") }
                    } else if wear.smartctlMissing {
                        Text("Lifetime figures need smartmontools. Install it with Homebrew, then reopen this screen:")
                            .font(.callout).foregroundStyle(.secondary)
                        Text("brew install smartmontools").font(.callout.monospaced()).textSelection(.enabled)
                    } else {
                        Text("Reading…").foregroundStyle(.secondary)
                    }
                }
            }
            .padding(20)
        }
    }

    private func perDay(_ w: Wear) -> String {
        guard w.uptimeSecs > 3600 else { return "–" }
        return fmt(UInt64(Double(w.swapWritten) / Double(w.uptimeSecs) * 86_400))
    }
}
