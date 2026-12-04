#!/bin/sh
# Builds Hive.app: the Swift package in apps/macos, the console's own fonts
# (web/hub/public/fonts), the icon (Resources/AppIcon.svg), an Info.plist, and
# a signature (hardened runtime, Resources/Hive.entitlements for the
# microphone the chat's dictation uses) whose requirement every build meets,
# so macOS keeps its answers (folder access, microphone, notifications)
# across rebuilds - the same idea as the `identifier "hive"` signature
# `hive service install` gives hive (ADR-035).
#
#   apps/macos/scripts/build.sh              build apps/macos/build/Hive.app (release)
#   apps/macos/scripts/build.sh --install    and copy it to /Applications (~/Applications when not writable)
#   apps/macos/scripts/build.sh --open       and open it
#   apps/macos/scripts/build.sh --dmg        and make apps/macos/build/Hive.dmg, whose window shows the app,
#                                            an arrow and Applications (docs/mac-app.md "The disk image's window")
#   apps/macos/scripts/build.sh --universal  one binary for Apple silicon and Intel
#   apps/macos/scripts/build.sh --debug      a debug build (faster, with assertions)
#
# Hive.app carries hive-hand (Contents/Helpers/hive-hand) for its join
# screen (docs/mac-app.md "Joining a brain"): HIVE_HAND_BIN=<path> bundles
# that binary, else build.sh runs `cargo build --release -p hive-hand`;
# with no cargo (or --universal without HIVE_HAND_BIN) the app has none and
# its join screen says so.
#
# HIVE_BIN=<path> also bundles hive itself (Contents/Helpers/hive), for a Mac
# that has none: the app copies it to ~/.hive/bin/hive on its first launch
# (docs/mac-app.md "First launch"). It is never built here, because hive
# carries the console and that build is the release's; a release names its
# own (.github/workflows/release.yml). With --universal each bundled program
# must hold both architectures.
#
# Distribution outside this Mac needs a Developer ID certificate:
#   SIGN_IDENTITY="Developer ID Application: Name (TEAMID)" apps/macos/scripts/build.sh --dmg
# and, to notarize and staple the disk image, one of
#   NOTARY_PROFILE=<notarytool keychain profile>
#   NOTARY_KEY=<AuthKey_XXXX.p8> NOTARY_KEY_ID=<key id> NOTARY_ISSUER=<issuer id>
# (an App Store Connect API key: what a CI runner has in place of a keychain).
# NOTARY_TIMEOUT=<duration> is how long to wait for Apple's answer (30m when
# not set; 90s, 45m and 2h are durations), so a notary service that does not
# answer ends the build and does not hold it. apps/macos/scripts/notarize.sh
# does this step, and build.sh ends as it does: with 75 when Apple took the
# image and had not answered by then (Apple has said neither yes nor no, and
# the same build is worth running again when Apple answers sooner), with 1
# when Apple turned the image down or never got it.
#
# The app's version is the one in Cargo.toml ([workspace.package] version).
# APP_VERSION=<x.y.z> names it instead: a release is built from its tag
# (apps/macos/scripts/release.sh), and the tag is what the app must say.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)
repo=$(cd "$here/../.." && pwd)
bundle_id=dev.hivefleet.hive
out="$here/build"
app="$out/Hive.app"

install=0 open_app=0 dmg=0 universal=0 configuration=release
for arg in "$@"; do
  case "$arg" in
    --install) install=1 ;;
    --open) open_app=1 ;;
    --dmg) dmg=1 ;;
    --universal) universal=1 ;;
    --debug) configuration=debug ;;
    -h|--help) sed -n '2,/^set -eu/p' "$0" | sed -e '/^set -eu/d' -e 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "build.sh: unknown option $arg (see --help)" >&2; exit 2 ;;
  esac
done

say() { printf '%s\n' "$*" >&2; }

