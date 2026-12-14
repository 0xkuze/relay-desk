import AppKit
import SwiftUI

struct WizardView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.dismissWindow) private var dismissWindow

    var body: some View {
        VStack(spacing: 0) {
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .padding(28)
            if let error = model.errorMessage {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red)
                    .font(.callout)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, 28)
                    .padding(.bottom, 12)
            }
        }
        .frame(width: 560, height: 500)
        .background(.regularMaterial)
    }

    @ViewBuilder private var content: some View {
        switch model.step {
        case .choose: ChooseStep()
        case .doSignIn: SignInStep()
        case .doServers: ServersStep()
        case .doPlan: PlanStep()
        case .doCreating: CreatingStep()
        case .otherVPS: OtherVPSStep()
        case .pasteLink: PasteLinkStep()
        case .verifying: VerifyingStep()
        case .connected: ConnectedStep(close: { dismissWindow(id: "wizard") })
        }
    }
}

private struct StepHeader: View {
    var symbol: String
    var title: String
    var subtitle: String

    var body: some View {
        HStack(alignment: .top, spacing: 14) {
            Image(systemName: symbol)
                .font(.system(size: 30, weight: .regular))
                .foregroundStyle(.tint)
                .frame(width: 40)
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.title2.weight(.semibold))
                Text(subtitle).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(.bottom, 18)
    }
}

private struct StepFooter<Primary: View>: View {
    @Environment(AppModel.self) private var model
    @ViewBuilder var primary: Primary

    var body: some View {
        HStack {
            Button("Back") { model.startOver() }
            Spacer()
            primary
        }
        .padding(.top, 12)
    }
}

private struct ChooseStep: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            StepHeader(symbol: "server.rack", title: "Where does your relay run?",
                       subtitle: "Relay Desk sends only Discord through your own server, so screen sharing works.")
            OptionRow(symbol: "cloud", title: "DigitalOcean", detail: "Relay Desk sets everything up; you only sign in.",
                      isRecommended: true) { model.start { await model.signIn() } }
            OptionRow(symbol: "terminal", title: "Another VPS", detail: "Paste one command in your provider's web console.") {
                model.start { await model.prepareOtherVPS() }
            }
            OptionRow(symbol: "link", title: "I have a link", detail: "Paste the ss:// link of a relay you already have.") {
                model.step = .pasteLink
            }
            Spacer()
        }
    }
}

private struct OptionRow: View {
    var symbol: String
    var title: String
    var detail: String
    var isRecommended = false
    var action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 14) {
                Image(systemName: symbol).font(.title2).foregroundStyle(.tint).frame(width: 32)
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 6) {
                        Text(title).font(.headline)
                        if isRecommended {
                            Text("Recommended").font(.caption.weight(.medium)).padding(.horizontal, 6).padding(.vertical, 1)
                                .background(.tint.opacity(0.15), in: Capsule()).foregroundStyle(.tint)
                        }
                    }
                    Text(detail).font(.callout).foregroundStyle(.secondary)
                }
                Spacer()
                Image(systemName: "chevron.right").foregroundStyle(.tertiary)
            }
            .padding(14)
            .contentShape(Rectangle())
            .background(.background.opacity(0.6), in: RoundedRectangle(cornerRadius: 10))
            .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.separator))
        }
        .buttonStyle(.plain)
    }
}

private struct SignInStep: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading) {
            StepHeader(symbol: "person.badge.key", title: "Sign in to DigitalOcean",
                       subtitle: "Your browser opens DigitalOcean. Approve Relay Desk there, then come back here.")
            if model.isBusy {
                HStack(spacing: 10) {
                    ProgressView().controlSize(.small)
                    Text("Waiting for DigitalOcean in your browser...").foregroundStyle(.secondary)
                }
            }
            Spacer()
            StepFooter {
                Button("Open Browser Again") { model.start { await model.signIn() } }
                    .disabled(model.isBusy)
            }
        }
    }
}

