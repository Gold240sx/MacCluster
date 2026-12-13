import ServiceManagement
import StudioCore
import SwiftUI

struct MenuBarLabel: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        if model.role?.sendsWork ?? true {
            let off = model.snapshot.worker?.offloaded ?? 0
            Image(systemName: model.health == .swapping ? "memorychip.fill" : "memorychip")
            if off > 0 { Text(fmt(off)) }
        } else {
            Image(systemName: model.worker.running ? "server.rack" : "desktopcomputer")
        }
    }
}

/// The menu bar version of Studio: everything needed day to day, without
/// opening the window. With "Show in Dock" off, this is the whole app.
struct MenuBarView: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings

    var body: some View {
        let s = model.snapshot
        VStack(alignment: .leading, spacing: 12) {
            header
            if model.role?.sendsWork ?? true {
                PauseRequestCard(compact: true)
                InterruptedMovesCard(compact: true)
                rings(s)
                HStack(spacing: 8) {
                    mini("Swap", fmt(s.local.swapUsed), s.local.swapUsed > 1 << 30 ? .mcSwap : .primary)
                    mini("Traffic", model.swapRate.map { "\(fmt(UInt64($0)))/s" } ?? "–", .primary)
                    mini("Pool out", fmt(s.worker?.offloaded ?? 0), .mcRemote)
                }
                if let p = s.moveProgress, p.stage != "running" {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(p.title).font(.callout.weight(.semibold))
                        LevelBar(value: UInt64(p.percent ?? 10), total: 100, color: p.stage == "failed" ? Color.mcSwap : Color.mcRemote, height: 12)
                    }
                }
                if !s.paused.isEmpty {
                    section("Paused by guard")
                    ForEach(s.paused) { p in
                        HStack {
                            Image(systemName: "pause.circle.fill").foregroundStyle(Color.mcCompressed)
                            Text(p.name).font(.callout).lineLimit(1)
                            Spacer()
                            Button("Resume") { Task { await model.resume(p) } }.controlSize(.small)
                        }
                    }
                }
                let movable = Array(s.units.filter { $0.kind == .movable }.prefix(3))
                if !movable.isEmpty {
                    section("Can move to \(shortName(s.worker?.name))")
                    ForEach(movable) { u in
                        HStack {
                            Image(systemName: "bolt.horizontal.fill").foregroundStyle(Color.mcRemote)
                            Text(u.name).font(.callout).lineLimit(1)
                            Spacer()
                            Text(fmt(u.memory)).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                            Button(model.busy.contains(u.pid) ? "…" : "Move") { Task { await model.move(u) } }
                                .controlSize(.small).buttonStyle(.borderedProminent).tint(Color.mcRemote)
                                .disabled(model.busy.contains(u.pid) || s.worker == nil)
                        }
                    }
                }
                let dups = s.units.duplicateGroups
                if !dups.isEmpty {
                    section("Running more than once")
                    ForEach(dups.keys.sorted().prefix(3), id: \.self) { k in
                        let g = dups[k]!
                        HStack {
                            Chip(text: "×\(g.count)", color: .mcAccent)
                            Text(g[0].name.components(separatedBy: " (from ").first ?? g[0].name).font(.callout).lineLimit(1)
                            Spacer()
                            Text(fmt(g.reduce(0) { $0 + $1.memory })).font(.caption).monospacedDigit().foregroundStyle(.secondary)
                        }
                    }
                }
                if let banner = model.banner {
                    Text(banner).font(.caption).foregroundStyle(.secondary).lineLimit(3)
                }
            }
            if model.role?.runsWork ?? false {
                section("This Mac as worker")
                HStack {
                    Circle().fill(model.worker.running ? Color.mcRemote : Color.secondary).frame(width: 8, height: 8)
                    Text(model.worker.running ? "Accepting work" : "Worker off").font(.callout)
                    Spacer()
                    if model.worker.running, let code = model.worker.pairingCode {
                        Text(code).font(.system(.title3, design: .monospaced).weight(.bold))
                    }
                }
            }
            Button {
                Task { await model.cleanUp() }
            } label: {
                Label(model.cleaning ? "Cleaning…" : "Clean Up: memory, purgeable space, DNS", systemImage: "sparkles")
                    .frame(maxWidth: .infinity)
            }
            .buttonStyle(.bordered).tint(Color.mcRemote)
            .disabled(model.cleaning)
            Divider().opacity(0.4)
            HStack {
                Button {
                    NSApp.activate(ignoringOtherApps: true)
                    openWindow(id: "main")
                } label: { Label("Open Studio", systemImage: "macwindow") }
                Spacer()
                Button { openSettings() } label: { Image(systemName: "gearshape") }.help("Settings")
                Button { NSApp.terminate(nil) } label: { Image(systemName: "power") }.help("Quit MacCluster")
            }
            .buttonStyle(.borderless)
        }
        .padding(16)
        .frame(width: 360)
        .background(StudioBackground())
    }

    private var header: some View {
        HStack(spacing: 10) {
            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 30, height: 30)
            VStack(alignment: .leading, spacing: 0) {
                Text("MacCluster").font(.system(.headline, design: .rounded))
                if let w = model.snapshot.worker {
                    Text("\(w.name) · \(w.link)").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                } else {
                    Text("Worker not connected").font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer()
            if model.role?.sendsWork ?? true {
                Chip(text: model.health.title, color: model.health.color)
            }
        }
    }

    private func rings(_ s: Snapshot) -> some View {
        HStack(spacing: 16) {
            ring(s.localName, s.local, .mcLocal)
            if let w = s.worker { ring(w.name, w.memory, .mcRemote) }
        }
        .frame(maxWidth: .infinity)
    }

    private func ring(_ name: String, _ m: MemoryStats, _ c: Color) -> some View {
        VStack(spacing: 6) {
            RingGauge(fraction: m.total > 0 ? Double(m.used) / Double(m.total) : 0, color: c, lineWidth: 8,
                      label: fmt(m.used), sublabel: "of \(fmt(m.total))")
                .frame(width: 96, height: 96)
            Text(name).font(.caption).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
        }
        .frame(maxWidth: .infinity)
    }

    private func mini(_ label: String, _ value: String, _ color: Color) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.caption2.weight(.semibold)).foregroundStyle(.secondary).textCase(.uppercase)
            Text(value).font(.system(.callout, design: .rounded).weight(.bold)).foregroundStyle(color).monospacedDigit()
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .glassCard()
    }

    private func section(_ title: String) -> some View {
        Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary).textCase(.uppercase).padding(.top, 2)
    }
}

struct SettingsView: View {
    @EnvironmentObject var model: AppModel
    @State private var openAtLogin = SMAppService.mainApp.status == .enabled
    @State private var loginError: String?

    var body: some View {
        Form {
            Section("Appearance") {
                Toggle("Show MacCluster in the Dock", isOn: $model.showInDock)
                Text("Off: MacCluster lives only in the menu bar. Open the full window from there.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Section("Startup") {
                Toggle("Open MacCluster at login", isOn: $openAtLogin)
                    .onChange(of: openAtLogin) { _, on in
                        do {
                            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
                            loginError = nil
                        } catch {
                            loginError = error.localizedDescription
                        }
                    }
                if let loginError { Text(loginError).font(.caption).foregroundStyle(Color.mcSwap) }
                Text("The worker service and guard run at login on their own; this is just the app and its menu bar item.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            Section("Setup") {
                Button("Run Setup Again…") { model.onboarded = false }
            }
        }
        .formStyle(.grouped)
        .frame(width: 460)
        .padding(.vertical, 8)
    }
}
