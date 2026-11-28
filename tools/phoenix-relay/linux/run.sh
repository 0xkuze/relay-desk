#!/usr/bin/env bash
set -euo pipefail

if [[ $EUID != 0 || -z ${SUDO_USER:-} || $SUDO_USER == root || $# -lt 4 || $3 != -- ]]; then
  echo "Usage: sudo --preserve-env=DISPLAY,WAYLAND_DISPLAY,XDG_RUNTIME_DIR,DBUS_SESSION_BUS_ADDRESS,XAUTHORITY bash linux/run.sh <sing-box> <linux-profile> -- <program> [arguments]" >&2
  exit 2
fi
for dependency in ip slirp4netns runuser realpath nft node; do command -v "$dependency" >/dev/null; done
[[ -c /dev/net/tun ]] || { echo "Could not find /dev/net/tun." >&2; exit 1; }
sing=$(realpath -- "$1")
config=$(realpath -- "$2")
shift 3
[[ -x "$sing" && -r "$config" ]]
"$sing" check -c "$config"
relayEndpoint=$(node -e '
  const { readFileSync } = require("node:fs");
  const { isIPv4 } = require("node:net");
  const e = JSON.parse(readFileSync(process.argv[1])).outbounds.find(x => x.type === "shadowsocks");
  if (!e || !isIPv4(e.server) || !Number.isInteger(e.server_port) || e.server_port < 1024 || e.server_port > 65535) process.exit(2);
  console.log(e.server, e.server_port);
' "$config")
read -r relayIp relayPort <<< "$relayEndpoint"

namespace="phoenix-relay-$$"
networkDir="/etc/netns/$namespace"
runtime=$(mktemp -d)
slirpPid=
singPid=
ownedNamespace=false
ownedNetworkDir=false
cleanup() {
  if [[ -n $singPid ]]; then kill "$singPid" 2>/dev/null || true; wait "$singPid" 2>/dev/null || true; fi
  if [[ -n $slirpPid ]]; then kill "$slirpPid" 2>/dev/null || true; wait "$slirpPid" 2>/dev/null || true; fi
  if $ownedNamespace; then ip netns del "$namespace" 2>/dev/null || true; fi
  if $ownedNetworkDir; then rm -f -- "$networkDir/resolv.conf"; rmdir -- "$networkDir"; fi
  rm -f -- "$runtime/slirp.log" "$runtime/sing.log"
  rmdir -- "$runtime"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
ip netns add "$namespace"
ownedNamespace=true
mkdir -p /etc/netns
mkdir "$networkDir"
ownedNetworkDir=true
printf 'nameserver 198.18.74.2\noptions timeout:2 attempts:2\n' > "$networkDir/resolv.conf"
ip -n "$namespace" link set lo up
slirp4netns --configure --disable-host-loopback --mtu=1400 --netns-type=path "/run/netns/$namespace" tap0 >"$runtime/slirp.log" 2>&1 &
slirpPid=$!
for ((i=0; i<30; i++)); do
  kill -0 "$slirpPid" 2>/dev/null || { cat "$runtime/slirp.log" >&2; exit 1; }
  if ip -n "$namespace" route show default | grep -q 'dev tap0'; then break; fi
  sleep 0.2
done
ip -n "$namespace" route show default | grep -q 'dev tap0'
ip netns exec "$namespace" nft -f - <<EOF
table inet phoenix_relay_guard {
  chain output {
    type filter hook output priority 0; policy drop;
    oifname "lo" accept
    oifname "relaytun0" accept
    oifname "tap0" meta skuid 0 ip daddr $relayIp tcp dport $relayPort accept
    oifname "tap0" meta skuid 0 ip daddr $relayIp udp dport $relayPort accept
  }
}
EOF
ip netns exec "$namespace" "$sing" run -c "$config" >"$runtime/sing.log" 2>&1 &
singPid=$!
for ((i=0; i<35; i++)); do
  kill -0 "$singPid" 2>/dev/null || { cat "$runtime/sing.log" >&2; exit 1; }
  if ip -n "$namespace" link show relaytun0 >/dev/null 2>&1; then break; fi
  sleep 0.2
done
ip -n "$namespace" link show relaytun0 >/dev/null
sleep 0.5
kill -0 "$singPid"

# Run the application as the desktop user and close the namespace if the relay dies.
desktopUser=$SUDO_USER
desktopHome=$(getent passwd "$desktopUser" | cut -d: -f6)
[[ -n $desktopHome ]]
ip netns exec "$namespace" runuser -u "$desktopUser" --preserve-environment -- env "HOME=$desktopHome" "USER=$desktopUser" "LOGNAME=$desktopUser" "$@" &
appPid=$!
set +e
wait -n -p completed "$appPid" "$singPid" "$slirpPid"
status=$?
set -e
if [[ ${completed:-} != "$appPid" ]]; then
  kill "$appPid" 2>/dev/null || true
  echo "The relay stopped and the isolated session ended." >&2
  exit 1
fi
exit "$status"
