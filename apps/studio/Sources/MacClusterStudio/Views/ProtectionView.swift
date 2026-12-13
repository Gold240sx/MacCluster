import StudioCore
import SwiftUI

/// Guard (watch, move, pause) and the shims (log sections 7, 9, 15).
struct ProtectionView: View {
    @EnvironmentObject var model: AppModel
    @State private var working = false
    @AppStorage("guardAutoMove") private var autoMove = false

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                VStack(alignment: .leading) {
                    Text("Protection").font(.largeTitle.weight(.semibold))
                    Text("Keep this Mac from running out of memory and crashing, and keep work off swap.")
                        .foregroundStyle(.secondary)
                }
                Card(title: "Guard", subtitle: model.status.guardInstalled ? "on, starts at login" : "off") {
                    Text("Watches memory pressure and swap traffic. When memory gets tight it tells you what can move. Near the swap limit it pauses whatever is growing out of control, so the Mac doesn't crash and nothing is lost.")
                        .font(.callout).foregroundStyle(.secondary)
                    Label("It asks first before pausing an app with windows (Xcode, Cursor, your own apps). Paused work shows under Memory & Moves with a Resume button.",
                          systemImage: "hand.raised").font(.callout)
                    Toggle("Move dev servers and test runs to the worker automatically", isOn: $autoMove)
                        .disabled(working)
                        .onChange(of: autoMove) { _, new in
                            if model.status.guardInstalled { Task { await toggleGuard(true, auto: new) } }
                        }
                    HStack {
                        Button(model.status.guardInstalled ? "Turn Guard Off" : "Turn Guard On") {
                            Task { await toggleGuard(!model.status.guardInstalled, auto: autoMove) }
                        }
                        .buttonStyle(.borderedProminent)
                        .disabled(working)
                        if working { ProgressView().controlSize(.small) }
                    }
                }
                Card(title: "Run on the worker automatically", subtitle: model.status.shimsInstalled ? "on" : "off") {
                    Text("Makes `pnpm dev`, `npm test`, `yarn build`, `bun`, `xcodebuild test` and `swift test` start on the worker when it's reachable, from any terminal or coding agent. Falls back to this Mac in under a second when it isn't.")
                        .font(.callout).foregroundStyle(.secondary)
                    Text("Every run syncs your exact current files first and prints the snapshot and the Mac that ran it. Builds and archives that this Mac needs stay here. Run one thing locally with MC_LOCAL=1.")
                        .font(.caption).foregroundStyle(.secondary)
                    HStack {
                        Button(model.status.shimsInstalled ? "Turn Off" : "Turn On") {
                            Task {
                                working = true
                                await model.setShims(!model.status.shimsInstalled)
                                working = false
                            }
                        }
                        .buttonStyle(.borderedProminent).disabled(working)
                        Text("Open a new terminal window afterwards.").font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            .padding(20)
        }
        .onAppear { autoMove = MC.guardAuto || autoMove }
    }

    private func toggleGuard(_ on: Bool, auto: Bool) async {
        working = true
        await model.setGuard(on, auto: auto)
        working = false
    }
}
