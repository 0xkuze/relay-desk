# Phoenix Relay

Phoenix Relay is an encrypted TCP and UDP proxy for a desktop client. It uses the same relay for chat, calls, camera, and streaming. Discord can assign different destinations to each session. These tools configure the transport and verify that traffic exits through the VPS. Video availability also depends on Discord, your account, and your client.

## Compatibility

| Platform | How traffic is scoped | Status |
|---|---|---|
| Windows 11 x64 | ProxiFyre targets one executable by its full path. System proxy settings and VPN interfaces are outside this setup. | Tested on Windows 11 x64. `doctor` checks the relay and `Check` verifies the local listeners. |
| Linux x64 or ARM64 with Bash 5.1+ | A dedicated network namespace contains sing-box, the outbound firewall, and the virtual interface. | TCP and UDP were verified on Debian 13 x64. Screen capture and ARM64 still need testing in your environment. |
| Intel or Apple Silicon Mac | The client and isolated session run inside a Linux VM. | The VM keeps its network configuration separate from macOS. You can share windows from the guest. |
| Android, iOS, and other platforms | SOCKS5 can serve apps that support both TCP and UDP over SOCKS. Transparent routing on mobile devices typically requires the system VPN API or device management. | Unsupported by the desktop installer. |

Phoenix downloads and availability vary by platform. If you already have Phoenix or Discord installed, use its actual executable. [Sunbird platform support](https://sunbird.tools/)

## 1. Generate the configuration files

Install Node.js 20 or later, `tar`, and OpenSSH. Run the commands from this directory. In the examples, replace `VPS_IP` with the public IPv4 address of your VPS, `CLIENT_IP` with the public IPv4 address you will connect from, and `user` with your SSH username. Run `echo "$SSH_CONNECTION"` on the VPS to see the IP address of your SSH connection. The first value is usually `CLIENT_IP` if SSH used the same connection.

```sh
node relay.mjs init --server VPS_IP --client-ip CLIENT_IP
```

The command creates `private/` and generates a random 32-byte key. Both `client.json` and `server.json` contain the same key. Keep both files private. `clients.acl` restricts the relay to the client's public IPv4 address and blocks private and metadata destinations. If the client's IP changes, update the entry under `[white_list]` and rerun the server installer with the same files. Use `--server-port 18488` when creating an additional profile if port 18388 is already in use on the VPS.

## 2. Install the server

Use a Linux VPS with systemd, Node.js, and a port available on both **TCP and UDP**. If your provider has a firewall, allow both protocols on that port only from `CLIENT_IP/32`. Keep your existing SSH rule and verify the VPS's SSH fingerprint with your provider before connecting for the first time.

```sh
ssh user@VPS_IP 'umask 077; mkdir -p relay-setup'
scp -r relay.mjs releases.json server private/server.json private/clients.acl user@VPS_IP:relay-setup/
ssh user@VPS_IP
```

On the VPS, run the following commands.

```sh
cd ~/relay-setup
chmod 600 server.json
node relay.mjs fetch --tool ssserver
sudo bash server/install.sh bin/ssserver server.json clients.acl
sudo systemctl status phoenix-media-relay.service --no-pager
```

The installation uses a dynamic service account and credentials protected by systemd. If installation fails, the installer restores the previous service files. To stop and disable the service, run `sudo systemctl disable --now phoenix-media-relay.service`. SSH and cloud firewall rules are managed separately. [Shadowsocks Rust access control lists](https://github.com/shadowsocks/shadowsocks-rust/tree/v1.25.0#acl)

## 3. Connect the client

This section covers operating and diagnosing the relay from a terminal. Follow the [Relay Desk setup guide](../../README.md#setup) to configure the profile from the desktop app.

### Windows

Install PowerShell 7 and use the official installer for ProxiFyre 2.7.0 x64 and its driver. Quit Phoenix completely, including from the system tray, then run the following commands in a regular terminal.

```powershell
node .\relay.mjs fetch --tool sslocal
node .\relay.mjs start
```

Leave that terminal open and verify the proxy in a second terminal.

```powershell
node .\relay.mjs doctor
node .\relay.mjs scope-check
pwsh -File .\windows.ps1 -Action Preview
```

Then run these commands in **PowerShell 7 as administrator**.

```powershell
pwsh -File .\windows.ps1 -Action Apply
pwsh -File .\windows.ps1 -Action Check
```

Open Phoenix as usual. For a different Discord installation, pass `-Executable 'C:\path\to\Discord.exe'` to `Preview`, `Apply`, and `Check`. On computers with more than one adapter, you can also specify `-InterfaceAlias 'Ethernet'` and `-LocalAddress '192.168.1.50'`. Choose an adapter on a trusted network.

The firewall rule allows changing remote IP addresses because ProxiFyre preserves that address in locally redirected packets. It applies only to the **ProxiFyre** binary, the two active redirect ports, and the selected adapter and local IPv4 address. The ports change when ProxiFyre restarts. If the adapter, local IP address, or service changes, close Phoenix and run **Apply** again. The profile uses IPv4 and the usual Windows DNS settings. To restore the previous configuration, run `pwsh -File .\windows.ps1 -Action Restore` as administrator and reopen the client. [ProxiFyre installer and listeners](https://github.com/wiresock/proxifyre/blob/v2.7.0/docs/installer.md)

If ProxiFyre is already running with the selected executable and TCP and UDP SOCKS proxy, use `-Action Apply -KeepRunning` to update the firewall rules for the active ports. This keeps the application and service running during a call.

### Linux

Install `iproute2`, `nftables`, `slirp4netns`, `runuser`, and Node.js, and ensure `/dev/net/tun` is available. On Debian or Ubuntu, the packages are typically `iproute2 nftables slirp4netns util-linux nodejs`. Check that `node --version` reports version 20 or later. Quit any running client instances.

```sh
node relay.mjs fetch --tool sing-box
node relay.mjs linux-config --output private/linux.json
sudo bash linux/run.sh bin/sing-box private/linux.json -- "$(command -v node)" "$PWD/relay.mjs" doctor --config "$PWD/private/client.json" --direct
```

After running the diagnostics, start the client's actual executable or launcher inside the session.

```sh
sudo --preserve-env=DISPLAY,WAYLAND_DISPLAY,XDG_RUNTIME_DIR,DBUS_SESSION_BUS_ADDRESS,XAUTHORITY \
  bash linux/run.sh bin/sing-box private/linux.json -- /path/to/launcher
```

The script runs the client as the desktop user. The session sends DNS over HTTPS through the relay. The session's outbound policy blocks direct traffic if sing-box stops. Keep the terminal open while using the client and quit the client normally when finished. [Network namespaces with slirp4netns](https://github.com/rootless-containers/slirp4netns/blob/master/slirp4netns.1.md) · [sing-box TUN interface](https://sing-box.sagernet.org/configuration/inbound/tun/)

### macOS

Use a Linux VM with NAT networking. Install the client in the VM and follow the Linux steps from the guest. On Apple Silicon, pick a compatible Linux ARM64 client. Test the guest's microphone and graphics acceleration, which depend on the hypervisor.

## 4. Test voice and video

Test with another person. Join the direct call, group call, and voice channel you want to use and verify that each shows **Voice Connected**. In each session, check audio in both directions, watch a stream, then share a window at 720p and 30 FPS. **LIVE** indicates that the session was announced. Ask the viewer to confirm they can see your stream.

| Symptom | What to check |
|---|---|
| `doctor` passes TCP but fails UDP | Check the provider firewall's UDP rule and the ACL, and confirm the client's IPv4 address still matches. OpenSSH `-D` forwarding only carries TCP. |
| `doctor` passes both checks and Phoenix stays at **RTC Connecting** | Run `windows.ps1 -Action Check` and confirm you opened the selected executable. On Linux, relaunch the client inside the namespace. |
| You can watch a stream, but your own shows **2007** | Look for `no IP discovery answer` or `stream-reconnecting` in the log. If present, diagnose the UDP route before changing the resolution or encoder. If frames are encoded and sent, check with a viewer. |
| You see **2012** while watching, or a regional notice | Error 2012 indicates a timeout while starting playback. Discord also documents a regional restriction on sending and watching video. Verify video in the client after the TCP and UDP checks pass. |

[Discord error codes](https://support.discord.com/hc/en-us/articles/30952914470807) · [Video availability in Brazil](https://support.discord.com/hc/en-us/articles/42704051358359)

### What `doctor` checks

`doctor` verifies that a validated HTTPS request exits through the VPS's IPv4 address and that a SOCKS5 UDP request receives a reply from a public resolver. Use `--direct` to check the current network environment, such as the Linux namespace. The checks cover network connectivity. If your VPS uses different inbound and outbound IP addresses, provide its public outbound IPv4 address with `--expect-ip`.

Run `node relay.mjs scope-check` in a regular host terminal outside the isolated session. Confirm that this process uses an HTTPS route with an egress IP different from the VPS's. On Windows, also run `windows.ps1 -Action Check`.

### Project files

- `relay.mjs` generates profiles and keys, verifies downloaded binaries, and tests TCP and UDP.
- `windows.ps1` previews, applies, checks, and restores the Windows profile.
- `linux/run.sh` creates and removes the isolated network session.
- `server/` installs the Linux relay as a service and preserves the previous configuration if installation fails.
- `releases.json` pins third-party binary versions and hashes. The tools download those binaries as needed and generate private profiles and credentials locally.
