import StudioCore
import SwiftUI

/// "Make this Mac a worker": replaces `scripts/install.sh worker`
/// (log sections 2.1, 3.4–3.5, 17, 19).
struct WorkerSetupView: View {
    @EnvironmentObject var model: AppModel
    @State private var steps: [String] = []
    @State private var working = false
    @State private var error: String?

    var body: some View {
        let w = model.worker
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading) {
                    Text("This Mac as Worker").font(.largeTitle.weight(.semibold))
                    Text("Runs dev servers, tests and builds for your other Macs, in the background and at login.")
                        .foregroundStyle(.secondary)
                }
                HStack(alignment: .top, spacing: 12) {
                    serviceCard(w)
                    codeCard(w)
                }
                checksCard(w)
                if !w.logTail.isEmpty {
                    Card(title: "Agent log", subtitle: WorkerAgent.logURL.path) {
                        Text(w.logTail.joined(separator: "\n"))
                            .font(.caption.monospaced()).foregroundStyle(.secondary)
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
            .padding(20)
        }
        .task { await model.refreshStatus() }
    }

    private func serviceCard(_ w: WorkerAgent.Status) -> some View {
        Card(title: "Worker service") {
            HStack(spacing: 8) {
                Circle().fill(w.running ? Color.green : (w.installed ? Color.orange : Color.secondary)).frame(width: 10, height: 10)
                Text(w.running ? "Running\(w.pid.map { " (pid \($0))" } ?? "")" : w.installed ? "Installed, not running" : "Not set up")
                    .font(.callout.weight(.medium))
            }
            if w.outdated {
                Label("The service runs \(w.program ?? "another mc-agent"). Update it to use the one in this app.",
                      systemImage: "arrow.triangle.2.circlepath").font(.caption).foregroundStyle(.orange)
            }
            ForEach(steps, id: \.self) { s in
                Label(s, systemImage: s == steps.last && working ? "circle.dotted" : "checkmark.circle")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if let error { Text(error).font(.callout).foregroundStyle(.red).textSelection(.enabled) }
            HStack {
                if !w.installed || w.outdated || !w.running {
                    Button(working ? "Setting up…" : (w.installed ? "Repair / Update" : "Make This Mac a Worker")) {
                        Task { await install() }
                    }
                    .buttonStyle(.borderedProminent).disabled(working || w.available == nil)
                }
                if w.installed {
                    Button("Restart") { Task { await WorkerAgent.restart(); await model.refreshStatus() } }
                    Button("Turn Off", role: .destructive) {
                        Task {
                            try? await WorkerAgent.uninstall()
                            await model.refreshStatus()
                        }
                    }
                }
            }
            Text("Asks for your password once, to let mc-agent through the macOS firewall.")
                .font(.caption).foregroundStyle(.secondary)
        }
    }

    private func codeCard(_ w: WorkerAgent.Status) -> some View {
        Card(title: "Pairing code") {
            if w.running, let code = w.pairingCode {
                Text(code.map(String.init).joined(separator: " "))
                    .font(.system(size: 40, weight: .bold, design: .monospaced))
                    .textSelection(.enabled)
                Text("On your other Mac, open MacCluster Studio › Macs & Pairing, pick \(model.snapshot.localName.isEmpty ? "this Mac" : model.snapshot.localName) and type this code. It changes after each pairing and after 3 wrong tries.")
                    .font(.caption).foregroundStyle(.secondary)
            } else {
                Text("Shown here once the worker is running.").foregroundStyle(.secondary)
            }
        }
    }

    private func checksCard(_ w: WorkerAgent.Status) -> some View {
        Card(title: "Checks") {
            check(ok: w.firewall == .off || w.firewall == .allowed,
                  title: firewallTitle(w.firewall),
                  detail: "macOS cuts connections to apps it hasn't approved, which shows up as \"Broken pipe\" on the other Mac.")
            if w.blockAll {
                check(ok: false, title: "\"Block all incoming connections\" is on",
                      detail: "Turn it off in System Settings › Network › Firewall › Options, or no Mac can connect.")
            }
            switch w.xcode {
            case .selected(let v):
                check(ok: true, title: "Xcode \(v) selected", detail: "xcodebuild and swift tests can run here.")
            case .commandLineTools:
                HStack(alignment: .top) {
                    check(ok: false, title: "Command Line Tools selected instead of Xcode",
                          detail: "Xcode tests from other Macs fail until full Xcode is selected.")
                    Spacer()
                    Button("Select Xcode") {
                        Task {
                            do { try await WorkerAgent.selectXcode() } catch { self.error = error.localizedDescription }
                            await model.refreshStatus()
                        }
                    }
                }
            case .missing:
                check(ok: nil, title: "Xcode isn't installed",
                      detail: "Dev servers and Node work fine. Xcode test runs stay on the Mac that started them.")
            case .unknown:
                EmptyView()
            }
            check(ok: nil, title: "Local Network access",
                  detail: "If macOS asks whether MacCluster or mc-agent may find devices on your local network, choose Allow.")
            if ProcessInfo.processInfo.machineHardwareName == "x86_64" {
                check(ok: nil, title: "Intel Mac",
                      detail: "Mac builds that link Apple-silicon-only frameworks stay on the sending Mac. Node, SwiftPM and simulator tests run here.")
            }
        }
    }

    private func firewallTitle(_ f: WorkerAgent.Firewall) -> String {
        switch f {
        case .off: return "Firewall is off"
        case .allowed: return "mc-agent is allowed through the firewall"
        case .blocked: return "The firewall blocks mc-agent"
        case .notListed: return "mc-agent isn't approved in the firewall yet"
        case .unknown: return "Firewall state unknown"
        }
    }

    private func check(ok: Bool?, title: String, detail: String) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: ok == true ? "checkmark.circle.fill" : ok == false ? "exclamationmark.triangle.fill" : "info.circle")
                .foregroundStyle(ok == true ? Color.green : ok == false ? Color.orange : Color.secondary)
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(.callout.weight(.medium))
                Text(detail).font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    private func install() async {
        working = true
        error = nil
        steps = []
        defer { working = false }
        do {
            try await WorkerAgent.install { step in
                Task { @MainActor in steps.append(step) }
            }
            steps.append("Done")
        } catch {
            self.error = error.localizedDescription
        }
        await model.refreshStatus()
    }
}

extension ProcessInfo {
    /// "x86_64" or "arm64" for the hardware, even under Rosetta.
    var machineHardwareName: String {
        var arm: Int32 = 0
        var size = MemoryLayout<Int32>.size
        if sysctlbyname("hw.optional.arm64", &arm, &size, nil, 0) == 0, arm == 1 { return "arm64" }
        return "x86_64"
    }
}
