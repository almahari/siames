#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
if [ "${1:-}" = "--release-package" ]; then
    cargo build --release --locked --features managed-tools
    output=dist/release
else
    cargo build --release --locked
    output=dist
fi
contents="$output/Siames.app/Contents"
icons=$(mktemp -d)/Siames.iconset
mkdir -p "$contents/MacOS" "$contents/Resources" "$icons"
cp macos/Info.plist "$contents/"
cp target/release/siames "$contents/MacOS/Siames"
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        px=$((size * scale))
        name="icon_${size}x${size}"
        if [ "$scale" = 2 ]; then name="${name}@2x"; fi
        sips -s format png -z "$px" "$px" macos/icon.svg --out "$icons/$name.png" >/dev/null
    done
done
iconutil -c icns "$icons" -o "$contents/Resources/Siames.icns"
rm -r "$icons"
rmdir "$(dirname "$icons")"

# Optional local tools keep this Mac's build independent of the terminal PATH.
if [ "$output" = dist ] && [ -d .tools ] && [ -x .tools/yt-dlp ]; then
    mkdir -p "$contents/Resources/bin"
    for tool in yt-dlp ffmpeg ffprobe node; do
        cp -cL ".tools/$tool" "$contents/Resources/bin/$tool"
    done
fi
codesign --force --sign - "$output/Siames.app"
codesign --verify "$output/Siames.app"
echo "Built $output/Siames.app"
if [ "$output" = dist/release ]; then
    ditto -c -k --keepParent "$output/Siames.app" "$output/Siames-macOS-arm64.zip"
fi
