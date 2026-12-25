#!/bin/bash
# usage: scripts/loopback.sh <device uid> <seconds> <buffer frames>
#
# macOS gives silence to a recorder without microphone permission, and only
# asks on behalf of apps, so the test is wrapped in one. Set SIGN to a signing
# identity to keep the permission across rebuilds.
set -euo pipefail
cd "$(dirname "$0")/.."

CARGO_TARGET_DIR=target cargo build --release --example loopback
app=build/StraightwireLoopback.app
mkdir -p "$app/Contents/MacOS"
cp target/release/examples/loopback "$app/Contents/MacOS/loopback"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key>
	<string>loopback</string>
	<key>CFBundleIdentifier</key>
	<string>dev.lucasbarake.straightwire.loopback</string>
	<key>CFBundleName</key>
	<string>Straightwire Loopback</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>LSUIElement</key>
	<true/>
	<key>NSMicrophoneUsageDescription</key>
	<string>Records the virtual device to check that audio comes through unchanged.</string>
</dict>
</plist>
PLIST
codesign --force --sign "${SIGN:--}" "$app"

report=$PWD/build/loopback.txt
rm -f "$report"
open -g -W -n "$app" --args "$1" "$2" "$3" "$report"
cat "$report"
