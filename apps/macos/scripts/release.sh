#!/bin/sh
# Builds the Hive.dmg of a release: Hive.app for Apple silicon and Intel in
# one, carrying that release's own hive and hive-hand.
#
#   apps/macos/scripts/release.sh --tag v0.2.0 --archives DIR --out DIR
#
# --archives names a folder that holds the four macOS archives of the
# release, under the names .github/workflows/release.yml gives them:
#
#   hive-<tag>-aarch64-apple-darwin.tar.gz    hive-<tag>-x86_64-apple-darwin.tar.gz
#   hand-<tag>-aarch64-apple-darwin.tar.gz    hand-<tag>-x86_64-apple-darwin.tar.gz
#
# For a release that is already published, this fetches them:
#
#   gh release download v0.2.0 --repo lamplitlabs/hive --pattern '*apple-darwin*' --dir DIR
#
# It unpacks the four, joins each pair into one program for both processors
# (lipo), and stops unless hive prints exactly the tag from `hive version`:
# an app must not carry the hive of another release. Then it runs
# build.sh --universal --dmg with the tag's version, opens the disk image it
# made and checks what a person gets. The window the image opens is laid
# out, picture included (dmglayout --check --need-picture; docs/mac-app.md
# "The disk image's window"). The app inside: hive and
# hive-hand are in Contents/Helpers, they and the app each hold arm64 and
# x86_64, the icon and the console's fonts are there, the signature is
# whole, the app says the tag's version and its hive still says the tag.
# The image is left at <out>/Hive.dmg, and that path is the one line
# printed on stdout.
#
# The release workflow runs this in its job `app`, and
# .github/workflows/mac-app-check.yml runs it on a pull request that
# changes the app, so it is tried before a release needs it.
#
# Signing and notarizing are build.sh's, named the same way (build.sh
# --help): SIGN_IDENTITY, and NOTARY_PROFILE or NOTARY_KEY, NOTARY_KEY_ID
# and NOTARY_ISSUER, with NOTARY_TIMEOUT for the wait. Without SIGN_IDENTITY
# the signature is ad hoc, and macOS asks whoever downloads the app to allow
# it under System Settings > Privacy & Security.
#
# It ends with 75 when Apple took the image to notarize and had not
# answered when the wait ended (apps/macos/scripts/notarize.sh): the app is
# built and signed, Apple has said neither yes nor no, and the same command
# is worth running again on a day Apple answers sooner. Every other failure
# ends with 1. NOTARY_ID_FILE=<path> gets the id Apple knows the image by,
# as notarize.sh says.
#
# Needs a Mac with Xcode. It runs no cargo: the programs come out of the
# archives. It writes in apps/macos/build, in <out> and in a temporary
# folder it removes.
set -eu

here=$(cd "$(dirname "$0")/.." && pwd)

say() { printf '%s\n' "$*" >&2; }
fail() { say "release.sh: $*"; exit 1; }
usage() { sed -n '2,/^set -eu/p' "$0" | sed -e '/^set -eu/d' -e 's/^# \{0,1\}//'; }

