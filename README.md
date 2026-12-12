# Relay Desk

Relay Desk routes Phoenix or Discord TCP and UDP traffic through your own VPS. Use it to try a different network route when voice calls, video, or screen sharing fail. On Windows, it targets the selected client executable. On Linux, it launches the client in an isolated network session. Other apps keep their usual connection. The native desktop interface is written in Rust with [Rune](https://github.com/anomalyco/rune) and takes its visual cues from [shadcn/ui](https://ui.shadcn.com/).

## Downloads

[Download the latest release](https://github.com/0xkuze/relay-desk/releases/latest)

Choose the archive for your operating system and processor. `SHA256SUMS.txt` contains the checksum for each download.

| Operating system | 64-bit Intel or AMD | 64-bit ARM | Routing support |
| --- | --- | --- | --- |
| Windows 11 | `x86_64-pc-windows-msvc.zip` | `aarch64-pc-windows-msvc.zip` | Includes the signed WinDivert 2.2.2 driver. Routing works on x64 only; WinDivert has no ARM64 driver, so the ARM64 build provides the interface only. |
| Linux | `x86_64-unknown-linux-gnu.tar.gz` | `aarch64-unknown-linux-gnu.tar.gz` | Uses a network namespace. Binaries are built on Ubuntu 24.04 and require compatible libraries. |
| macOS | `x86_64-apple-darwin.tar.gz` | `aarch64-apple-darwin.tar.gz` | The macOS binary provides the native interface. Routing Discord requires the Linux build in a VM. |

## Setup

1. Use a Linux VPS you control. Follow the [guide to install the relay and generate `client.json`](tools/phoenix-relay/README.md#1-generate-the-configuration-files). The server runs Shadowsocks with TCP and UDP and restricts access by source IP. Keep the profile and credentials private.
2. Download and extract the archive for your platform, then open `relay-desk` or `relay-desk.exe`. Import `client.json` under **VPS profile** and select the Phoenix or Discord executable.
3. Follow the steps for your platform and test voice, video, and screen sharing with another person. Feature availability also depends on Discord, your account, and your client.

### Windows

Keep `WinDivert.dll` and `WinDivert64.sys` in the same folder as `relay-desk.exe`; setup installs them with it. Enable **Start with Windows** to start the relay when you sign in. Click **Save settings** and approve the Windows prompt. Once the status reads **Connected · Discord only**, open the client. You can close Relay Desk and leave the relay running in the background. Click **Stop** to pause it. While the relay runs, Discord's traffic never falls back to your regular connection: if the VPS is unreachable, Discord cannot connect until it is back or you click **Stop**.

If you used Relay Desk 0.1 with ProxiFyre, saving settings restores the ProxiFyre profile Relay Desk replaced. You can then uninstall ProxiFyre.

When upgrading from 0.1.0, click **Save settings** in the new build to update the background worker.

If your public IPv4 address changes and the VPS filters access by IP, follow the server setup guide to update its access control list (ACL).

### Linux

Install `iproute2`, `nftables`, `slirp4netns`, `sing-box` 1.14.5, and `pkexec`. Your system also needs `/dev/net/tun` and the `libxkbcommon` and `libwayland-client` desktop libraries. Quit any running Discord instance and click **Open isolated Discord**. The launcher creates a separate network session and runs the client under your regular desktop account. Your system may ask for authorization. Launch the client from Relay Desk whenever you want to use the VPS.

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
