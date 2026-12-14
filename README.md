# Relay Desk

Relay Desk sends Discord's TCP and UDP traffic through your own VPS, so voice, video and screen sharing take a different network route when they fail on yours. Only Discord uses the relay; games, browsers and other apps keep their usual connection. Everything runs inside Relay Desk: no proxy apps, VPNs or virtual machines.

The relay is [Shadowsocks 2022](https://shadowsocks.org/doc/sip022.html) (`2022-blake3-aes-256-gcm`) built in through [shadowsocks-rust](https://github.com/shadowsocks/shadowsocks-rust). The Windows and Linux interface is written in Rust with [Rune](https://github.com/anomalyco/rune); the macOS app is SwiftUI and lives in the menu bar.

## Downloads

[Download the latest release](https://github.com/0xkuze/relay-desk/releases/latest)

Choose the archive for your operating system and processor. `SHA256SUMS.txt` contains the checksum for each download.

| Operating system | 64-bit Intel or AMD | 64-bit ARM | Routing |
| --- | --- | --- | --- |
| Windows 11 | `x86_64-pc-windows-msvc.zip` | `aarch64-pc-windows-msvc.zip` | Includes the signed WinDivert 2.2.2 driver. x64 only: WinDivert has no ARM64 driver, so the ARM64 build provides the interface only. |
| Linux | `x86_64-unknown-linux-gnu.tar.gz` | `aarch64-unknown-linux-gnu.tar.gz` | Kernel features only (cgroup v2, nftables, policy routing). Built on Ubuntu 24.04. |
| macOS | `x86_64-apple-darwin.tar.gz` | `aarch64-apple-darwin.tar.gz` | Routing is a beta: it asks for an administrator password and can miss connections when VPN software is installed. |

## Setup

Open Relay Desk. The first-run wizard offers three ways to get a relay:

- **DigitalOcean.** Sign in in your browser, pick a region (sorted by latency from your connection) and a plan, and confirm. Relay Desk creates the droplet and its firewall, installs the relay and checks it, in about two minutes. The droplet is billed to your DigitalOcean account; **Remove server** in Settings deletes it and stops billing.
- **Another VPS.** Copy the one-line command Relay Desk shows, paste it in your provider's web console or SSH session (Ubuntu or Debian, x64 or ARM64), then type the VPS's IPv4 address.
- **I have a link.** Paste an `ss://` link from a relay you already run.

Relay Desk then tests TCP and UDP through the relay and shows the address the internet sees. Select the Discord executable and finish. You can rerun the test from Settings at any time. Feature availability also depends on Discord, your account and your client.

### Windows

Keep `WinDivert.dll` and `WinDivert64.sys` in the same folder as `relay-desk.exe`. Click **Allow and connect** and approve the Windows prompt. Once the status reads **Connected · Discord only**, open Discord. Relay Desk keeps relaying from the tray; enable **Start with Windows** to connect when you sign in. While the relay runs, Discord's traffic never falls back to your own connection: if the VPS is unreachable, Discord cannot connect until it is back or you stop the relay.

If you used Relay Desk 0.1 with ProxiFyre, connecting restores the ProxiFyre profile Relay Desk replaced. You can then uninstall ProxiFyre.

### Linux

Your system needs Linux 5.14 or later with cgroup v2 (the default on current distributions), `iproute2`, `nftables`, `pkexec`, and the `libxkbcommon` and `libwayland-client` libraries. Quit Discord and click **Open Discord**; your system asks for authorization. Relay Desk runs Discord under your desktop account and sends its TCP and UDP traffic through the VPS. If the relay stops, Discord loses its connection instead of falling back to your own. Closing Discord removes every network rule Relay Desk added. DNS lookups use your system resolver.

### macOS

The download contains `RelayDesk.app`; move it to Applications. It is not signed with an Apple Developer ID, so the first time macOS refuses to open it: allow it under System Settings → Privacy & Security → **Open Anyway**.

The menu bar app sets up the relay (DigitalOcean, another VPS or a link), stores the link in your Keychain and runs diagnostics.

Routing is a beta. The switch in the menu bar reopens Discord through the relay: macOS asks for an administrator password, Discord's traffic goes through the relay while it stays open, and quitting Discord restores everything. It uses only what macOS ships (the pf firewall and a utun device), with these limits:

- If VPN software is installed (Tailscale, WARP, ExpressVPN and similar), macOS sometimes does not tell the firewall which app owns a connection, and that connection goes out directly instead of through the relay.
- It works with WARP and similar VPNs connected. If a VPN connects or disconnects while Discord is routed, turn the switch off and on again.

Exact per-app routing needs a network extension signed with an Apple Developer ID.

## Running the server yourself

[`server/install.sh`](server/install.sh) installs the pinned, checksum-verified `ssserver` as a hardened systemd service. It takes a port and a Base64 32-byte key:

```sh
curl -fsSL https://raw.githubusercontent.com/0xkuze/relay-desk/main/server/install.sh | sudo bash -s -- PORT KEY
```

Access is controlled by the key alone. The relay refuses private, loopback and cloud metadata destinations. Rerunning the script replaces the configuration.

## Development and releases

Install Rust 1.100.1 and your platform's native toolchain. On Windows, use Visual Studio Build Tools with the Desktop development with C++ workload. On Ubuntu, install `libxkbcommon-dev`, `libwayland-dev` and `pkg-config`.

```sh
cargo build --release --locked
cargo test
macos/build-app.sh   # macOS menu bar app, signed ad hoc
```

`relay-desk --doctor <ss://link>` tests a relay from the terminal. `scripts/windows-e2e.ps1` runs the Windows routing test; GitHub Actions runs it on manual runs.

GitHub Actions builds all six variants for pull requests, manual runs and version tags. To publish a release, update the version in `Cargo.toml` and `Cargo.lock`, add an entry to the [changelog](CHANGELOG.md), and push a `vX.Y.Z` tag. The workflow verifies that the tag matches the package version and publishes the release once all six downloads are ready.

See the [Rune notices](RUNE-THIRD-PARTY-NOTICES.md) and the included licenses for redistributed dependencies.
