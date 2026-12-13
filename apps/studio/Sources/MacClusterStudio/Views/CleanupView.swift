import StudioCore
import SwiftUI

/// One-click cleanup: memory, purgeable space, DNS cache, old node_modules.
struct CleanupView: View {
    @EnvironmentObject var model: AppModel
    @State private var selected: Set<String> = []
    @State private var confirm = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                PageHeader(title: "Clean Up", subtitle: "Free memory and disk space in one click.", symbol: "sparkles")
                systemCard
                nodeModulesCard
            }
            .padding(24)
        }
        .confirmationDialog("Delete \(selected.count) node_modules folder\(selected.count == 1 ? "" : "s")?",
                            isPresented: $confirm) {
            Button("Delete \(fmt(selectedBytes))", role: .destructive) {
                let paths = Array(selected)
                selected = []
                Task { await model.deleteNodeModules(paths) }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("They're removed for good, not moved to the Trash. Run pnpm install (or npm/yarn/bun install) in a project to get its node_modules back. Your pnpm store is never touched.")
        }
    }

    // MARK: System

    private var systemCard: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .center, spacing: 18) {
                Image(systemName: "sparkles")
                    .font(.system(size: 30, weight: .semibold))
                    .foregroundStyle(LinearGradient(colors: [.mcRemote, .mcLocal], startPoint: .topLeading, endPoint: .bottomTrailing))
                    .frame(width: 64, height: 64)
                    .background(Circle().fill(Color.mcRemote.opacity(0.12)))
                VStack(alignment: .leading, spacing: 4) {
                    Text("Quick clean").font(.system(.title3, design: .rounded).weight(.bold))
                    Text("macOS asks for your password once.").font(.callout).foregroundStyle(.secondary)
                }
                Spacer()
                Button {
                    Task { await model.cleanUp() }
                } label: {
                    Label(model.cleaning ? "Cleaning…" : "Clean Up Now", systemImage: "sparkles")
                        .font(.headline).padding(.horizontal, 10).padding(.vertical, 4)
                }
                .buttonStyle(.borderedProminent).tint(Color.mcRemote).controlSize(.large)
                .disabled(model.cleaning || (!model.cleanOptions.memory && !model.cleanOptions.purgeable && !model.cleanOptions.dns))
            }
            HStack(alignment: .top, spacing: 12) {
                option($model.cleanOptions.memory, "Free up memory", "memorychip",
                       "Releases cached and inactive memory (purge). Apps keep their own memory; this helps most right before something big.")
                option($model.cleanOptions.purgeable, "Purgeable disk space", "internaldrive",
                       "Thins local Time Machine snapshots, the main thing macOS shows as purgeable.")
                option($model.cleanOptions.dns, "DNS cache", "network",
                       "Flushes the DNS cache. Useful after changing hosts or local domains.")
            }
            if let r = model.cleanResult {
                HStack(spacing: 12) {
                    result("Memory released", fmt(model.ramFreed ?? 0), .mcRemote)
                    result("Disk freed", fmt(UInt64(max(0, r.diskFreedBytes))), .mcLocal)
                    result("Local snapshots", "\(r.snapshotsBefore) → \(r.snapshotsAfter)", .primary)
                }
                ForEach(r.steps, id: \.self) { Label($0, systemImage: "checkmark.circle.fill").font(.caption).foregroundStyle(.secondary) }
            }
        }
        .padding(20)
        .background(
            RoundedRectangle(cornerRadius: 20, style: .continuous)
                .fill(LinearGradient(colors: [Color.mcRemote.opacity(0.10), Color.mcLocal.opacity(0.08)],
                                     startPoint: .topLeading, endPoint: .bottomTrailing))
        )
        .overlay(RoundedRectangle(cornerRadius: 20, style: .continuous).stroke(Color.mcStroke))
    }

    private func option(_ on: Binding<Bool>, _ title: String, _ symbol: String, _ detail: String) -> some View {
        Button { on.wrappedValue.toggle() } label: {
            VStack(alignment: .leading, spacing: 6) {
                HStack {
                    Image(systemName: symbol).foregroundStyle(on.wrappedValue ? Color.mcRemote : Color.secondary)
                    Text(title).font(.callout.weight(.semibold))
                    Spacer()
                    Image(systemName: on.wrappedValue ? "checkmark.circle.fill" : "circle")
                        .foregroundStyle(on.wrappedValue ? Color.mcRemote : Color.secondary)
                }
                Text(detail).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            .padding(14)
            .frame(maxWidth: .infinity, minHeight: 96, alignment: .topLeading)
            .glassCard(highlight: on.wrappedValue ? .mcRemote : nil)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func result(_ label: String, _ value: String, _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.caption2.weight(.semibold)).foregroundStyle(.secondary).textCase(.uppercase)
            Text(value).font(.system(.title3, design: .rounded).weight(.bold)).foregroundStyle(color).monospacedDigit()
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .glassCard()
    }

    // MARK: node_modules

    private var items: [Cleanup.Item] { (model.nodeScan?.items ?? []).sorted { $0.bytes > $1.bytes } }
    private var selectedBytes: UInt64 { items.filter { selected.contains($0.path) }.reduce(0) { $0 + $1.bytes } }

    private var nodeModulesCard: some View {
        Card(title: "Project node_modules", subtitle: "pnpm's shared store is never touched", accent: .mcCompressed) {
            HStack {
                if let scan = model.nodeScan {
                    Text("\(scan.items.count) folders, \(fmt(scan.items.reduce(0) { $0 + $1.bytes })) in total")
                        .font(.callout).foregroundStyle(.secondary)
                } else {
                    Text("Find node_modules folders in your projects and how much space each one takes.")
                        .font(.callout).foregroundStyle(.secondary)
                }
                Spacer()
                if model.scanningNodeModules { ProgressView().controlSize(.small) }
                Button(model.nodeScan == nil ? "Scan Projects" : "Scan Again") { Task { await model.scanNodeModules() } }
                    .disabled(model.scanningNodeModules || model.deletingNodeModules)
            }
            if !items.isEmpty {
                HStack {
                    Button("Select all not in use") { selected = Set(items.filter { !$0.busy }.map(\.path)) }
                    Button("Select older than 30 days") {
                        let cutoff = UInt64(Date().timeIntervalSince1970) - 30 * 86_400
                        selected = Set(items.filter { !$0.busy && ($0.modified ?? 0) < cutoff }.map(\.path))
                    }
                    Button("Clear") { selected = [] }.disabled(selected.isEmpty)
                    Spacer()
                    Button {
                        confirm = true
                    } label: {
                        Label(model.deletingNodeModules ? "Deleting…" : "Delete \(selected.count) (\(fmt(selectedBytes)))", systemImage: "trash")
                    }
                    .buttonStyle(.borderedProminent).tint(Color.mcSwap)
                    .disabled(selected.isEmpty || model.deletingNodeModules)
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                let maxBytes = items.first?.bytes ?? 1
                ForEach(items) { item in row(item, maxBytes) }
            }
            if let skipped = model.nodeScan?.skipped, !skipped.isEmpty {
                Text("Skipped: " + skipped.map { "\(URL(fileURLWithPath: $0.path).lastPathComponent) (\($0.reason))" }.joined(separator: ", "))
                    .font(.caption).foregroundStyle(.tertiary)
            }
        }
    }

    private func row(_ item: Cleanup.Item, _ maxBytes: UInt64) -> some View {
        let on = selected.contains(item.path)
        return HStack(spacing: 12) {
            Image(systemName: item.busy ? "lock.fill" : (on ? "checkmark.square.fill" : "square"))
                .font(.title3)
                .foregroundStyle(item.busy ? Color.secondary : (on ? Color.mcSwap : Color.secondary))
                .frame(width: 22)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) {
                    Text(item.project ?? URL(fileURLWithPath: item.path).deletingLastPathComponent().lastPathComponent)
                        .font(.callout.weight(.semibold))
                    if item.busy { Chip(text: "in use" + (item.inUseBy.map { ": \($0)" } ?? ""), color: .mcRemote) }
                    if let m = item.modified { Chip(text: age(m)) }
                }
                Text(item.path).font(.caption.monospaced()).foregroundStyle(.tertiary).lineLimit(1).truncationMode(.head)
                LevelBar(value: item.bytes, total: maxBytes, color: item.busy ? Color.secondary : Color.mcCompressed, height: 8)
                    .frame(maxWidth: 320)
            }
            Spacer()
            Text(fmt(item.bytes)).font(.system(.body, design: .rounded).weight(.semibold)).monospacedDigit()
        }
        .padding(10)
        .glassCard(highlight: on ? .mcSwap : nil)
        .contentShape(Rectangle())
        .onTapGesture {
            guard !item.busy else { return }
            if on { selected.remove(item.path) } else { selected.insert(item.path) }
        }
        .opacity(item.busy ? 0.6 : 1)
        .help(item.busy ? "In use by \(item.inUseBy ?? "a running process"), so it's skipped" : item.path)
    }

    private func age(_ t: UInt64) -> String {
        let days = (UInt64(Date().timeIntervalSince1970) - min(t, UInt64(Date().timeIntervalSince1970))) / 86_400
        if days == 0 { return "used today" }
        if days < 60 { return "\(days) days old" }
        return "\(days / 30) months old"
    }
}
