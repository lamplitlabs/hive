#!/bin/sh
# Builds Hive Computer Use.app from the sources beside this script, the way
# `hive computer setup` does (crates/hive-computer/src/helper.rs): the two
# must stay the same, step for step, because macOS grants its permissions to
# the helper's exact code and the same sources must give the same code.
#
#   build.sh [OUT_DIR]     OUT_DIR defaults to ./build; the app lands in it
#
# The sources are copied into an empty folder and compiled from inside it
# with relative names, so no path of this checkout ends up in the binary.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
out=${1:-"$here/build"}
app="$out/Hive Computer Use.app"
identifier=dev.hivefleet.hive.computer-use

case $(uname -m) in
arm64) arch=arm64 ;;
x86_64) arch=x86_64 ;;
*) echo "build.sh: unsupported machine $(uname -m)" >&2; exit 1 ;;
esac

work=$(mktemp -d "${TMPDIR:-/tmp}/hive-computer-build.XXXXXX")
trap 'rm -rf "$work"' EXIT
cp "$here"/Sources/*.swift "$work"/

# Sorted bytewise, so the order does not depend on the locale.
files=$(cd "$work" && LC_ALL=C ls *.swift)
(
	cd "$work"
	# shellcheck disable=SC2086 # the file names hold no spaces
	xcrun --sdk macosx swiftc -O -swift-version 5 \
		-target "$arch-apple-macos14.0" \
		-o hive-computer-use $files
)

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$here/Info.plist" "$app/Contents/Info.plist"
cp "$work/hive-computer-use" "$app/Contents/MacOS/hive-computer-use"
# Hive's own icon (icon.sh makes it), so System Settings and the console
# show the helper as Hive's. It is part of what is signed.
cp "$here/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
# Ad hoc, with the default requirement (the code's own hash) and the
# hardened runtime: a changed helper is a different program to macOS and
# holds no permission, and no library can be injected into this one.
codesign --force --sign - --options runtime --identifier "$identifier" "$app"
echo "$app"
