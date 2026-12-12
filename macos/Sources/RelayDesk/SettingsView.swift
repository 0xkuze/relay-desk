import AppKit
import SwiftUI

struct SettingsView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        @Bindable var model = model
        Form {
            Section("Relay") {
                LabeledContent("Server") {
                    Text(model.link == nil ? "Not set up" : "\(model.serverName) · \(model.host ?? "")")
                }
                HStack {
                    Button {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(model.link ?? "", forType: .string)
                    } label: {
                        Label("Copy Link", systemImage: "doc.on.doc")
                    }
                    .disabled(model.link == nil)
                    Button {
                        model.startOver()
                        openWindow(id: "wizard")
                    } label: {
                        Label("Replace...", systemImage: "arrow.triangle.2.circlepath")
                    }
                }
            }
            Section("Diagnostics") {
                Button {
                    model.isShowingDiagnostics = true
                } label: {
                    Label("Run Diagnostics...", systemImage: "stethoscope")
                }
                .disabled(model.link == nil)
            }
            if model.provider == .digitalOcean {
                Section("DigitalOcean") {
                    Button(role: .destructive) {
                        model.isConfirmingRemoval = true
                    } label: {
                        Label("Remove DigitalOcean Server...", systemImage: "trash")
                    }
                    .disabled(model.isBusy)
                }
            }
            Section("General") {
                Toggle("Start at login", isOn: $model.startsAtLogin)
            }
            if let error = model.errorMessage {
                Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red)
            }
        }
        .formStyle(.grouped)
        .frame(width: 460)
        .fixedSize()
        .sheet(isPresented: $model.isShowingDiagnostics) {
            DiagnosticsSheet()
        }
        .confirmationDialog("Remove the DigitalOcean server?", isPresented: $model.isConfirmingRemoval) {
            Button("Remove Server", role: .destructive) { model.start { await model.removeServer() } }
        } message: {
            Text("The server is deleted from your DigitalOcean account and billing stops. You will need to set up a relay again.")
        }
    }
}

struct DiagnosticsSheet: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Label("Diagnostics", systemImage: "stethoscope").font(.title3.weight(.semibold))
            if let report = model.report {
                ReportView(report: report)
            } else if let failure = model.diagnosticsFailure {
                Label(failure, systemImage: "xmark.octagon.fill").foregroundStyle(.red).textSelection(.enabled)
            } else {
                HStack(spacing: 10) {
                    ProgressView().controlSize(.small)
                    Text("Testing TCP and UDP through the relay...").foregroundStyle(.secondary)
                }
            }
            HStack {
                Spacer()
                Button("Run Again") { Task { await model.runDiagnostics() } }
                    .disabled(model.report == nil && model.diagnosticsFailure == nil)
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(20)
        .frame(width: 420)
        .task { await model.runDiagnostics() }
    }
}
