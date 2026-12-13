import StudioCore
import SwiftUI

/// Swap writes wear the MacBook's soldered SSD (log section 8).
struct WearView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        let wear = model.snapshot.wear
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                PageHeader(title: "SSD Wear", subtitle: model.role == .worker ? "Swap and lifetime writes on this Mac's drive." : "On Apple silicon the SSD is soldered to the board. Every gigabyte written to swap wears a part that can't be replaced.", symbol: "internaldrive")
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 12), count: 3), spacing: 12) {
                    StatTile(label: "Swap written since boot", value: fmt(wear.swapWritten),
                             detail: wear.uptimeSecs > 0 ? "over \(Format.duration(wear.uptimeSecs))" : nil,
                             color: wear.swapWritten > 10 << 30 ? .mcSwap : .primary)
                    StatTile(label: "Per day at this rate", value: perDay(wear),
                             detail: "swap writes, extrapolated from uptime")
                    if model.role == .worker {
                        StatTile(label: "Carrying for others", value: fmt(model.snapshot.hosting?.poolIn ?? 0),
                                 detail: "swap the other Macs didn't write", color: .mcRemote)
                    } else {
                        StatTile(label: "Carried by the worker now", value: fmt(model.snapshot.worker?.offloaded ?? 0),
                                 detail: "memory that isn't pushing this Mac into swap", color: .mcRemote)
                    }
                }
                Card(title: "Internal SSD") {
                    if let ssd = wear.ssd {
                        KeyValue(key: "Lifetime data written", value: fmt(ssd.dataWritten))
                        KeyValue(key: "Lifetime data read", value: fmt(ssd.dataRead))
                        if let p = ssd.percentUsed {
                            KeyValue(key: "Rated endurance used (drive's estimate)", value: "\(p)%",
                                     color: p >= 80 ? .mcSwap : .primary)
                            LevelBar(value: UInt64(min(p, 100)), total: 100, color: p >= 80 ? Color.mcSwap : Color.mcRemote)
                        }
                        if let h = ssd.powerOnHours { KeyValue(key: "Power-on hours", value: "\(h)") }
                        if let src = ssd.source {
                            Text(src == "smartctl" ? "Read with smartctl" : "Read directly from the drive (\(src.uppercased()) SMART)")
                                .font(.caption).foregroundStyle(.tertiary)
                        }
                    } else if wear.smartctlMissing {
                        switch model.smartTools {
                        case .installing, .unknown:
                            HStack(spacing: 8) {
                                ProgressView().controlSize(.small)
                                Text("Installing smartmontools so MacCluster can read the SSD's lifetime figures…")
                                    .font(.callout).foregroundStyle(.secondary)
                            }
                        case .installed:
                            Text("smartmontools is installed. Lifetime figures appear within a minute.")
                                .font(.callout).foregroundStyle(.secondary)
                        case .noHomebrew:
                            Text("Lifetime figures need smartmontools, and Homebrew isn't installed to fetch it. Install Homebrew from brew.sh, then reopen MacCluster.")
                                .font(.callout).foregroundStyle(.secondary)
                        case .failed(let why):
                            Text("Couldn't install smartmontools: \(why)").font(.callout).foregroundStyle(Color.mcSwap)
                                .textSelection(.enabled)
                        }
                    } else {
                        Text("Reading…").foregroundStyle(.secondary)
                    }
                }
            }
            .padding(24)
        }
    }

    private func perDay(_ w: Wear) -> String {
        guard w.uptimeSecs > 3600 else { return "–" }
        return fmt(UInt64(Double(w.swapWritten) / Double(w.uptimeSecs) * 86_400))
    }
}