tag="" archives="" out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --tag | --archives | --out)
      if [ $# -lt 2 ] || [ -z "$2" ]; then
        say "release.sh: $1 needs a value (see --help)"
        exit 2
      fi
      case "$1" in
        --tag) tag=$2 ;;
        --archives) archives=$2 ;;
        --out) out=$2 ;;
      esac
      shift
      ;;
    --tag=*) tag=${1#--tag=} ;;
    --archives=*) archives=${1#--archives=} ;;
    --out=*) out=${1#--out=} ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      say "release.sh: unknown option $1 (see --help)"
      exit 2
      ;;
  esac
  shift
done
if [ -z "$tag" ] || [ -z "$archives" ] || [ -z "$out" ]; then
  say "release.sh: --tag, --archives and --out are all needed (see --help)"
  exit 2
fi
# The tag goes into file names and into the app's version.
if ! expr "$tag" : 'v[0-9][0-9]*\.[0-9][0-9]*\.[0-9][0-9]*$' > /dev/null; then
  say "release.sh: '$tag' is not a release tag. A tag looks like v0.2.0."
  exit 2
fi
version=${tag#v}

[ "$(uname -s)" = Darwin ] || fail "Hive.app is built on a Mac, and this is $(uname -s)"
for tool in swift lipo codesign hdiutil tar; do
  command -v "$tool" > /dev/null 2>&1 || fail "this needs $tool, which comes with Xcode. Install Xcode and run this again."
done
[ -d "$archives" ] || fail "there is no folder $archives. Name the folder that holds the four macOS archives of $tag."
archives=$(cd "$archives" && pwd)
mkdir -p "$out" || fail "could not make the folder $out"
out=$(cd "$out" && pwd)

# What the folder must hold. A folder with another release's archives is
# the likely mistake, so the line names the release that is there.
missing=""
for name in \
  "hive-$tag-aarch64-apple-darwin.tar.gz" \
  "hive-$tag-x86_64-apple-darwin.tar.gz" \
  "hand-$tag-aarch64-apple-darwin.tar.gz" \
  "hand-$tag-x86_64-apple-darwin.tar.gz"; do
  if [ ! -s "$archives/$name" ]; then
    missing="$missing${missing:+, }$name"
  fi
done
if [ -n "$missing" ]; then
  there=$(find "$archives" -maxdepth 1 -type f -name 'hive-v*-apple-darwin.tar.gz' 2> /dev/null \
    | sed -n 's/^.*\/hive-\(v[0-9][0-9.]*\)-[a-z0-9_]*-apple-darwin\.tar\.gz$/\1/p' | sort -u | tr '\n' ' ')
  there=${there% }
  case "$there" in
    "" | "$tag" | *" "*) fail "$archives has no $missing. Put the four macOS archives of $tag there: gh release download $tag --repo lamplitlabs/hive --pattern '*apple-darwin*' --dir $archives" ;;
    *) fail "$archives has no $missing. It holds the archives of $there: give --tag $there, or the folder with the archives of $tag." ;;
  esac
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/hive-app-release.XXXXXX") || fail "could not make a temporary folder in ${TMPDIR:-/tmp}"
mount=""
clean_up() {
  if [ -n "$mount" ]; then
    hdiutil detach "$mount" > /dev/null 2>&1 || hdiutil detach -force "$mount" > /dev/null 2>&1 || true
  fi
  rm -rf "$work"
}
trap clean_up EXIT
trap 'exit 1' HUP INT TERM
mkdir -p "$work/unpacked" "$work/home"

# runs_here ARCH: whether this Mac starts a program built for ARCH. An
# Apple silicon Mac starts Intel programs when Rosetta is installed; an
# Intel Mac starts no arm64 program.
runs_here() {
  arch "-$1" /usr/bin/true > /dev/null 2>&1
}

# says PROGRAM ARGS...: what the program prints, in a home of its own and
# with nothing of the caller's environment, so it reads no Hive of this Mac.
says() {
  env -i HOME="$work/home" PATH=/usr/bin:/bin "$@" 2>&1 || true
}

# holds_both FILE: whether FILE has a slice for each kind of Mac. lipo
# names them on one line with one blank between, in the order they are in
# the file, so each is looked for by itself.
holds_both() {
  slices=" $(lipo -archs "$1" 2> /dev/null) "
  case "$slices" in
    *" arm64 "*) ;;
    *) return 1 ;;
  esac
  case "$slices" in
    *" x86_64 "*) ;;
    *) return 1 ;;
  esac
  return 0
}

# unpack KIND PROGRAM CPU ARCH: unpacks KIND-<tag>-CPU-apple-darwin.tar.gz
# and leaves the path of the program in it in $found. ARCH is what lipo
# calls CPU.
unpack() {
  name="$1-$tag-$3-apple-darwin"
  tar -xzf "$archives/$name.tar.gz" -C "$work/unpacked" || fail "could not unpack $archives/$name.tar.gz. Download it again."
  found="$work/unpacked/$name/$2"
  [ -f "$found" ] && [ -x "$found" ] \
    || fail "$name.tar.gz holds no program $name/$2, so it is not an archive of release $tag. Download the archives of $tag again."
  built_for=$(lipo -archs "$found" 2> /dev/null || true)
  [ "$built_for" = "$4" ] || fail "$2 in $name.tar.gz is built for '$built_for', not $4. Download the archives of $tag again."
}

