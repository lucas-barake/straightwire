#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."

export MACOSX_DEPLOYMENT_TARGET=13.0 CARGO_TARGET_DIR=target
cargo build --release --lib --bin straightwire

bundle=build/Straightwire.driver
rm -rf "$bundle"
mkdir -p "$bundle/Contents/MacOS"
cp bundle/Info.plist "$bundle/Contents/Info.plist"
cp target/release/libstraightwire.dylib "$bundle/Contents/MacOS/Straightwire"
codesign --force --sign - "$bundle"
cp target/release/straightwire build/straightwire
echo "Built $bundle and build/straightwire"
