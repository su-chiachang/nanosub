#!/bin/sh
# Builds target/release/nanosub.app: the release binary in a minimal bundle with the icon.
# Usage: scripts/make-app.sh [--no-build]
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
[ "${1:-}" = "--no-build" ] || cargo build --release
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1)
app=target/release/nanosub.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp target/release/nanosub "$app/Contents/MacOS/nanosub"
cp assets/icon/nanosub.icns "$app/Contents/Resources/nanosub.icns"
# The command-line client: the same binary under the name nsub (see scripts/install-nsub.sh).
mkdir -p "$app/Contents/SharedSupport/bin"
ln -s ../../MacOS/nanosub "$app/Contents/SharedSupport/bin/nsub"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>dev.local.nanosub</string>
<key>CFBundleName</key><string>nanosub</string>
<key>CFBundleExecutable</key><string>nanosub</string>
<key>CFBundleIconFile</key><string>nanosub</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$version</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - "$app" >/dev/null 2>&1 || echo "codesign failed; the app is unsigned"
echo "built $app"
