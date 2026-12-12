# Relay Desk

Relay Desk routes Phoenix or Discord TCP and UDP traffic through your own VPS. Use it to try a different network route when voice calls, video, or screen sharing fail. On Windows, it targets the selected client executable. On Linux, it launches the client so that only its traffic goes through the relay. Other apps keep their usual connection. The native desktop interface is written in Rust with [Rune](https://github.com/anomalyco/rune) and takes its visual cues from [shadcn/ui](https://ui.shadcn.com/).

## Downloads

[Download the latest release](https://github.com/0xkuze/relay-desk/releases/latest)

Choose the archive for your operating system and processor. `SHA256SUMS.txt` contains the checksum for each download.

| Operating system | 64-bit Intel or AMD | 64-bit ARM | Routing support |
| --- | --- | --- | --- |
| Windows 11 | `x86_64-pc-windows-msvc.zip` | `aarch64-pc-windows-msvc.zip` | Requires the ProxiFyre driver. Routing has been tested on x64. ARM64 driver compatibility still needs verification. |
| Linux | `x86_64-unknown-linux-gnu.tar.gz` | `aarch64-unknown-linux-gnu.tar.gz` | Uses only kernel features (nftables, policy routing, cgroup v2). Binaries are built on Ubuntu 24.04 and require compatible libraries. |
| macOS | `x86_64-apple-darwin.tar.gz` | `aarch64-apple-darwin.tar.gz` | The macOS binary provides the native interface. Routing Discord requires the Linux build in a VM. |

## Setup

1. Use a Linux VPS you control. Follow the [guide to install the relay and generate `client.json`](tools/phoenix-relay/README.md#1-generate-the-configuration-files). The server runs Shadowsocks with TCP and UDP and restricts access by source IP. Keep the profile and credentials private.
2. Download and extract the archive for your platform, then open `relay-desk` or `relay-desk.exe`. Import `client.json` under **VPS profile** and select the Phoenix or Discord executable.
3. Follow the steps for your platform and test voice, video, and screen sharing with another person. Feature availability also depends on Discord, your account, and your client.

### Windows

Install [ProxiFyre 2.7 and its driver](https://github.com/wiresock/proxifyre/blob/v2.7.0/docs/installer.md). Enable **Start with Windows** to start the relay when you sign in. Click **Save settings** and approve the Windows prompt. Once the status reads **Connected · Discord only**, open the client. You can close Relay Desk and leave the relay running in the background. Click **Stop** to pause it.

When upgrading from 0.1.0, click **Save settings** in the new build to update the background worker.

If your public IPv4 address changes and the VPS filters access by IP, follow the server setup guide to update its access control list (ACL).

### Linux

No extra apps are needed: the relay runs inside Relay Desk. Your system needs `iproute2`, `nftables`, `pkexec`, cgroup v2 (the default on current distributions), and the `libxkbcommon` and `libwayland-client` desktop libraries. Quit any running Discord instance and click **Open isolated Discord**. Relay Desk runs the client under your regular desktop account and sends its TCP and UDP traffic through the VPS. If the relay stops, Discord loses its connection instead of falling back to your own; closing Discord removes every network rule Relay Desk added. Your system may ask for authorization. Launch the client from Relay Desk whenever you want to use the VPS.

### macOS

To use the relay, run Relay Desk and Discord in a Linux VM with NAT networking. Discord can share windows from the guest. The native macOS binary provides the interface and settings.

## Development and releases

Install Rust 1.100.1 and your platform's native toolchain. On Windows, use Visual Studio Build Tools with the Desktop development with C++ workload. On Ubuntu, install `libxkbcommon-dev`, `libwayland-dev`, and `pkg-config`.

```sh
cargo build --release --locked
node --test tools/phoenix-relay/relay.test.mjs
```

GitHub Actions builds all six variants for pull requests, manual runs, and version tags. To publish a release, update the version in `Cargo.toml` and `Cargo.lock`, add an entry to the [changelog](CHANGELOG.md), and push a `vX.Y.Z` tag. The workflow verifies that the tag matches the package version and publishes the release once all six downloads are ready.

See the [Rune notices](RUNE-THIRD-PARTY-NOTICES.md) and the included licenses for redistributed dependencies.
