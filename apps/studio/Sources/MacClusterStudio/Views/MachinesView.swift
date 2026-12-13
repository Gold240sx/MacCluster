import StudioCore
import SwiftUI

/// Discovery and the 6-digit pairing flow (log sections 2 and 3).
struct MachinesView: View {
    @EnvironmentObject var model: AppModel
    @State private var pairing: FoundMachine?

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading) {
                    Text("Macs & Pairing").font(.largeTitle.weight(.semibold))
                    Text("Macs running MacCluster on this network or over a Thunderbolt cable.").foregroundStyle(.secondary)
                }
                if model.role?.sendsWork ?? true {
                    DiscoveryCard(pairing: $pairing)
                    Card(title: "Paired workers") {
                        if model.status.workers.isEmpty {
                            Text("None yet. Pick a Mac above and enter the code it shows.").foregroundStyle(.secondary)
                        }
                        ForEach(model.status.workers) { w in
                            HStack {
                                Image(systemName: "checkmark.seal.fill").foregroundStyle(.green)
                                Text(w.name).font(.callout.weight(.medium))
                                if let live = model.snapshot.worker, live.name == w.name {
                                    Chip(text: "connected · \(live.link)", color: .green)
                                    ForEach(live.info?.labels ?? [], id: \.self) { Chip(text: $0) }
                                }
                                Spacer()
                                Text(w.address ?? "").font(.caption.monospaced()).foregroundStyle(.secondary)
                            }
                        }
                        if let info = model.snapshot.worker?.info {
                            Divider()
                            Text("What runs on \(info.name)").font(.subheadline.weight(.semibold))
                            ForEach(info.routingNotes, id: \.self) { n in
                                Label(n, systemImage: "arrow.turn.down.right").font(.callout).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
                if model.role?.runsWork ?? false {
                    Card(title: "Macs allowed to send work here") {
                        if model.worker.clients.isEmpty {
                            Text("None yet. On the other Mac, open MacCluster Studio and enter this Mac's pairing code.")
                                .foregroundStyle(.secondary)
                        }
                        ForEach(model.worker.clients) { c in
                            Label(c.name, systemImage: "laptopcomputer").font(.callout)
                        }
                    }
                }
            }
            .padding(20)
        }
        .sheet(item: $pairing) { m in PairSheet(machine: m) }
        .task { if model.machines.isEmpty { await model.scan() } }
    }
}

struct DiscoveryCard: View {
    @EnvironmentObject var model: AppModel
    @Binding var pairing: FoundMachine?

    var body: some View {
        Card(title: "Found on the network") {
            HStack {
                if model.scanning { ProgressView().controlSize(.small); Text("Looking…").foregroundStyle(.secondary) }
                Spacer()
                Button { Task { await model.scan() } } label: { Label("Search Again", systemImage: "arrow.clockwise") }
                    .disabled(model.scanning)
            }
            let others = model.machines.filter { $0.name != model.snapshot.localName }
            if others.isEmpty && !model.scanning {
                VStack(alignment: .leading, spacing: 6) {
                    Text("No other Mac found.").font(.callout.weight(.medium))
                    Text("On the other Mac, open MacCluster Studio and choose \"This Mac is the helper\". A Thunderbolt cable between the Macs is the fastest link; the same Wi-Fi or Ethernet network also works.")
                        .font(.callout).foregroundStyle(.secondary)
                    Text("If macOS asked to allow MacCluster to find devices on your local network, it has to be allowed (System Settings › Privacy & Security › Local Network).")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }
            ForEach(others) { m in
                HStack(spacing: 10) {
                    Image(systemName: "desktopcomputer").font(.title2).foregroundStyle(.secondary)
                    VStack(alignment: .leading) {
                        Text(m.name).font(.callout.weight(.medium))
                        HStack(spacing: 6) {
                            if let a = m.arch { Chip(text: a.lowercased() == "x86_64" ? "Intel" : "Apple silicon") }
                            if let mem = m.memoryBytes { Chip(text: "\(fmt(mem)) RAM") }
                            if let addr = m.address { Chip(text: linkName(addr)) }
                        }
                    }
                    Spacer()
                    if m.paired {
                        Label("Paired", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                    } else {
                        Button("Pair…") { pairing = m }.buttonStyle(.borderedProminent)
                    }
                }
                .padding(.vertical, 4)
            }
        }
    }

    private func linkName(_ addr: String) -> String {
        addr.hasPrefix("169.254.") ? "Thunderbolt / link-local" : addr
    }
}

/// Type the code shown on the worker.
struct PairSheet: View {
    @EnvironmentObject var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let machine: FoundMachine
    @State private var code = ""
    @State private var working = false
    @State private var error: String?
    @State private var done = false

    var body: some View {
        VStack(spacing: 18) {
            Image(systemName: done ? "checkmark.seal.fill" : "lock.shield")
                .font(.system(size: 44)).foregroundStyle(done ? Color.green : Color.accentColor)
            Text(done ? "Paired with \(machine.name)" : "Pair with \(machine.name)").font(.title2.weight(.semibold))
            if !done {
                Text("Enter the 6-digit code shown in MacCluster Studio on \(machine.name) (This Mac as Worker).")
                    .multilineTextAlignment(.center).foregroundStyle(.secondary)
                CodeField(code: $code).disabled(working)
                if let error {
                    Text(error).foregroundStyle(.red).font(.callout).multilineTextAlignment(.center)
                    if error.contains("wrong") || error.contains("too many") {
                        Text("The code changes after 3 wrong tries and after each pairing. Use the one showing now.")
                            .font(.caption).foregroundStyle(.secondary)
                    }
                }
            } else {
                Text("Dev servers, tests and builds can now run on \(machine.name). The connection is encrypted and only Macs you paired can use it.")
                    .multilineTextAlignment(.center).foregroundStyle(.secondary)
            }
            HStack {
                Button(done ? "Done" : "Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                if !done {
                    Button(working ? "Pairing…" : "Pair") { Task { await pair() } }
                        .keyboardShortcut(.defaultAction)
                        .buttonStyle(.borderedProminent)
                        .disabled(code.count != 6 || working)
                }
            }
        }
        .padding(28)
        .frame(width: 420)
    }

    private func pair() async {
        working = true
        error = nil
        defer { working = false }
        do {
            try await model.pair(machine, code: code)
            done = true
        } catch {
            self.error = error.localizedDescription
            code = ""
        }
    }
}

/// The 6-digit code, in one large field that accepts digits only.
struct CodeField: View {
    @Binding var code: String
    @FocusState private var focused: Bool

    var body: some View {
        TextField("000000", text: $code)
            .focused($focused)
            .textFieldStyle(.plain)
            .font(.system(size: 34, weight: .semibold, design: .monospaced))
            .kerning(10)
            .multilineTextAlignment(.center)
            .frame(width: 240)
            .padding(.vertical, 10)
            .background(RoundedRectangle(cornerRadius: 10).stroke(focused ? Color.accentColor : Color.gray.opacity(0.4), lineWidth: 2))
            .onChange(of: code) { _, new in
                let digits = String(new.filter(\.isNumber).prefix(6))
                if digits != new { code = digits }
            }
            .onAppear { focused = true }
    }
}