# The release's own hive, and no other: a build past the tag prints a longer
# version (vX.Y.Z-0.<stamp>-<rev>), so the two must be equal, not alike.
check_version() {
  if runs_here "$2"; then
    said=$(says "$1" version)
    [ "$said" = "$tag" ] || fail "hive for $2 says it is '$said', not $tag. An app carries the hive of its own release: give the archives of $tag."
    say "hive for $2 says $said"
  else
    say "release.sh: this Mac cannot start a program for $2, so that hive was not asked its version"
    unasked="$unasked $2"
  fi
}

say "== The programs of $tag"
unasked=""
unpack hive hive aarch64 arm64
hive_arm=$found
check_version "$hive_arm" arm64
unpack hive hive x86_64 x86_64
hive_intel=$found
check_version "$hive_intel" x86_64
case "$unasked" in
  *arm64*x86_64*) fail "this Mac started neither hive, so the version in the archives is not known" ;;
esac
unpack hand hive-hand aarch64 arm64
hand_arm=$found
unpack hand hive-hand x86_64 x86_64
hand_intel=$found

lipo -create -output "$work/hive" "$hive_arm" "$hive_intel" || fail "lipo could not join the two hive programs"
lipo -create -output "$work/hive-hand" "$hand_arm" "$hand_intel" || fail "lipo could not join the two hive-hand programs"
chmod 755 "$work/hive" "$work/hive-hand"
for joined in hive hive-hand; do
  holds_both "$work/$joined" || fail "the joined $joined holds '$(lipo -archs "$work/$joined" 2> /dev/null || true)', not arm64 and x86_64"
done
# hive-hand takes its version from Cargo.toml, not from the tag, and the
# release's build job does not compare the two either: it must start, and
# what it says is printed.
hand_said=$(says "$work/hive-hand" --version)
case "$hand_said" in
  "hive-hand "*) say "hive-hand says $hand_said" ;;
  *) fail "the joined hive-hand does not start: it printed '$hand_said'" ;;
esac

say "== Hive.app $version"
# build.sh says what it does on stderr and prints the app's path on stdout.
built=0
APP_VERSION="$version" HIVE_BIN="$work/hive" HIVE_HAND_BIN="$work/hive-hand" \
  "$here/scripts/build.sh" --universal --dmg > /dev/null || built=$?
case "$built" in
  0) ;;
  75)
    # The app is built and signed. Apple has the image and has said
    # neither yes nor no, so there is no Hive.dmg to hand over yet, and
    # nothing Apple found in this one to look for.
    say "release.sh: Hive.app $version is built and signed, and Apple had not answered when the wait ended, so there is no notarized Hive.dmg (the lines above name the image Apple has and how to ask about it). Apple had said neither yes nor no by then: run this again when Apple answers sooner."
    exit 75
    ;;
  *) fail "build.sh did not finish (its own lines above say why)" ;;
esac
dmg="$here/build/Hive.dmg"
[ -s "$dmg" ] || fail "build.sh ended without leaving $dmg"

# The checks read the app inside the disk image, not the one beside it: the
# image is what a person downloads. It is opened where nothing else looks
# (no Finder window, no icon on the desktop) and closed again below, or by
# clean_up when a check fails.
say "== Checking the app inside Hive.dmg"
mkdir "$work/image"
hdiutil attach "$dmg" -readonly -nobrowse -noautoopen -mountpoint "$work/image" > /dev/null \
  || fail "could not open $dmg to check it"
mount="$work/image"
app="$mount/Hive.app"
[ -d "$app" ] || fail "Hive.dmg holds no Hive.app"
[ -L "$mount/Applications" ] || fail "Hive.dmg holds no link to Applications to drag the app onto"
# The window a person sees first: the app, an arrow, Applications
# (docs/mac-app.md "The disk image's window"). build.sh carries on without
# the picture when sips cannot draw it; a release has it, and the layout
# Finder reads is byte for byte the one dmglayout writes.
[ -x "$here/build/dmglayout" ] || fail "build.sh left no dmglayout in $here/build to check the image's window with"
laid=$("$here/build/dmglayout" --check --need-picture "$mount") \
  || fail "the window of Hive.dmg is not laid out (dmglayout said why, above), so Finder would show the app and Applications wherever it puts them. When the picture is what is missing, Resources/DiskImage.svg could not be drawn on this macOS, as build.sh said above: build it on a newer macOS."
