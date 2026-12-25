#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=13.0
cargo build --release --lib --bin straightwire

bundle=build/Straightwire.driver
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS"
cp bundle/Info.plist "$bundle/Contents/Info.plist"
cp target/release/libstraightwire.dylib "$bundle/Contents/MacOS/Straightwire"
install_name_tool -id Straightwire "$bundle/Contents/MacOS/Straightwire" 2>/dev/null
codesign --force --sign - "$bundle"
cp target/release/straightwire build/straightwire
echo "Built $bundle and build/straightwire"
