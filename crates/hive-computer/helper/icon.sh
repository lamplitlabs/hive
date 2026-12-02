#!/bin/sh
# Writes AppIcon.icns beside this script from Hive's own icon
# (apps/macos/Resources/AppIcon.svg), up to 256 pixels: the helper has no
# window in the Dock, so its picture is only seen in lists (System Settings,
# Privacy & Security; the console's app picker).
#
# Run it when the SVG changes and commit the result. The file is committed,
# not made at build time, because macOS grants its permissions to the
# helper's exact code and the icon is part of what is signed: every build
# must carry the same bytes, whichever macOS drew them.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
svg="$here/../../../apps/macos/Resources/AppIcon.svg"
work=$(mktemp -d "${TMPDIR:-/tmp}/hive-computer-icon.XXXXXX")
trap 'rm -rf "$work"' EXIT
set_dir="$work/AppIcon.iconset"
mkdir "$set_dir"

# sips keeps the transparent corners (Quick Look would paint them white).
render() {
	sips -s format png --resampleHeightWidth "$1" "$1" "$svg" --out "$set_dir/$2" >/dev/null
}
render 16 icon_16x16.png
render 32 icon_16x16@2x.png
render 32 icon_32x32.png
render 64 icon_32x32@2x.png
render 128 icon_128x128.png
render 256 icon_128x128@2x.png
render 256 icon_256x256.png
iconutil -c icns "$set_dir" -o "$here/AppIcon.icns"
echo "$here/AppIcon.icns"
