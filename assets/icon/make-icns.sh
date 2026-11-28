#!/bin/sh
# Renders nanosub.svg into every size macOS wants and packs them into nanosub.icns.
# Needs only the Xcode command line tools (swiftc, iconutil); NSImage reads the SVG.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
swiftc -O "$here/render.swift" -o "$work/render"
set=$work/nanosub.iconset
mkdir "$set"
for size in 16 32 128 256 512; do
    "$work/render" "$here/nanosub.svg" "$set/icon_${size}x${size}.png" "$size"
    "$work/render" "$here/nanosub.svg" "$set/icon_${size}x${size}@2x.png" "$((size * 2))"
done
iconutil -c icns "$set" -o "$here/nanosub.icns"
"$work/render" "$here/nanosub.svg" "$here/nanosub-256.png" 256
echo "wrote $here/nanosub.icns and nanosub-256.png"
