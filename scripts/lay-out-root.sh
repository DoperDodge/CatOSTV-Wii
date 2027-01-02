#!/usr/bin/env bash
# What a version brings besides its programs, as the installer and the
# updater take it: target-root as git has it, CatTube, CatosTV's Dolphin, the
# part of the Wii hands that runs inside Android, and what the version says
# about itself.
#
#   ./scripts/lay-out-root.sh DIR YYYY/MM/DD
#
# The day is the one of the Arch Linux Archive the version is tested with.
# Used by build-iso.sh and make-update.sh, after the programs are built.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
[[ $# -eq 2 && "$2" =~ ^[0-9]{4}/[0-9]{2}/[0-9]{2}$ ]] || { sed -n '6p' "$0"; exit 2; }
mkdir -p "$1"
DIR="$(cd "$1" && pwd)"
SHARE="$DIR/usr/share/catostv"
cd "$ROOT"

git ls-files -z target-root | while IFS= read -r -d '' f; do
  install -D -m "$( [[ -x $f ]] && echo 755 || echo 644 )" "$f" "$DIR/${f#target-root/}"
done
# CatTube, the YouTube app, from its own release (cattube.lock).
scripts/fetch-cattube.sh "$DIR"
scripts/build-android-hand.sh "$DIR"
scripts/build-dolphin.sh "$DIR"
# What this version needs installed (updater and installer add what's missing).
target/release/catostv-diag packages > "$SHARE/packages.txt"
# Which one it is, for `system-update`.
echo "$(tr -d '[:space:]' < VERSION) $(git rev-parse --short=8 HEAD) $2" > "$SHARE/build"
# Last, all of it: a later version takes away what it doesn't bring any more.
cd "$DIR"
find usr etc opt \( -type f -o -type l \) 2>/dev/null | LC_ALL=C sort > "$SHARE/files.txt" || true
grep -qx "usr/share/catostv/build" "$SHARE/files.txt"
