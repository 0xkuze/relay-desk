# Changelog

## Unreleased

- First-run wizard: create a DigitalOcean relay from the app (browser sign-in, region by latency, plan), install the relay on any VPS with one pasted command, or paste an `ss://` link. Settings can remove the DigitalOcean server.
- DigitalOcean: after sign-in, pick a droplet you already have instead of creating one. Relay Desk opens the relay port and opens the droplet page so you paste the install command in its console.
- Built-in TCP and UDP diagnostics through the relay, from the app or `relay-desk --doctor <link>`.
- Shadowsocks 2022 relay with key-only access; the server refuses private and metadata destinations. `client.json` and the source IP allowlist are gone.
- Windows: bundled WinDivert engine routes only Discord's traffic; ProxiFyre is no longer needed. The app lives in the tray.
- Linux: the relay runs inside Relay Desk with cgroup v2 and nftables; sing-box and slirp4netns are no longer needed.
- macOS: native menu bar app for setup and diagnostics.
- macOS: routing beta. The menu bar switch reopens Discord through the relay using the pf firewall and a utun device; it asks for an administrator password. It works with WARP connected; some connections can still bypass the relay when VPN software is installed.
- Removed the Node relay tools.

## 0.1.1

- Use English throughout the desktop interface, command-line tools, diagnostics, and documentation.
- Display English status messages when upgrading from the 0.1.0 Windows background worker.

## 0.1.0

- Desktop interface to import the VPS profile, select the client executable, and check relay status.
- Encrypted TCP and UDP relay for Phoenix or Discord. Windows includes a background worker and an option to start at sign-in. Linux launches the client in a network namespace.
- Builds for Windows, Linux, and macOS on x86_64 and ARM64. Routing on macOS requires the Linux build in a VM.
- Relay setup and diagnostic tools for a Linux VPS.
