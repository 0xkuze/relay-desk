import AppKit
import Foundation
import Observation
import ServiceManagement

enum WizardStep {
    case choose, doSignIn, doServers, doPlan, doCreating, otherVPS, pasteLink, verifying, connected
}

enum RoutingState {
    case off, on, stopping
}

enum Provider: String {
    case digitalOcean, otherVPS, link
}

struct DoctorReport {
    var egressIP: String
    var tcpMs: Int
    var udpMs: Int
}

@MainActor @Observable
final class AppModel {
    var link: String? = Keychain.readLink()
    var step = WizardStep.choose
    var isBusy = false
    var errorMessage: String?

    // DigitalOcean path. The token stays in memory only; DigitalOcean expires it after an hour.
    private var token: String?
    private var tokenIssuedAt = Date.distantPast
    var regions: [Region] = []
    var plans: [Plan] = []
    var regionSlug: String?
    var planSlug = "s-1vcpu-512mb-10gb"
    var progressSteps: [String] = []
    var droplets: [Droplet] = []
    var dropletID: Int?

    // Another VPS path.
    var relayCommand: HelperLine?
    var vpsAddress = ""
    /// Set when the relay goes on a droplet the user already has; its page has the web console.
    var consoleURL: URL?
    var vpsName = "Your VPS"

    var pastedLink = ""
    var report: DoctorReport?

    // Settings window.
    var isShowingDiagnostics = DebugLaunch.screen == "diagnostics"
    var isConfirmingRemoval = false
    var diagnosticsFailure: String?

    var provider: Provider? {
        get { UserDefaults.standard.string(forKey: "provider").flatMap(Provider.init) }
        set { UserDefaults.standard.set(newValue?.rawValue, forKey: "provider") }
    }

    var serverName: String {
        get { UserDefaults.standard.string(forKey: "serverName") ?? "Your VPS" }
        set { UserDefaults.standard.set(newValue, forKey: "serverName") }
    }

    var host: String? {
        guard let link, let address = link.split(separator: "@").last?.split(separator: "#").first else { return nil }
        return address.split(separator: ":").first.map(String.init)
    }

    var selectedPlan: Plan? { plans.first { $0.slug == planSlug } }

    private var task: Task<Void, Never>?

    /// Runs one flow at a time; starting another or going back cancels the running helper.
    func start(_ work: @escaping () async -> Void) {
        task?.cancel()
        task = Task { await work() }
    }

    func cancel() {
        task?.cancel()
        isBusy = false
    }

    private func perform(_ work: () async throws -> Void) async {
        isBusy = true
        errorMessage = nil
        defer { isBusy = false }
        do {
            try await work()
        } catch is CancellationError {
        } catch {
            errorMessage = error.localizedDescription
        }
    }

    func startOver() {
        cancel()
        step = .choose
        errorMessage = nil
    }

    // MARK: DigitalOcean

    private func validToken() async throws -> String {
        if let token, Date().timeIntervalSince(tokenIssuedAt) < 55 * 60 {
            return token
        }
        let signedIn = try await Helper.run(["--do-sign-in"])
        guard let token = signedIn.token else { throw HelperError(errorDescription: "DigitalOcean did not return a sign-in.") }
        self.token = token
        tokenIssuedAt = Date()
        return token
    }

    func signIn() async {
        step = .doSignIn
        await perform {
            let token = try await validToken()
            let options = try await Helper.run(["--do-options"], token: token)
            regions = options.regions ?? []
            plans = options.plans ?? []
            regionSlug = regions.first?.slug
            droplets = options.droplets ?? []
            dropletID = droplets.first?.id
            step = droplets.isEmpty ? .doPlan : .doServers
        }
    }

    func createServer() async {
        step = .doCreating
        progressSteps = []
        await perform {
            let created = try await Helper.run(["--do-create", regionSlug ?? "", planSlug], token: try await validToken()) { step in
                progressSteps.append(step)
            }
            guard let link = created.link else { throw HelperError(errorDescription: "DigitalOcean did not return the relay.") }
            // Save before verifying: the server is already billed, so its link must never be lost.
            try save(link: link, provider: .digitalOcean, name: regions.first { $0.slug == regionSlug }?.name ?? "DigitalOcean")
        }
        if errorMessage == nil, let link {
            await verify(link: link, provider: .digitalOcean, name: serverName)
        }
    }

    func removeServer() async {
        await perform {
            _ = try await Helper.run(["--do-remove-all"], token: try await validToken())
            Keychain.deleteLink()
            link = nil
            provider = nil
            report = nil
            step = .choose
        }
    }