say "the window is $laid"
for inside in Contents/MacOS/Hive Contents/Helpers/hive Contents/Helpers/hive-hand; do
  [ -f "$app/$inside" ] && [ -x "$app/$inside" ] || fail "the app in Hive.dmg has no $inside"
  holds_both "$app/$inside" || fail "$inside in the app holds '$(lipo -archs "$app/$inside" 2> /dev/null || true)', not arm64 and x86_64"
  say "$inside holds $(lipo -archs "$app/$inside")"
done
# build.sh carries on without the icon when sips cannot draw it, and
# without the console's fonts when the tree has none. A release has both.
[ -s "$app/Contents/Resources/AppIcon.icns" ] \
  || fail "the app in Hive.dmg has no icon (Contents/Resources/AppIcon.icns): sips on this macOS could not draw Resources/AppIcon.svg, as build.sh said above. Build it on a newer macOS."
ls "$app/Contents/Resources/Fonts"/*.woff2 > /dev/null 2>&1 \
  || fail "the app in Hive.dmg has none of the console's fonts (Contents/Resources/Fonts): this tree has no web/hub/public/fonts. Build it from a whole checkout."
say "the icon and the console's fonts are in the app"
codesign --verify --deep --strict "$app" || fail "the signature of the app in Hive.dmg is not whole (codesign said why, above)"
say "codesign --verify --deep --strict: the signature is whole"
app_version=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist" 2> /dev/null || true)
[ "$app_version" = "$version" ] || fail "the app says it is version '$app_version', not $version"
say "the app says it is version $app_version"
# Signing rewrote the programs; the hive a person gets must still be the
# release's. Each slice is asked where this Mac can start it.
for slice in arm64 x86_64; do
  if runs_here "$slice"; then
    said=$(says arch "-$slice" "$app/Contents/Helpers/hive" version)
    [ "$said" = "$tag" ] || fail "the hive in the app, started for $slice, says '$said', not $tag"
    say "the hive in the app says $said ($slice)"
  fi
done
case "$(says "$app/Contents/Helpers/hive-hand" --version)" in
  "hive-hand "*) ;;
  *) fail "the hive-hand in the app does not start" ;;
esac

# A certificate that is not a Developer ID signs an app only its own Mac
# opens; say so here and not after people have downloaded it.
if [ -n "${SIGN_IDENTITY:-}" ]; then
  signer=$(codesign --display --verbose=2 "$app" 2>&1 | sed -n 's/^Authority=//p' | head -n 1)
  case "$signer" in
    "Developer ID Application:"*) say "signed by $signer" ;;
    *) fail "the app is signed by '$signer', which is not a Developer ID Application certificate, so another Mac would refuse it. Set SIGN_IDENTITY to a Developer ID Application certificate." ;;
  esac
else
  say "release.sh: signed ad hoc (no SIGN_IDENTITY): macOS will ask whoever downloads this app to allow it under System Settings > Privacy & Security"
fi
hdiutil detach "$mount" > /dev/null 2>&1 || hdiutil detach -force "$mount" > /dev/null 2>&1 \
  || fail "could not close the disk image again (hdiutil detach $mount)"
mount=""
if [ -n "${NOTARY_PROFILE:-}" ] || [ -n "${NOTARY_KEY:-}" ]; then
  xcrun stapler validate "$dmg" >&2 || fail "Hive.dmg carries no ticket from Apple, so it is not notarized"
  say "notarized: Apple's ticket is stapled to Hive.dmg"
fi

cp "$dmg" "$out/Hive.dmg" || fail "could not write $out/Hive.dmg"
say "Made $out/Hive.dmg ($(($(wc -c < "$out/Hive.dmg") / 1048576)) MB), SHA-256 $(shasum -a 256 < "$out/Hive.dmg" | cut -d ' ' -f 1)"
printf '%s\n' "$out/Hive.dmg"
