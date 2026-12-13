import AppKit
import Foundation

/// Reopens Discord through the relay. The bundled helper needs root for the firewall and the relay
/// device, so macOS asks for an administrator password; the helper restores both when Discord closes.
enum Routing {
    static let discordID = "com.hnc.Discord"
    /// The helper looks for this file next to the hand-over file to tell a user stop from Discord restarting itself.
    private static let stopFile = FileManager.default.temporaryDirectory.appendingPathComponent("relay-desk.stop")

    private struct HandOver: Encodable {
        var link: String
        var discord: String
        var start_on_login = false
    }

    /// Returns when the routed Discord closes. A cancelled password prompt is not an error.
    static func run(link: String, discord: URL) async throws {
        guard let helper = Bundle.main.url(forAuxiliaryExecutable: "relay-desk") else {
            throw HelperError(errorDescription: "Relay Desk is incomplete. Install it again.")
        }
        // The helper reads and deletes this file; it carries the relay key, so only the user can read it.
        let handOver = FileManager.default.temporaryDirectory.appendingPathComponent("relay-desk-\(UUID().uuidString).json")
        let contents = try JSONEncoder().encode(HandOver(link: link, discord: discord.path))
        guard FileManager.default.createFile(atPath: handOver.path, contents: contents, attributes: [.posixPermissions: 0o600]) else {
            throw HelperError(errorDescription: "Could not prepare the relay settings.")
        }
        defer { try? FileManager.default.removeItem(at: handOver) }
        try? FileManager.default.removeItem(at: stopFile)

        // The values travel as arguments, so nothing in them is read as AppleScript or shell.
        // Variable names must not be AppleScript commands: `launch` made the script fail.
        let script = [
            "on run argv",
            "set helperCommand to (quoted form of item 1 of argv) & \" --macos-launch \" & (quoted form of item 2 of argv)",
            "set desktopUser to (quoted form of item 3 of argv) & \" \" & (quoted form of item 4 of argv)",
            "do shell script helperCommand & \" \" & desktopUser with prompt \"Relay Desk routes Discord through your relay.\" with administrator privileges",
            "end run",
        ]
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
        process.arguments = script.flatMap { ["-e", $0] } + [helper.path, handOver.path, NSUserName(), NSHomeDirectory()]
        let errors = Pipe()
        process.standardOutput = FileHandle.nullDevice
        process.standardError = errors
        try await withCheckedThrowingContinuation { (finished: CheckedContinuation<Void, Error>) in
            process.terminationHandler = { _ in finished.resume() }
            do { try process.run() } catch { finished.resume(throwing: error) }
        }
        guard process.terminationStatus != 0 else { return }
        let failure = String(decoding: errors.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        let isCancelledPrompt = failure.contains("(-128)")
        if isCancelledPrompt { return }
        throw HelperError(errorDescription: helperMessage(in: failure))
    }

    /// osascript reports `7:312: execution error: <what the helper printed> (1)`.
    private static func helperMessage(in failure: String) -> String {
        let text = failure.trimmingCharacters(in: .whitespacesAndNewlines)
        let message = text.components(separatedBy: "execution error: ").last ?? text
        return message.replacingOccurrences(of: #" \(-?\d+\)$"#, with: "", options: .regularExpression)
    }

    @MainActor static func stop() async {
        FileManager.default.createFile(atPath: stopFile.path, contents: nil)
        await quitDiscord()
    }

    /// Discord keeps one instance, so the regular one has to close before the routed one opens.
    @MainActor static func quitDiscord() async {
        let running = NSRunningApplication.runningApplications(withBundleIdentifier: discordID)
        running.forEach { $0.terminate() }
        var waitedTenths = 0
        while running.contains(where: { !$0.isTerminated }), waitedTenths < 50 {
            try? await Task.sleep(for: .milliseconds(100))
            waitedTenths += 1
        }
        running.filter { !$0.isTerminated }.forEach { $0.forceTerminate() }
    }
}
