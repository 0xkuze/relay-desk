import Foundation

/// One JSON line printed by the bundled `relay-desk` helper. Each command fills the fields it uses.
struct HelperLine: Decodable {
    var token: String?
    var progress: String?
    var link: String?
    var removed: Bool?
    var egress_ip: String?
    var tcp_ms: Int?
    var udp_ms: Int?
    var regions: [Region]?
    var plans: [Plan]?
    var droplets: [Droplet]?
    var console: String?
    var port: Int?
    var key: String?
    var command: String?
}

struct Region: Decodable, Hashable {
    var slug: String
    var name: String
    var latency_ms: Int?
}

struct Droplet: Decodable, Hashable {
    var id: Int
    var name: String
    var region: String
    var ip: String
}

struct Plan: Decodable, Hashable {
    var slug: String
    var price_monthly: Double
    var transfer_tb: Double
}

struct HelperError: LocalizedError {
    var errorDescription: String?
}

/// Runs the Rust helper; networking, DigitalOcean and the relay doctor all live there.
enum Helper {
    static func run(_ arguments: [String], token: String? = nil, secrets: [String: String] = [:], onProgress: (String) -> Void = { _ in }) async throws -> HelperLine {
        if Fixtures.isEnabled, let canned = try await Fixtures.response(arguments, onProgress: onProgress) {
            return canned
        }
        let process = Process()
        process.executableURL = Bundle.main.url(forAuxiliaryExecutable: "relay-desk")
        process.arguments = arguments
        var environment = ProcessInfo.processInfo.environment
        // The DigitalOcean token and the relay key only travel through the environment, never the command line or disk.
        environment["DIGITALOCEAN_TOKEN"] = token
        environment.merge(secrets) { _, secret in secret }
        process.environment = environment
        let output = Pipe()
        let errors = Pipe()
        process.standardOutput = output
        process.standardError = errors

        return try await withTaskCancellationHandler {
            try process.run()
            var result: HelperLine?
            for try await line in output.fileHandleForReading.bytes.lines {
                let decoded = try JSONDecoder().decode(HelperLine.self, from: Data(line.utf8))
                if let step = decoded.progress {
                    onProgress(step)
                } else {
                    result = decoded
                }
            }
            process.waitUntilExit()
            let message = String(decoding: errors.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
            guard process.terminationStatus == 0, let result else {
                throw HelperError(errorDescription: message.isEmpty ? "Relay Desk stopped unexpectedly." : message.trimmingCharacters(in: .whitespacesAndNewlines))
            }
            return result
        } onCancel: {
            process.terminate()
        }
    }
}

/// Canned DigitalOcean responses for `--fixtures` runs (screenshots and UI work without an account).
/// The doctor and the relay commands always run for real.
enum Fixtures {
    static let isEnabled = CommandLine.arguments.contains("--fixtures")

    static func response(_ arguments: [String], onProgress: (String) -> Void) async throws -> HelperLine? {
        switch arguments.first {
        case "--do-sign-in":
            try await Task.sleep(for: .seconds(3))
            return HelperLine(token: "fixture-token")
        case "--do-options":
            let regions = [("nyc1", "New York 1", 38), ("nyc3", "New York 3", 41), ("tor1", "Toronto 1", 52),
                           ("sfo3", "San Francisco 3", 96), ("ams3", "Amsterdam 3", 182), ("fra1", "Frankfurt 1", 191),
                           ("lon1", "London 1", 176), ("sgp1", "Singapore 1", 318)]
                .map { Region(slug: $0.0, name: $0.1, latency_ms: $0.2) }
                .sorted { ($0.latency_ms ?? .max) < ($1.latency_ms ?? .max) }
            let plans = [Plan(slug: "s-1vcpu-512mb-10gb", price_monthly: 4, transfer_tb: 0.5),
                         Plan(slug: "s-1vcpu-1gb", price_monthly: 6, transfer_tb: 1)]
            let droplets = [Droplet(id: 41, name: "web-app", region: "New York 1", ip: "203.0.113.21"),
                            Droplet(id: 42, name: "bot-runner", region: "San Francisco 3", ip: "203.0.113.22")]
            return HelperLine(regions: regions, plans: plans, droplets: droplets)
        case "--do-open-port":
            return HelperLine(console: "https://cloud.digitalocean.com/droplets/\(arguments[1])")
        case "--do-create":
            for step in ["Creating the server", "Opening the relay port", "Starting the server", "Installing the relay"] {
                onProgress(step)
                try await Task.sleep(for: .seconds(2))
            }
            return HelperLine(link: ProcessInfo.processInfo.environment["RELAY_DESK_FIXTURE_LINK"] ?? "")
        case "--do-remove-all":
            return HelperLine(removed: true)
        default:
            return nil
        }
    }
}
