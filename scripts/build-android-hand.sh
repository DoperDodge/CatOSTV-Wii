#!/usr/bin/env bash
# Build the part of the Wii hands that runs inside Android (android/hand) and
# put it into a system tree:
#
#   scripts/build-android-hand.sh ROOT
#
# ROOT/usr/local/share/catostv/android-hand.jar. It needs a JDK (Arch:
# jdk-openjdk) and no Android SDK: android/hand/stubs names the few classes of
# Android that it uses. D8, Google's compiler for Android, is downloaded from
# Google's Maven repository, kept in ~/.cache/catostv-build and checked
# against its sha256 every time; nothing of it goes into CatosTV.
set -euo pipefail
ROOT="${1:?usage: build-android-hand.sh ROOT}"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
D8_VERSION=9.6.3
D8_SHA=1b6a1ae2e088c7821256c71e1e5df7b0d0b1e4ed397bede779bfe116754895ac
command -v javac >/dev/null || { echo "Missing: javac (Arch: jdk-openjdk)" >&2; exit 1; }

CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/catostv-build"
D8="$CACHE/r8-$D8_VERSION.jar"
mkdir -p "$CACHE"
if [[ ! -s "$D8" ]]; then
  echo "==> downloading D8 $D8_VERSION"
  curl -fsSL --retry 3 -o "$D8.part" \
    "https://dl.google.com/android/maven2/com/android/tools/r8/$D8_VERSION/r8-$D8_VERSION.jar"
  mv "$D8.part" "$D8"
fi
GOT="$(sha256sum "$D8" | cut -d' ' -f1)"
[[ "$GOT" == "$D8_SHA" ]] || { echo "D8 $D8_VERSION: sha256 is $GOT, not $D8_SHA" >&2; exit 1; }

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT
javac --release 11 -Xlint:all,-options -Werror -encoding UTF-8 \
  -sourcepath "$HERE/android/hand/stubs" -implicit:none -d "$TMP/classes" \
  "$HERE/android/hand/Hand.java"
# Android 13 and later (CatosTV installs 16).
java -cp "$D8" com.android.tools.r8.D8 --release --min-api 33 \
  --output "$TMP/android-hand.jar" "$TMP"/classes/catostv/*.class
install -Dm644 "$TMP/android-hand.jar" "$ROOT/usr/local/share/catostv/android-hand.jar"
echo "==> android-hand.jar in $ROOT"
