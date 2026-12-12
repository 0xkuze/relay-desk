#!/usr/bin/env bash
# Installs the Relay Desk relay (Shadowsocks 2022, TCP and UDP) as a systemd service.
# Usage: sudo bash install.sh <port> <base64-32-byte-key>
# Relay Desk runs this through cloud-init on DigitalOcean, or shows it as a command to paste on any VPS.
set -euo pipefail

port=${1:-}
key=${2:-}
if [[ $EUID != 0 || ! $port =~ ^[0-9]+$ ]] || ((port < 1024 || port > 65535)) || [[ ! $key =~ ^[A-Za-z0-9+/]{43}=$ ]]; then
  echo "Usage: sudo bash install.sh <port 1024-65535> <base64 32-byte key>" >&2
  exit 2
fi

version=v1.25.0
case $(uname -m) in
  x86_64) arch=x86_64 sum=8439bf43c324b0fc273e663d0b1f8926fd8f666cbd1e0fd59b35096f0e778e92 ;;
  aarch64) arch=aarch64 sum=2c24915b56a05effdab5898848bacfbcb625bc277b18febafc7a3aa45f87f3b0 ;;
  *) echo "Unsupported processor: $(uname -m)" >&2; exit 1 ;;
esac
file=shadowsocks-$version.$arch-unknown-linux-musl.tar.xz
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
curl -fsSL --retry 5 -o "$work/$file" "https://github.com/shadowsocks/shadowsocks-rust/releases/download/$version/$file"
echo "$sum  $work/$file" | sha256sum -c --quiet -
tar -xJf "$work/$file" -C "$work" ssserver

install -D -m 0755 "$work/ssserver" /opt/relay-desk/ssserver
id -u relay-desk >/dev/null 2>&1 || useradd --system --no-create-home --shell /usr/sbin/nologin relay-desk
install -d -m 0750 -g relay-desk /etc/relay-desk
umask 027
printf '{"server":"0.0.0.0","server_port":%s,"password":"%s","method":"2022-blake3-aes-256-gcm","mode":"tcp_and_udp","no_delay":true}\n' \
  "$port" "$key" > /etc/relay-desk/server.json
# The key authenticates every client; the list only stops the relay from reaching private and metadata addresses.
cat > /etc/relay-desk/relay.acl <<'ACL'
[proxy_all]

[outbound_block_list]
0.0.0.0/8
10.0.0.0/8
100.64.0.0/10
127.0.0.0/8
169.254.0.0/16
172.16.0.0/12
192.168.0.0/16
224.0.0.0/4
240.0.0.0/4
::1/128
fc00::/7
fe80::/10
ff00::/8
ACL
chown root:relay-desk /etc/relay-desk/server.json /etc/relay-desk/relay.acl
chmod 0640 /etc/relay-desk/server.json /etc/relay-desk/relay.acl

umask 022
cat > /etc/systemd/system/relay-desk.service <<'UNIT'
[Unit]
Description=Relay Desk TCP and UDP relay
After=network-online.target
Wants=network-online.target

[Service]
ExecStart=/opt/relay-desk/ssserver -c /etc/relay-desk/server.json --acl /etc/relay-desk/relay.acl
Restart=always
RestartSec=3
User=relay-desk
Group=relay-desk
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK
CapabilityBoundingSet=

[Install]
WantedBy=multi-user.target
UNIT

# A host firewall blocks the relay even when the cloud firewall allows it; existing droplets often run ufw.
if command -v ufw >/dev/null && ufw status | grep -q "Status: active"; then
  ufw allow "$port" >/dev/null
fi

systemctl daemon-reload
systemctl enable relay-desk.service
systemctl restart relay-desk.service
sleep 2
if ! systemctl is-active --quiet relay-desk.service; then
  journalctl -u relay-desk.service -n 20 --no-pager >&2
  echo "The relay did not start." >&2
  exit 1
fi
echo "Relay Desk relay is running on TCP and UDP port $port."
