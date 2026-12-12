// swift-tools-version: 5.10
import PackageDescription

let package = Package(
    name: "RelayDesk",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(name: "RelayDesk", path: "Sources/RelayDesk")
    ]
)