# Notarizing is asked for by naming a keychain profile or an API key; say
# what is missing before the build, not after it.
notarize=0
if [ -n "${NOTARY_PROFILE:-}" ] || [ -n "${NOTARY_KEY:-}" ]; then
  notarize=1
  [ "$dmg" = 1 ] || { say "build.sh: notarizing needs --dmg (the disk image is what Apple checks)"; exit 2; }
  [ -n "${SIGN_IDENTITY:-}" ] || { say "build.sh: notarizing needs SIGN_IDENTITY (a Developer ID Application certificate)"; exit 2; }
  if [ -z "${NOTARY_PROFILE:-}" ]; then
    [ -f "$NOTARY_KEY" ] || { say "build.sh: NOTARY_KEY $NOTARY_KEY is not a file"; exit 2; }
    [ -n "${NOTARY_KEY_ID:-}" ] && [ -n "${NOTARY_ISSUER:-}" ] \
      || { say "build.sh: NOTARY_KEY needs NOTARY_KEY_ID and NOTARY_ISSUER beside it"; exit 2; }
  fi
fi

# The version Hive's workspace carries (or the one APP_VERSION names), and a
# build number from the commit time.
version=${APP_VERSION:-}
case "$version" in
  *[!0123456789.]*) say "build.sh: APP_VERSION $version is not a version (digits and dots, as in 0.2.0, with no v in front)"; exit 2 ;;
esac
[ -n "$version" ] || version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version *= *"\(.*\)"/\1/p' "$repo/Cargo.toml" | head -1)
[ -n "$version" ] || version=0.1.0
build=$(git -C "$repo" log -1 --format=%cd --date=format:%Y%m%d.%H%M 2>/dev/null || date +%Y%m%d.%H%M)
revision=$(git -C "$repo" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)
if [ -n "$(git -C "$repo" status --porcelain -- apps/macos 2>/dev/null)" ]; then revision="$revision+dirty"; fi

arch_flags=""
if [ "$universal" = 1 ]; then arch_flags="--arch arm64 --arch x86_64"; fi
# SwiftPM links without -isysroot, which records the deployment target as the
# SDK the app was built with; AppKit and WebKit then behave as if built for
# macOS 13 (window chrome, linked-on-or-after defaults). Name the real SDK.
sdk=$(xcrun --sdk macosx --show-sdk-path)
sdk_flags="-Xswiftc -Xclang-linker -Xswiftc -isysroot -Xswiftc -Xclang-linker -Xswiftc $sdk"

say "Building Hive.app $version ($build, $revision, $configuration)"
# shellcheck disable=SC2086
swift build --package-path "$here" -c "$configuration" --product Hive $arch_flags $sdk_flags >&2
# shellcheck disable=SC2086
bin_dir=$(swift build --package-path "$here" -c "$configuration" --product Hive $arch_flags --show-bin-path)
[ -x "$bin_dir/Hive" ] || { say "build.sh: no Hive binary in $bin_dir"; exit 1; }

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources/Fonts"
cp "$bin_dir/Hive" "$app/Contents/MacOS/Hive"

# hive-hand for the join screen (ADR-070 step 2).
hand="${HIVE_HAND_BIN:-}"
if [ -z "$hand" ] && [ "$universal" = 0 ] && command -v cargo >/dev/null 2>&1; then
  say "Building hive-hand"
  if cargo build --manifest-path "$repo/Cargo.toml" --release --locked -p hive-hand >&2; then
    hand="${CARGO_TARGET_DIR:-$repo/target}/release/hive-hand"
  else
    say "build.sh: cargo could not build hive-hand; the app's join screen will say there is none"
  fi
fi
if [ -n "$hand" ]; then
  [ -x "$hand" ] || { say "build.sh: HIVE_HAND_BIN $hand is not a program"; exit 1; }
  mkdir -p "$app/Contents/Helpers"
  cp "$hand" "$app/Contents/Helpers/hive-hand"
else
  say "build.sh: no hive-hand bundled (set HIVE_HAND_BIN, or install cargo)"
