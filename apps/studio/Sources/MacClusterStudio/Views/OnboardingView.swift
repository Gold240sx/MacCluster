import StudioCore
import SwiftUI

/// First-run setup, built from docs/onboarding-log.md: every step there
/// that needed a terminal or a fix is a screen or a check here.
struct OnboardingView: View {
    @EnvironmentObject var model: AppModel
    @State private var step: Step = .welcome
    @State private var chosen: Role?

    enum Step: Int, CaseIterable { case welcome, role, worker, find, protect, done }

    private var flow: [Step] {
        switch chosen ?? model.role {
        case .controller: return [.welcome, .role, .find, .protect, .done]
        case .worker: return [.welcome, .role, .worker, .done]
        case .both: return [.welcome, .role, .worker, .find, .protect, .done]
        case nil: return [.welcome, .role]
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            if step == .worker {
                WorkerSetupView()
            } else if step == .protect {
                ProtectionView()
            } else {
                ScrollView {
                    VStack(spacing: 22) {
                        content.frame(maxWidth: 640)
                    }
                    .padding(40)
                    .frame(maxWidth: .infinity)
                }
            }
            Divider()
            HStack {
                if step != .welcome {
                    Button("Back") { go(-1) }
                }
                Spacer()
                HStack(spacing: 6) {
                    ForEach(flow, id: \.self) { s in
                        Circle().fill(s == step ? Color.accentColor : Color.gray.opacity(0.35)).frame(width: 7, height: 7)
                    }
                }
                Spacer()
                if step == .done {
                    Button("Open Studio") {
                        model.onboarded = true
                    }
                    .buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction)
                } else {
                    Button(nextTitle) { advance() }
                        .buttonStyle(.borderedProminent).keyboardShortcut(.defaultAction)
                        .disabled(step == .role && chosen == nil)
                }
            }
            .padding(16)
        }
        .onAppear { chosen = model.role }
    }

    private var nextTitle: String {
        switch step {
        case .welcome: return "Get Started"
        case .worker where !model.worker.running: return "Skip for Now"
        case .find where model.status.workers.isEmpty: return "Skip for Now"
        default: return "Continue"
        }
    }

    private func advance() {
        if step == .role, let r = chosen, r != model.role { model.setRole(r) }
        go(1)
    }

    private func go(_ d: Int) {
        guard let i = flow.firstIndex(of: step) else { step = .welcome; return }
        let n = min(max(i + d, 0), flow.count - 1)
        withAnimation { step = flow[n] }
    }

    @ViewBuilder private var content: some View {
        switch step {
        case .welcome: welcome
        case .role: rolePicker
        case .find: findWorker
        case .worker, .protect: EmptyView()
        case .done: done
        }
    }

    private var welcome: some View {
        VStack(spacing: 16) {
            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 112, height: 112)
            Text("MacCluster Studio").font(.system(size: 34, weight: .bold))
            Text("Use your other Mac's memory so this one never runs out.")
                .font(.title3).foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 12) {
                point("bolt.horizontal.circle", "Dev servers, tests and builds run on the other Mac",
                      "localhost keeps working. Your editor and apps stay here.")
                point("exclamationmark.shield", "No more out-of-memory crashes",
                      "When memory runs out, work is moved or paused before the Mac locks up and you lose work.")
                point("internaldrive", "Less swap, longer SSD life",
                      "A MacBook's SSD is soldered in. Every gigabyte of swap wears it down.")
                point("lock", "Private and encrypted",
                      "Only Macs you pair with a 6-digit code can talk to each other. Nothing leaves your network.")
            }
            .padding(.top, 8)
        }
    }

    private func point(_ symbol: String, _ title: String, _ detail: String) -> some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: symbol).font(.title2).foregroundStyle(Color.accentColor).frame(width: 30)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.headline)
                Text(detail).foregroundStyle(.secondary)
            }
        }
    }

    private var rolePicker: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("What should this Mac do?").font(.title.weight(.semibold))
            Text("Install MacCluster Studio on both Macs. You can change this later from the MacCluster Studio menu › Run Setup Again.")
                .foregroundStyle(.secondary)
            ForEach(Role.allCases) { r in
                Button { chosen = r } label: {
                    HStack(spacing: 14) {
                        Image(systemName: r.symbol).font(.system(size: 28)).frame(width: 44)
                        VStack(alignment: .leading, spacing: 3) {
                            Text(r.title).font(.headline)
                            Text(r.subtitle).font(.callout).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Image(systemName: chosen == r ? "checkmark.circle.fill" : "circle")
                            .font(.title2).foregroundStyle(chosen == r ? Color.accentColor : .secondary)
                    }
                    .padding(14)
                    .background(RoundedRectangle(cornerRadius: 12).fill(.background.secondary))
                    .overlay(RoundedRectangle(cornerRadius: 12).stroke(chosen == r ? Color.accentColor : .clear, lineWidth: 2))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
            }
            Text(suggestion).font(.caption).foregroundStyle(.secondary)
        }
    }

    private var suggestion: String {
        let gb = ProcessInfo.processInfo.physicalMemory >> 30
        return gb >= 64
            ? "This Mac has \(gb) GB of memory: a good helper."
            : "This Mac has \(gb) GB of memory: it usually benefits from a helper."
    }

    @State private var pairing: FoundMachine?

    private var findWorker: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text("Connect to your helper Mac").font(.title.weight(.semibold))
            Text("On the other Mac, open MacCluster Studio, choose \"This Mac is the helper\" and press Make This Mac a Worker. It then shows a 6-digit code.")
                .foregroundStyle(.secondary)
            DiscoveryCard(pairing: $pairing)
            if !model.status.workers.isEmpty {
                Label("Paired with \(model.status.workers.map(\.name).joined(separator: ", "))", systemImage: "checkmark.seal.fill")
                    .foregroundStyle(.green)
            }
        }
        .sheet(item: $pairing) { m in PairSheet(machine: m) }
        .task { await model.scan() }
    }

    private var done: some View {
        VStack(spacing: 14) {
            Image(systemName: "checkmark.circle.fill").font(.system(size: 64)).foregroundStyle(.green)
            Text("You're set up").font(.largeTitle.weight(.semibold))
            Text(doneText).multilineTextAlignment(.center).foregroundStyle(.secondary)
            Text("MacCluster lives in the menu bar too, so you can see memory at a glance.")
                .font(.callout).foregroundStyle(.secondary)
        }
        .padding(.top, 40)
    }

    private var doneText: String {
        switch model.role {
        case .worker:
            return model.worker.running
                ? "This Mac now accepts work from Macs you pair with it, and keeps doing so after restarts."
                : "Make this Mac a worker any time from This Mac as Worker."
        default:
            return model.status.workers.isEmpty
                ? "Pair a worker from Macs & Pairing when it's ready."
                : "Open Memory & Moves to move a running dev server, or just start one: with automatic routing on, it starts on the worker."
        }
    }
}