private struct ServersStep: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        VStack(alignment: .leading) {
            StepHeader(symbol: "server.rack", title: "Choose a server",
                       subtitle: "Use a droplet you already have, or create a new one for the relay.")
            List(model.droplets, id: \.id, selection: $model.dropletID) { droplet in
                HStack {
                    Text(droplet.name)
                    Spacer()
                    Text("\(droplet.region) · \(droplet.ip)").foregroundStyle(.secondary).monospacedDigit()
                }
                .tag(droplet.id)
            }
            .frame(height: 150)
            .clipShape(RoundedRectangle(cornerRadius: 8))
            Label("Relay Desk opens the relay port, then you paste one command in the droplet's console. What already runs there keeps working.",
                  systemImage: "info.circle")
                .font(.callout).foregroundStyle(.secondary).padding(.top, 8)
            Spacer()
            StepFooter {
                Button("New Server") { model.step = .doPlan }
                Button("Use This Server") { model.start { await model.useDroplet() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(model.dropletID == nil || model.isBusy)
            }
        }
    }
}

private struct PlanStep: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        VStack(alignment: .leading) {
            StepHeader(symbol: "globe.americas", title: "Choose region and plan",
                       subtitle: "The closest region gives the lowest delay. Regions are sorted by the delay measured from this Mac.")
            Text("Region").font(.headline)
            List(model.regions, id: \.slug, selection: $model.regionSlug) { region in
                HStack {
                    Text(region.name)
                    Spacer()
                    Text(region.latency_ms.map { "\($0) ms" } ?? "-").foregroundStyle(.secondary).monospacedDigit()
                }
                .tag(region.slug)
            }
            .frame(height: 150)
            .clipShape(RoundedRectangle(cornerRadius: 8))
            Text("Plan").font(.headline).padding(.top, 8)
            Picker("Plan", selection: $model.planSlug) {
                ForEach(model.plans, id: \.slug) { plan in
                    Text("\(plan.price_monthly, format: .currency(code: "USD")) per month · \(plan.transfer_tb, format: .number) TB transfer")
                        .tag(plan.slug)
                }
            }
            .pickerStyle(.radioGroup)
            .labelsHidden()
            Label("The server is billed to your DigitalOcean account\(model.selectedPlan.map { ", \($0.price_monthly.formatted(.currency(code: "USD"))) per month" } ?? ""). You can remove it in Settings at any time.",
                  systemImage: "creditcard")
                .font(.callout).foregroundStyle(.secondary).padding(.top, 8)
            Spacer()
            StepFooter {
                Button("Create Server") { model.start { await model.createServer() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(model.regionSlug == nil)
            }
        }
    }
}

private struct CreatingStep: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            StepHeader(symbol: "hammer", title: "Creating your relay",
                       subtitle: "This usually takes two to four minutes. You can leave this window open.")
            ForEach(Array(model.progressSteps.enumerated()), id: \.offset) { index, step in
                let isCurrent = index == model.progressSteps.count - 1 && model.isBusy
                HStack(spacing: 10) {
                    if isCurrent {
                        ProgressView().controlSize(.small).frame(width: 18)
                    } else {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(.green).frame(width: 18)
                    }
                    Text(step).foregroundStyle(isCurrent ? .primary : .secondary)
                }
            }
            Spacer()
            if model.errorMessage != nil {
                StepFooter {
                    Button("Try Again") { model.start { await model.createServer() } }
                }
            }
        }
    }
}

