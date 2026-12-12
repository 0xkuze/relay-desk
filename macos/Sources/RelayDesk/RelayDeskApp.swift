import AppKit
import SwiftUI

@main
struct RelayDeskApp: App {
    // Plain `let`: the Command Line Tools ship without the SwiftUI macro plugin that `@State` needs.
    private let model = AppModel()

    var body: some Scene {
        MenuBarExtra {
            PopoverView().environment(model)
        } label: {
            MenuBarLabel().environment(model)
        }
        .menuBarExtraStyle(.window)

        Window("Relay Desk Setup", id: "wizard") {
            WizardView().environment(model)
        }
        .windowResizability(.contentSize)

        Window("Relay Desk Settings", id: "settings") {
            SettingsView().environment(model)
        }
        .windowResizability(.contentSize)

        // Debug: shows the popover content in a normal window, since a menu bar popover is hard to capture.
        Window("Relay Desk", id: "popover") {
            PopoverView().environment(model).background(.regularMaterial)
        }
        .windowResizability(.contentSize)
    }
}

/// The menu bar label exists from launch, so it opens the first window: the wizard on first run, or a debug screen.
private struct MenuBarLabel: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        Image(systemName: model.link == nil ? "arrow.triangle.branch" : "arrow.triangle.swap")
            .task {
                if let appearance = DebugLaunch.appearance {
                    NSApp.appearance = NSAppearance(named: appearance)
                }
                if let screen = DebugLaunch.screen {
                    DebugLaunch.open(screen, model: model, openWindow: openWindow)
                } else if model.link == nil {
                    openWindow(id: "wizard")
                } else {
                    await model.refreshReport()
                    return
                }
                NSApp.activate(ignoringOtherApps: true)
            }
    }
}

/// Launch flags for screenshots and UI work: `--screen <name>`, `--appearance light|dark`, `--fixtures`.
enum DebugLaunch {
    static func value(after flag: String) -> String? {
        let arguments = CommandLine.arguments
        guard let index = arguments.firstIndex(of: flag), index + 1 < arguments.count else { return nil }
        return arguments[index + 1]
    }

    static let screen = value(after: "--screen")

    static var appearance: NSAppearance.Name? {
        switch value(after: "--appearance") {
        case "dark": .darkAqua
        case "light": .aqua
        default: nil
        }
    }

    @MainActor static func open(_ screen: String, model: AppModel, openWindow: OpenWindowAction) {
        let fixtureLink = ProcessInfo.processInfo.environment["RELAY_DESK_FIXTURE_LINK"] ?? ""
        switch screen {
        case "popover":
            openWindow(id: "popover")
            Task { await model.refreshReport() }
            return
        case "settings", "diagnostics":
            openWindow(id: "settings")
            return
        case "do-sign-in": model.step = .doSignIn
        case "do-servers": model.start { await model.signIn() }
        case "do-plan": model.start {
            await model.signIn()
            model.step = .doPlan
        }
        case "do-creating": model.start {
            await model.signIn()
            await model.createServer()
        }
        case "other-vps": model.start { await model.prepareOtherVPS() }
        case "droplet-vps": model.start {
            await model.prepareOtherVPS()
            model.consoleURL = URL(string: "https://cloud.digitalocean.com/droplets/41")
            model.vpsAddress = "203.0.113.21"
        }
        case "link":
            model.pastedLink = fixtureLink
            model.step = .pasteLink
        case "verify": model.start { await model.verify(link: fixtureLink, provider: .link, name: "Test relay") }
        default: break
        }
        openWindow(id: "wizard")
    }
}
