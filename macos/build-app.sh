#!/usr/bin/env bash
# Builds the Rust helper and the SwiftUI app, then assembles an ad-hoc signed RelayDesk.app in macos/build/.
# The release build passes the helper it already built for its target as the first argument.
set -euo pipefail

macos=$(cd "$(dirname "$0")" && pwd)
repo=$(dirname "$macos")
app=$macos/build/RelayDesk.app
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml" | head -1)

helper=${1:-}
if [[ -z $helper ]]; then
  cargo +1.99.1 build --release --manifest-path "$repo/Cargo.toml"
  helper=$repo/target/release/relay-desk
fi
swift build -c release --package-path "$macos"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$(swift build -c release --package-path "$macos" --show-bin-path)/RelayDesk" "$app/Contents/MacOS/RelayDesk"
cp "$helper" "$app/Contents/MacOS/relay-desk"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Relay Desk</string>
  <key>CFBundleDisplayName</key><string>Relay Desk</string>
  <key>CFBundleIdentifier</key><string>org.relaydesk.RelayDesk</string>
  <key>CFBundleExecutable</key><string>RelayDesk</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$version</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
# shortcut: ad-hoc signature until there is a Developer ID; exact per-app routing (a network extension) needs the real one.
codesign --force -s - "$app/Contents/MacOS/relay-desk"
codesign --force -s - "$app"
echo "$app"
