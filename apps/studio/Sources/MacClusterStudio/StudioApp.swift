import StudioCore
import SwiftUI

@main
struct StudioApp: App {
    @StateObject private var model = AppModel()

    var body: some Scene {
        Window("MacCluster Studio", id: "main") {
            RootView()
                .environmentObject(model)
                .frame(minWidth: 960, minHeight: 640)
                .preferredColorScheme(.dark)
                .onAppear { model.applyDockPolicy() }
        }
        .defaultSize(width: 1180, height: 820)
        .windowStyle(.hiddenTitleBar)
        .commands {
            CommandGroup(replacing: .newItem) {}
            CommandGroup(after: .appSettings) {
                Button("Run Setup Again…") { model.onboarded = false }
            }
        }

        Settings {
            SettingsView().environmentObject(model).preferredColorScheme(.dark)
        }

        MenuBarExtra {
            MenuBarView().environmentObject(model).preferredColorScheme(.dark)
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
            if ProcessInfo.processInfo.environment["MC_STUDIO_PREVIEW_MENU"] == "1" {
                MenuBarView().frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if model.demo || (model.onboarded && model.role != nil) {
                MainView()
            } else {
                OnboardingView()
            }
        }
        .background(StudioBackground())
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
    case overview, processes, cleanup, machines, worker, protection, wear
    var id: String { rawValue }

    var title: String {
        switch self {
        case .overview: return "Overview"
        case .processes: return "Memory & Moves"
        case .cleanup: return "Clean Up"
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
        case .cleanup: return "sparkles"
        case .machines: return "link"
        case .worker: return "desktopcomputer"
        case .protection: return "shield.lefthalf.filled"
        case .wear: return "internaldrive"
        }
    }

    static func available(for role: Role) -> [Pane] {
        switch role {
        case .controller: return [.overview, .processes, .cleanup, .machines, .protection, .wear]
        case .worker: return [.overview, .worker, .cleanup, .machines, .wear]
        case .both: return [.overview, .processes, .cleanup, .machines, .worker, .protection, .wear]
        }
    }
}

struct MainView: View {
    @EnvironmentObject var model: AppModel
    @State private var selection: Pane?

    var body: some View {
        let sections = Pane.available(for: model.role ?? (model.demo ? .both : .controller))
        NavigationSplitView {
            List(selection: $selection) {
                ForEach(sections) { s in
                    NavigationLink(value: s) { Label(s.title, systemImage: s.symbol) }
                }
            }
            .scrollContentBackground(.hidden)
            .background(Color.mcBackgroundTop.opacity(0.92))
            .navigationSplitViewColumnWidth(min: 210, ideal: 230)
            .safeAreaInset(edge: .top) { SidebarBrand().padding(.horizontal, 14).padding(.top, 8).padding(.bottom, 4) }
            .safeAreaInset(edge: .bottom) { SidebarStatus().padding(12) }
        } detail: {
            Group {
                switch selection ?? sections[0] {
                case .overview: OverviewView()
                case .processes: ProcessesView()
                case .cleanup: CleanupView()
                case .machines: MachinesView()
                case .worker: WorkerSetupView()
                case .protection: ProtectionView()
                case .wear: WearView()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .background(StudioBackground())
            .safeAreaInset(edge: .bottom, spacing: 0) {
                VStack(spacing: 0) {
                    if let msg = model.banner { BannerView(text: msg) { model.banner = nil } }
                    MoveProgressBar()
                }
            }
        }
        .onAppear {
            if selection == nil {
                let env = ProcessInfo.processInfo.environment["MC_STUDIO_PANE"]
                selection = sections.first { $0.rawValue == env } ?? sections.first
            }
        }
    }
}

struct SidebarBrand: View {
    var body: some View {
        HStack(spacing: 10) {
            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 34, height: 34)
            VStack(alignment: .leading, spacing: 0) {
                Text("MacCluster").font(.system(.headline, design: .rounded))
                Text("Studio").font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
        }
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
                    Circle().fill(model.worker.running ? Color.mcRemote : Color.secondary).frame(width: 8, height: 8)
                    Text(model.worker.running ? "Accepting work" : "Worker off").font(.callout)
                }
                if model.worker.running, let code = model.worker.pairingCode {
                    Text("Pairing code \(code)").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .glassCard()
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
        .padding(12)
        .background(.ultraThinMaterial)
        .overlay(alignment: .top) { Rectangle().fill(Color.mcStroke).frame(height: 1) }
    }
}