fi
# hive itself, for a Mac that has none. The app never runs this copy: it
# puts it where install.sh would (~/.hive/bin/hive), and `hive update` keeps
# that one fresh.
if [ -n "${HIVE_BIN:-}" ]; then
  [ -x "$HIVE_BIN" ] || { say "build.sh: HIVE_BIN $HIVE_BIN is not a program"; exit 1; }
  mkdir -p "$app/Contents/Helpers"
  cp "$HIVE_BIN" "$app/Contents/Helpers/hive"
fi
# A universal app that carried a one-architecture program would start on
# both kinds of Mac and set Hive up on one.
if [ "$universal" = 1 ] && [ -d "$app/Contents/Helpers" ]; then
  for bundled in "$app/Contents/Helpers"/*; do
    [ -f "$bundled" ] || continue
    # lipo names the slices with one blank between them, so each is looked
    # for by itself: one pattern for both would need that blank twice.
    archs=" $(lipo -archs "$bundled") "
    for slice in arm64 x86_64; do
      case "$archs" in
        *" $slice "*) ;;
        *) say "build.sh: --universal needs $(basename "$bundled") for arm64 and x86_64; it holds$archs(join the two with lipo -create)"; exit 1 ;;
      esac
    done
  done
fi
# The linker adds a search path into the Xcode that built it; the app only
# uses the Swift runtime macOS ships in /usr/lib/swift. A universal binary
# lists each path once per slice; one deletion removes it from every slice.
otool -l "$app/Contents/MacOS/Hive" | awk '/LC_RPATH/ { getline; getline; print $2 }' | sort -u | while read -r rpath; do
  case "$rpath" in
    /Applications/*|*/Toolchains/*|*/Developer/*) install_name_tool -delete_rpath "$rpath" "$app/Contents/MacOS/Hive" ;;
  esac
done
linked_sdk=$(otool -l "$app/Contents/MacOS/Hive" | awk '/LC_BUILD_VERSION/ { found = 1 } found && $1 == "sdk" { print $2; exit }')
case "$linked_sdk" in
  13.*|"") say "build.sh: the binary records SDK '$linked_sdk', not $(xcrun --sdk macosx --show-sdk-version)"; exit 1 ;;
esac
printf 'APPL????' > "$app/Contents/PkgInfo"

# The console's typefaces, for the screens the app draws itself.
fonts="$repo/web/hub/public/fonts"
if [ -d "$fonts" ]; then
  cp "$fonts"/*.woff2 "$fonts"/OFL-*.txt "$app/Contents/Resources/Fonts/" 2>/dev/null || true
fi

# AppIcon.icns from AppIcon.svg, rendered again only when the SVG changed.
svg="$here/Resources/AppIcon.svg"
icns="$out/AppIcon.icns"
if [ ! -f "$icns" ] || [ "$svg" -nt "$icns" ]; then
  say "Rendering the icon"
  iconset="$out/AppIcon.iconset"
  rm -rf "$iconset"
  mkdir -p "$iconset"
  # sips keeps the transparent corners (Quick Look would paint them white).
  icon_ok=1
  for size in 16 32 128 256 512; do
    sips -s format png --resampleHeightWidth "$size" "$size" "$svg" --out "$iconset/icon_${size}x${size}.png" >/dev/null 2>&1 || icon_ok=0
    double=$((size * 2))
    sips -s format png --resampleHeightWidth "$double" "$double" "$svg" --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null 2>&1 || icon_ok=0
  done
  if [ "$icon_ok" = 1 ]; then
    iconutil -c icns "$iconset" -o "$icns"
  else
    say "build.sh: sips could not render $svg on this macOS; the app gets the generic icon"
    rm -f "$icns"
  fi
  rm -rf "$iconset"
fi
if [ -f "$icns" ]; then cp "$icns" "$app/Contents/Resources/AppIcon.icns"; fi

cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleDisplayName</key><string>Hive</string>
  <key>CFBundleExecutable</key><string>Hive</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleIdentifier</key><string>$bundle_id</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>Hive</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$build</string>
  <key>HiveRevision</key><string>$revision</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>13.3</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
  <key>NSSupportsAutomaticTermination</key><false/>
  <key>NSSupportsSuddenTermination</key><false/>
  <key>NSHumanReadableCopyright</key><string>Hive, MIT licence.</string>
  <key>NSDownloadsFolderUsageDescription</key><string>Hive saves what you download from the console (chat files, run transcripts) in your Downloads folder.</string>
  <key>NSMicrophoneUsageDescription</key><string>Hive listens while you dictate a message in chat; the words are transcribed on this Mac and nothing you say leaves it.</string>
  <key>NSAppTransportSecurity</key>
  <dict>
    <!-- The console is plain HTTP on 127.0.0.1. -->
    <key>NSAllowsLocalNetworking</key><true/>
  </dict>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist" >/dev/null

# The hardened runtime (--options runtime, below) gives the microphone only
# to an app entitled to it; without the entitlement the chat's dictation
# records silence. Resources/Hive.entitlements asks for audio input alone.
entitlements="$here/Resources/Hive.entitlements"
plutil -lint "$entitlements" >/dev/null

# Ad hoc by default: no certificate, and a requirement every build meets.
# The bundled programs first: the app's signature seals them as nested code.
# $1 is the file under Contents/Helpers, $2 its signing identifier.
sign_helper() {
  helper="$app/Contents/Helpers/$1"
  [ -f "$helper" ] || return 0
  if [ -n "${SIGN_IDENTITY:-}" ]; then
    codesign --force --sign "$SIGN_IDENTITY" --options runtime --timestamp --identifier "$2" "$helper"
  else
    codesign --force --sign - --identifier "$2" \
      --requirements "=designated => identifier \"$2\"" --options runtime "$helper"
  fi
}
sign_helper hive-hand "$bundle_id.hand"
# The copy the app installs is signed again as `hive` (ADR-035), so this
# identifier is only the bundle's name for it.
sign_helper hive "$bundle_id.cli"
if [ -n "${SIGN_IDENTITY:-}" ]; then
  codesign --force --sign "$SIGN_IDENTITY" --options runtime --timestamp --entitlements "$entitlements" "$app"
else
  codesign --force --sign - --identifier "$bundle_id" \
    --requirements "=designated => identifier \"$bundle_id\"" --options runtime --entitlements "$entitlements" "$app"
fi
codesign --verify --strict "$app"
codesign --display --entitlements - "$app" 2>/dev/null | grep -q 'com.apple.security.device.audio-input' \
  || { say "build.sh: the signature carries no audio-input entitlement"; exit 1; }
say "Built $app"

target="$app"
if [ "$install" = 1 ]; then
  dest=/Applications
  [ -w "$dest" ] || dest="$HOME/Applications"
  mkdir -p "$dest"
  target="$dest/Hive.app"
  if pgrep -f "$target/Contents/MacOS/Hive" >/dev/null 2>&1; then
    say "Quitting the running Hive.app first"
    osascript -e "tell application id \"$bundle_id\" to quit" >/dev/null 2>&1 || true
    i=0
    while pgrep -f "$target/Contents/MacOS/Hive" >/dev/null 2>&1 && [ $i -lt 40 ]; do sleep 0.5; i=$((i + 1)); done
  fi
  case "$target" in */Hive.app) rm -rf "$target" ;; esac
  ditto "$app" "$target"
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$target" >/dev/null 2>&1 || true
  say "Installed $target"