private struct OtherVPSStep: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        VStack(alignment: .leading, spacing: 10) {
            StepHeader(symbol: "terminal", title: "Install the relay on your VPS",
                       subtitle: model.consoleURL == nil
                           ? "Open the web console of your VPS provider, paste this command and press Return. It needs Ubuntu or Debian."
                           : "On the droplet page in your browser, click Console, paste this command and press Return.")
            if let command = model.relayCommand?.command {
                HStack(alignment: .top) {
                    Text(command)
                        .font(.system(.callout, design: .monospaced))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Button {
                        NSPasteboard.general.clearContents()
                        NSPasteboard.general.setString(command, forType: .string)
                    } label: {
                        Label("Copy", systemImage: "doc.on.doc")
                    }
                    if let consoleURL = model.consoleURL {
                        Button {
                            NSWorkspace.shared.open(consoleURL)
                        } label: {
                            Label("Droplet Page", systemImage: "safari")
                        }
                    }
                }
                .padding(12)
                .background(.background.opacity(0.6), in: RoundedRectangle(cornerRadius: 8))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(.separator))
            } else if model.isBusy {
                ProgressView().controlSize(.small)
            }
            Text(model.consoleURL == nil ? "When it finishes, type the IPv4 address of your VPS:" : "When it finishes, click Verify. Droplet address:")
                .padding(.top, 10)
            TextField("203.0.113.10", text: $model.vpsAddress)
                .textFieldStyle(.roundedBorder)
                .frame(width: 220)
            Spacer()
            StepFooter {
                Button("Verify") { model.start { await model.verifyOtherVPS() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(model.vpsAddress.isEmpty || model.relayCommand == nil || model.isBusy)
            }
        }
    }
}

private struct PasteLinkStep: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        VStack(alignment: .leading, spacing: 10) {
            StepHeader(symbol: "link", title: "Paste your relay link",
                       subtitle: "The link starts with ss:// and uses 2022-blake3-aes-256-gcm.")
            TextField("ss://...", text: $model.pastedLink)
                .textFieldStyle(.roundedBorder)
            Spacer()
            StepFooter {
                Button("Verify") { model.start { await model.verify(link: model.pastedLink, provider: .link, name: "Your relay") } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!model.pastedLink.hasPrefix("ss://") || model.isBusy)
            }
        }
    }
}

private struct VerifyingStep: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            StepHeader(symbol: "stethoscope", title: "Checking your relay",
                       subtitle: "Relay Desk sends a test over TCP and UDP through the relay.")
            if model.isBusy {
                HStack(spacing: 10) {
                    ProgressView().controlSize(.small)
                    Text("Testing TCP and UDP...").foregroundStyle(.secondary)
                }
            }
            Spacer()
            if model.errorMessage != nil, let link = model.link {
                StepFooter {
                    Button("Try Again") { model.start { await model.verify(link: link, provider: model.provider ?? .link, name: model.serverName) } }
                }
            }
        }
    }
}

private struct ConnectedStep: View {
    @Environment(AppModel.self) private var model
    var close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            StepHeader(symbol: "checkmark.seal.fill", title: "Connected",
                       subtitle: "Your relay carries Discord's TCP and UDP traffic.")
            if let report = model.report {
                ReportView(report: report)
            }
            Label("Relay Desk lives in the menu bar. Routing on macOS needs the signed network extension (coming soon).",
                  systemImage: "menubar.rectangle")
                .font(.callout).foregroundStyle(.secondary)
            Spacer()
            HStack {
                Spacer()
                Button("Done", action: close).keyboardShortcut(.defaultAction)
            }
        }
    }
}

struct ReportView: View {
    var report: DoctorReport

    var body: some View {
        Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 8) {
            row("TCP through the relay", value: "\(report.tcpMs) ms", symbol: "arrow.left.arrow.right")
            row("UDP through the relay", value: "\(report.udpMs) ms", symbol: "dot.radiowaves.left.and.right")
            row("Internet sees you as", value: report.egressIP, symbol: "globe")
        }
        .padding(14)
        .background(.background.opacity(0.6), in: RoundedRectangle(cornerRadius: 10))
        .overlay(RoundedRectangle(cornerRadius: 10).strokeBorder(.separator))
    }

    private func row(_ title: String, value: String, symbol: String) -> some View {
        GridRow {
            Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
            Label(title, systemImage: symbol)
            Text(value).monospacedDigit().textSelection(.enabled).foregroundStyle(.secondary)
        }
    }
}
