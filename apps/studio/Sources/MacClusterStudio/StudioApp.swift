import StudioCore
import SwiftUI

@main
struct StudioApp: App {
    @StateObject private var model = AppModel()

    var body: some Scene {
        Window("MacCluster Studio", id: "main") {
            RootView()
                .environmentObject(model)
                .frame(minWidth: 900, minHeight: 620)
        }
        .defaultSize(width: 1100, height: 760)
        .commands {
            CommandGroup(replacing: .newItem) {}
            CommandGroup(after: .appSettings) {
                Button("Run Setup Again…") { model.onboarded = false }
            }
        }

        MenuBarExtra {
            MenuBarView().environmentObject(model)
        } label: {
            MenuBarLabel().environmentObject(model)
        }
        .menuBarExtraStyle(.window)
    }
}

struct RootView: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        Group {
            if model.onboarded && model.role != nil {
                MainView()
            } else {
                OnboardingView()
            }
        }
        .overlay(alignment: .top) {
            if model.missingBinaries {
                Text("mc isn't bundled in this build. Build the app with apps/studio/build.sh.")
                    .font(.callout)
                    .padding(8)
                    .background(.red.opacity(0.85), in: RoundedRectangle(cornerRadius: 8))
                    .foregroundStyle(.white)
                    .padding(.top, 8)
            }
        }
    }
}

enum Pane: String, Hashable, CaseIterable, Identifiable {
    case overview, processes, machines, worker, protection, wear
    var id: String { rawValue }

    var title: String {
        switch self {
        case .overview: return "Overview"
        case .processes: return "Memory & Moves"
        case .machines: return "Macs & Pairing"
        case .worker: return "This Mac as Worker"
        case .protection: return "Protection"
        case .wear: return "SSD Wear"
        }
    }

    var symbol: String {
        switch self {
        case .overview: return "gauge.with.dots.needle.33percent"
        case .processes: return "list.bullet.rectangle"
        case .machines: return "link"
        case .worker: return "desktopcomputer"
        case .protection: return "shield.lefthalf.filled"
        case .wear: return "internaldrive"
        }
    }

    static func available(for role: Role) -> [Pane] {
        switch role {
        case .controller: return [.overview, .processes, .machines, .protection, .wear]
        case .worker: return [.worker, .machines]
        case .both: return [.overview, .processes, .machines, .worker, .protection, .wear]
        }
    }
}

struct MainView: View {
    @EnvironmentObject var model: AppModel
    @State private var selection: Pane?

    var body: some View {
        let sections = Pane.available(for: model.role ?? .controller)
        NavigationSplitView {
            List(selection: $selection) {
                ForEach(sections) { s in
                    NavigationLink(value: s) { Label(s.title, systemImage: s.symbol) }
                }
            }
            .navigationSplitViewColumnWidth(min: 190, ideal: 210)
            .safeAreaInset(edge: .bottom) { SidebarStatus().padding(10) }
        } detail: {
            Group {
                switch selection ?? sections[0] {
                case .overview: OverviewView()
                case .processes: ProcessesView()
                case .machines: MachinesView()
                case .worker: WorkerSetupView()
                case .protection: ProtectionView()
                case .wear: WearView()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    if let msg = model.banner { BannerView(text: msg) { model.banner = nil } }
                    MoveProgressBar()
                }
            }
        }
        .onAppear { if selection == nil { selection = sections.first } }
    }
}

struct SidebarStatus: View {
    @EnvironmentObject var model: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            if model.role?.sendsWork ?? false {
                HStack(spacing: 6) {
                    Circle().fill(model.health.color).frame(width: 8, height: 8)
                    Text(model.health.title).font(.callout.weight(.semibold))
                }
                if let w = model.snapshot.worker {
                    Text("\(w.name) · \(w.link)").font(.caption).foregroundStyle(.secondary)
                } else {
                    Text("Worker not connected").font(.caption).foregroundStyle(.secondary)
                }
            }
            if model.role?.runsWork ?? false {
                HStack(spacing: 6) {
                    Circle().fill(model.worker.running ? Color.green : Color.secondary).frame(width: 8, height: 8)
                    Text(model.worker.running ? "Accepting work" : "Worker off").font(.callout)
                }
                if model.worker.running, let code = model.worker.pairingCode {
                    Text("Pairing code \(code)").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct BannerView: View {
    let text: String
    let close: () -> Void

    var body: some View {
        HStack(alignment: .top) {
            Image(systemName: "info.circle")
            Text(text).font(.callout).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
            Button(action: close) { Image(systemName: "xmark") }.buttonStyle(.borderless)
        }
        .padding(10)
        .background(.bar)
        .overlay(alignment: .top) { Divider() }
    }
}