fi

if [ "$dmg" = 1 ]; then
  stage="$out/dmg"
  volume=Hive
  rm -rf "$stage" "$out/Hive.dmg"
  mkdir -p "$stage"
  ditto "$app" "$stage/Hive.app"
  ln -s /Applications "$stage/Applications"

  # The window Finder opens for the image (docs/mac-app.md "The disk image's
  # window"): the app on the left, Applications on the right, and behind
  # them a picture with an arrow from the one to the other. Finder keeps a
  # window in the folder's .DS_Store, and dmglayout writes that file into
  # the folder the image is made from, so this needs no Finder, no screen
  # and no mounted volume. dmglayout is built for this Mac alone: it runs
  # here and is no part of the app. release.sh checks the image with the
  # copy left in build/.
  say "Laying out the disk image's window"
  # shellcheck disable=SC2086
  swift build --package-path "$here" -c "$configuration" --product dmglayout $sdk_flags >&2
  # shellcheck disable=SC2086
  layout_dir=$(swift build --package-path "$here" -c "$configuration" --product dmglayout $sdk_flags --show-bin-path)
  [ -x "$layout_dir/dmglayout" ] || { say "build.sh: no dmglayout in $layout_dir"; exit 1; }
  cp "$layout_dir/dmglayout" "$out/dmglayout"
  # The picture from DiskImage.svg, drawn again only when the SVG changed:
  # once at the window's size and once at twice that, for a Retina screen,
  # the two in one TIFF. tiffutil refuses a pair that is not one picture at
  # the two sizes.
  picture_svg="$here/Resources/DiskImage.svg"
  picture="$out/DiskImage.tiff"
  if [ ! -f "$picture" ] || [ "$picture_svg" -nt "$picture" ]; then
    say "Rendering the disk image's picture"
    picture_size=$("$out/dmglayout" --picture-size)
    picture_w=${picture_size% *}
    picture_h=${picture_size#* }
    rm -f "$picture"
    if sips -s format png --resampleHeightWidth "$picture_h" "$picture_w" "$picture_svg" --out "$out/DiskImage.png" >/dev/null 2>&1 \
      && sips -s format png --resampleHeightWidth "$((picture_h * 2))" "$((picture_w * 2))" "$picture_svg" --out "$out/DiskImage@2x.png" >/dev/null 2>&1 \
      && tiffutil -cathidpicheck "$out/DiskImage.png" "$out/DiskImage@2x.png" -out "$picture" >/dev/null 2>&1; then
      :
    else
      say "build.sh: $picture_svg could not be drawn on this macOS (sips, then tiffutil); the disk image's window keeps its two icons in place and gets no picture"
      rm -f "$picture"
    fi
    rm -f "$out/DiskImage.png" "$out/DiskImage@2x.png"
  fi
  if [ -f "$picture" ]; then cp "$picture" "$stage/$("$out/dmglayout" --picture-name)"; fi
  # The volume's name goes into the layout: Finder finds the picture by it.
  "$out/dmglayout" --volume "$volume" "$stage" >&2

  hdiutil create -volname "$volume" -srcfolder "$stage" -ov -format UDZO "$out/Hive.dmg" >/dev/null
  rm -rf "$stage"
  if [ -n "${SIGN_IDENTITY:-}" ]; then
    codesign --force --sign "$SIGN_IDENTITY" --timestamp "$out/Hive.dmg"
  fi
  if [ "$notarize" = 1 ]; then
    # notarize.sh sends the image, waits, and says which of three things
    # happened: Apple accepted it (the ticket is attached), turned it down
    # (1, with Apple's reasons), or had not answered when the wait ended
    # (75). The app and the image are built either way; without the ticket
    # the image is not the one that was asked for, so the build ends as
    # notarize.sh did and whoever called it can tell the three apart.
    notarized=0
    "$here/scripts/notarize.sh" "$out/Hive.dmg" || notarized=$?
    if [ "$notarized" -ne 0 ]; then
      say "build.sh: $out/Hive.dmg is built and signed, and not notarized"
      exit "$notarized"
    fi
  fi
  say "Made $out/Hive.dmg"
fi

if [ "$open_app" = 1 ]; then
  open "$target"
fi
printf '%s\n' "$target"
