#!/usr/bin/env bash
# CatosTV's Dolphin: the release named in dolphin/dolphin.lock with the
# changes in dolphin/patches, built and put into a system tree.
#
#   scripts/build-dolphin.sh ROOT          fills ROOT/opt/catostv/dolphin
#   scripts/build-dolphin.sh --packages    what building it needs, for pacman
#
# The result is kept in ~/.cache/catostv-build and used again until the
# recipe or a library changes: building takes half an hour and more.
set -euo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PACKAGES=(
  cmake ninja ccache git python gettext
  qt6-base qt6-svg ffmpeg libevdev sfml sdl3 glslang enet fmt hidapi libspng lzo lz4
  miniupnpc minizip-ng pugixml xxhash zlib-ng speexdsp bluez-libs libxi libxrandr
  vulkan-icd-loader libpulse
)
[[ $# -eq 1 ]] || { sed -n '5,6p' "$0"; exit 2; }
if [[ "$1" == --packages ]]; then
  echo "${PACKAGES[@]}"
  exit
fi
mkdir -p "$1"
ROOT="$(cd "$1" && pwd)"
RECIPE="$HERE/dolphin"
value() { sed -n "s/^$1 *= *//p" "$RECIPE/dolphin.lock" | head -n1; }
TAG="$(value tag)"
COMMIT="$(value commit)"
SOURCE="$(value source)"
read -ra SUBMODULES <<<"$(value submodules)"
[[ "$TAG" =~ ^[0-9a-z]+$ && "$COMMIT" =~ ^[0-9a-f]{40}$ && "$SOURCE" == https://github.com/dolphin-emu/dolphin ]] \
  || { echo "dolphin/dolphin.lock is not right" >&2; exit 1; }

CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/catostv-build"
WORK="$CACHE/dolphin"
mkdir -p "$WORK"
# Libraries change under the same name only together with their package.
KEY="$( { cat "$RECIPE"/dolphin.lock "$RECIPE"/patches/*.patch "$RECIPE/packages.txt" "$0"
  pacman -Q "${PACKAGES[@]}"; } | sha256sum | cut -c1-16)"
DONE="$WORK/built-$KEY.tar.zst"

if [[ ! -s "$DONE" ]]; then
  echo "==> building Dolphin $TAG (this takes a while)"
  SRC="$WORK/src"
  # By commit, so that nobody can put something else under the tag.
  if [[ ! -d "$SRC/.git" ]]; then
    git init -q "$SRC"
    git -C "$SRC" remote add origin "$SOURCE"
  fi
  export GIT_LFS_SKIP_SMUDGE=1
  git -C "$SRC" fetch -q --depth 1 origin "$COMMIT"
  git -C "$SRC" -c advice.detachedHead=false checkout -q --force "$COMMIT"
  git -C "$SRC" clean -qfd
  git -C "$SRC" submodule --quiet update --init --force --depth 1 -- "${SUBMODULES[@]}"
  for patch in "$RECIPE"/patches/*.patch; do
    git -C "$SRC" apply --index "$patch"
  done

  # No folder of whoever builds it in the program.
  export CCACHE_DIR="$WORK/ccache" CCACHE_MAXSIZE=1G CCACHE_BASEDIR="$WORK"
  FLAGS="-ffile-prefix-map=$WORK=."
  # What is off: statistics, its own updater (CatosTV brings new versions),
  # Discord, a way of recording videos. Cubeb, the only way to sound, has a
  # part in Rust that it builds where it finds cargo; the one in C does.
  cmake -S "$SRC" -B "$WORK/build" -G Ninja -Wno-dev \
    -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/opt/catostv/dolphin \
    -DCMAKE_C_FLAGS="$FLAGS" -DCMAKE_CXX_FLAGS="$FLAGS" -DCMAKE_POLICY_VERSION_MINIMUM=3.5 \
    -DDISTRIBUTOR=CatosTV -DENABLE_CCACHE=ON \
    -DENABLE_TESTS=OFF -DENABLE_NOGUI=OFF -DENABLE_CLI_TOOL=OFF -DENABLE_LLVM=OFF \
    -DENABLE_ANALYTICS=OFF -DENABLE_AUTOUPDATE=OFF -DUSE_DISCORD_PRESENCE=OFF \
    -DRC_CLIENT_SUPPORTS_RAINTEGRATION=OFF -DENCODE_FRAMEDUMPS=OFF -DENABLE_CUBEB=ON \
    -DCARGO_BIN:FILEPATH=
  ninja -C "$WORK/build"

  OUT="$WORK/out"
  rm -rf "$OUT"
  DESTDIR="$OUT" cmake --install "$WORK/build" --strip >/dev/null
  TO="$OUT/opt/catostv/dolphin"
  # Its tile is CatosTV's.
  rm -rf "${TO:?}"/{share/applications,share/man,include,lib}
  mkdir -p "$TO/licenses"
  cp "$SRC/COPYING" "$SRC"/LICENSES/*.txt "$TO/licenses/"
  {
    echo "Dolphin $TAG, $SOURCE"
    echo "commit $COMMIT"
    echo "with the changes in the folder dolphin of CatosTV's own source, which also says"
    echo "how to build it: https://github.com/DoperDodge/CatOSTV-Wii, tag v$(tr -d '[:space:]' <"$HERE/VERSION")"
  } >"$TO/SOURCE"

  # What it runs with has to be on every TV: crates/catostv-core/src/install.rs.
  readelf -d "$TO/bin/dolphin-emu" | sed -n 's/.*(NEEDED).*\[\(.*\)\].*/\/usr\/lib\/\1/p' \
    | xargs pacman -Qqo | LC_ALL=C sort -u >"$WORK/packages.txt"
  diff -u "$RECIPE/packages.txt" "$WORK/packages.txt" \
    || { echo "Dolphin needs other packages now: change dolphin/packages.txt and BASE_PACKAGES" >&2; exit 1; }

  rm -f "$WORK"/built-*.tar.zst
  tar -C "$OUT" --zstd -cf "$DONE.part" opt
  mv "$DONE.part" "$DONE"
fi
tar -C "$ROOT" -xf "$DONE"