    // MARK: Another VPS and pasted links

    func prepareOtherVPS() async {
        step = .otherVPS
        consoleURL = nil
        vpsName = "Your VPS"
        await perform { try await makeRelayCommand() }
    }

    private func makeRelayCommand() async throws {
        if relayCommand == nil {
            relayCommand = try await Helper.run(["--new-relay-command"])
        }
    }

    /// Installs the relay next to what an existing droplet runs: opens its port, then the user
    /// pastes the command in the droplet's web console.
    func useDroplet() async {
        guard let droplet = droplets.first(where: { $0.id == dropletID }) else { return }
        await perform {
            try await makeRelayCommand()
            guard let port = relayCommand?.port else { return }
            let opened = try await Helper.run(["--do-open-port", String(droplet.id), String(port)], token: try await validToken())
            vpsAddress = droplet.ip
            vpsName = droplet.name
            consoleURL = opened.console.flatMap(URL.init(string:))
            step = .otherVPS
            if let consoleURL { NSWorkspace.shared.open(consoleURL) }
        }
    }

    func verifyOtherVPS() async {
        guard let relayCommand, let port = relayCommand.port, let key = relayCommand.key else { return }
        await perform {
            let built = try await Helper.run(["--link", vpsAddress, String(port)], secrets: ["RELAY_DESK_KEY": key])
            pastedLink = built.link ?? ""
        }
        if errorMessage == nil {
            await verify(link: pastedLink, provider: .otherVPS, name: vpsName)
        }
    }

    // MARK: Doctor

    func verify(link newLink: String, provider newProvider: Provider, name: String) async {
        let previousStep = step
        step = .verifying
        await perform {
            report = try await runDoctor(link: newLink)
            try save(link: newLink, provider: newProvider, name: name)
            step = .connected
        }
        if errorMessage != nil, previousStep != .doCreating {
            step = previousStep
        }
    }

    func runDoctor(link: String) async throws -> DoctorReport {
        let result = try await Helper.run(["--doctor"], secrets: ["RELAY_DESK_LINK": link])
        return DoctorReport(egressIP: result.egress_ip ?? "", tcpMs: result.tcp_ms ?? 0, udpMs: result.udp_ms ?? 0)
    }

    func runDiagnostics() async {
        guard let link else { return }
        report = nil
        diagnosticsFailure = nil
        do {
            report = try await runDoctor(link: link)
        } catch {
            diagnosticsFailure = error.localizedDescription
        }
    }

    func refreshReport() async {
        guard let link else { return }
        report = try? await runDoctor(link: link)
    }

    private func save(link newLink: String, provider newProvider: Provider, name: String) throws {
        try Keychain.save(link: newLink)
        link = newLink
        provider = newProvider
        serverName = name
    }

    // MARK: System

    var startsAtLogin: Bool {
        get { SMAppService.mainApp.status == .enabled }
        set {
            do {
                if newValue { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
            } catch {
                errorMessage = "Could not change the login item: \(error.localizedDescription)"
            }
        }
    }

    private var discordApp: URL? {
        NSWorkspace.shared.urlForApplication(withBundleIdentifier: Routing.discordID)
    }

    var isDiscordInstalled: Bool { discordApp != nil }

    var isDiscordRunning: Bool {
        !NSRunningApplication.runningApplications(withBundleIdentifier: Routing.discordID).isEmpty
    }

    // MARK: Routing

    var routing = RoutingState.off
    var routingError: String?

    /// Turning it on reopens Discord through the relay. Turning it off closes Discord; the helper
    /// then restores the firewall and the switch can be used again.
    func setRouting(_ isOn: Bool) {
        if Fixtures.isEnabled {
            routing = isOn ? .on : .off
            return
        }
        guard isOn else {
            routing = .stopping
            // Repeats because Discord may only open after a password prompt that was still on screen.
            Task {
                while routing == .stopping {
                    await Routing.stop()
                    try? await Task.sleep(for: .seconds(1))
                }
            }
            return
        }
        guard let link, let discord = discordApp.flatMap({ Bundle(url: $0)?.executableURL }) else { return }
        routing = .on
        routingError = nil
        Task {
            do {
                await Routing.quitDiscord()
                try await Routing.run(link: link, discord: discord)
            } catch {
                let wasStoppedByUser = routing == .stopping
                if !wasStoppedByUser { routingError = error.localizedDescription }
            }
            routing = .off
        }
    }
}
