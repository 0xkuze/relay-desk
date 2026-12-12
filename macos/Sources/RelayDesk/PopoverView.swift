import AppKit
import SwiftUI

struct PopoverView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Relay Desk").font(.headline)
                Spacer()
                // shortcut: routing needs the signed Network Extension; until then the switch stays off and says why.
                Toggle("Route Discord", isOn: .constant(false))
                    .toggleStyle(.switch)
                    .labelsHidden()
                    .disabled(true)
                    .help("Routing on macOS needs the signed network extension (coming soon)")
            }
            status
            if model.link != nil {
                serverCard
            }
            discordRow
            Divider()
            HStack {
                Button("Settings...") { show("settings") }
                Spacer()
                Button("Quit") {
                    model.cancel()
                    NSApp.terminate(nil)
                }
            }
            .buttonStyle(.borderless)
        }
        .padding(14)
        .frame(width: 300)
    }

    @ViewBuilder private var status: some View {
        if model.link == nil {
            Label("Set up your relay to start", systemImage: "exclamationmark.circle")
                .foregroundStyle(.secondary)
            Button("Set Up Relay...") { show("wizard") }
        } else {
            Label("Routing on macOS needs the signed network extension (coming soon)", systemImage: "puzzlepiece.extension")
                .font(.callout)
                .foregroundStyle(.orange)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var serverCard: some View {
        HStack(spacing: 10) {
            Image(systemName: "server.rack").font(.title3).foregroundStyle(.tint).frame(width: 28)
            VStack(alignment: .leading, spacing: 2) {
                Text(model.serverName).font(.callout.weight(.medium))
                Text(model.host ?? "").font(.caption).foregroundStyle(.secondary).monospacedDigit()
            }
            Spacer()
            if let report = model.report {
                Label("\(report.tcpMs) ms", systemImage: "cellularbars").font(.caption).foregroundStyle(.secondary)
            } else {
                Label("Not checked", systemImage: "questionmark.circle").font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(10)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
    }

    private var discordRow: some View {
        HStack(spacing: 10) {
            Image(systemName: "bubble.left.and.bubble.right").font(.title3).foregroundStyle(.indigo).frame(width: 28)
            Text("Discord").font(.callout)
            Spacer()
            Text(discordState).font(.caption).foregroundStyle(.secondary)
        }
    }

    private var discordState: String {
        if !model.isDiscordInstalled { return "Not installed" }
        return model.isDiscordRunning ? "Running" : "Not running"
    }

    private func show(_ window: String) {
        openWindow(id: window)
        NSApp.activate(ignoringOtherApps: true)
    }
}
