#!/usr/bin/env bash
set -euo pipefail

if [[ $EUID != 0 || $# != 3 ]]; then
  echo "Usage: sudo bash server/install.sh <verified-ssserver> <server.json> <clients.acl>" >&2
  exit 2
fi

binary=$(realpath -- "$1")
config=$(realpath -- "$2")
acl=$(realpath -- "$3")
[[ -x "$binary" && -s "$config" && -s "$acl" ]]
grep -qx '\[reject_all\]' "$acl"
grep -qx '\[white_list\]' "$acl"
grep -Eq '^([0-9]{1,3}\.){3}[0-9]{1,3}/32$' "$acl"

unit=phoenix-media-relay.service
opt=/opt/phoenix-media-relay
etc=/etc/phoenix-media-relay
service=/etc/systemd/system/$unit
lock=/run/lock/phoenix-media-relay.install
exec 9>"$lock"
flock -x 9

install -d -m 0755 "$opt"
install -d -m 0700 "$etc"
staging=$(mktemp -d)
live_paths=("$opt/ssserver" "$etc/server.json" "$etc/clients.acl" "$service")
was_active=false
if systemctl is-active --quiet "$unit"; then was_active=true; fi
for i in "${!live_paths[@]}"; do
  if [[ -f "${live_paths[$i]}" ]]; then cp -p -- "${live_paths[$i]}" "$staging/$i"; fi
done
cleanup() {
  status=$?
  trap - EXIT
  if [[ $status != 0 ]]; then
    echo "Installation failed. Restoring the previous service configuration." >&2
    systemctl stop "$unit" >/dev/null 2>&1 || true
    for i in "${!live_paths[@]}"; do
      if [[ -f "$staging/$i" ]]; then cp -p -- "$staging/$i" "${live_paths[$i]}";
      else rm -f -- "${live_paths[$i]}"; fi
    done
    systemctl daemon-reload || true
    if $was_active; then systemctl start "$unit" || true; fi
  fi
  for i in "${!live_paths[@]}"; do rm -f -- "$staging/$i"; done
  rmdir -- "$staging"
  exit "$status"
}
trap cleanup EXIT

install -m 0755 "$binary" "$opt/ssserver"
install -m 0600 "$config" "$etc/server.json"
install -m 0600 "$acl" "$etc/clients.acl"
install -m 0644 "$(dirname -- "$0")/$unit" "$service"
systemd-analyze verify "$service"
systemctl daemon-reload
systemctl restart "$unit"
sleep 2
systemctl is-active --quiet "$unit"
systemctl enable "$unit"
echo "The relay is running. Check TCP and UDP from the client with node relay.mjs doctor."
