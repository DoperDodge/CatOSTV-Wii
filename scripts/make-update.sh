#!/usr/bin/env bash
# Make what a release brings for TVs to update from (docs/UPDATES.md).
#
#   ./scripts/make-update.sh OUTDIR --archive-date YYYY/MM/DD \
#       --base-url https://github.com/OWNER/REPO/releases/download/TAG \
#       [--notes FILE] [--key KEYID]
#
# Writes to OUTDIR: catostv-<VERSION>-<commit>.tar.zst (bin/ + root/, the
# files the installer would copy) and manifest.json (version, edition, Arch
# Linux Archive day, what's new, one per line of docs/whats-new.txt, package
# URL and sha256). With --key also manifest.json.sig (gpg --detach-sign);
# for a release on GitHub the workflow signs (.github/workflows/iso.yml).
# The archive day must be one the build was tested with: every TV moves to
# exactly those Arch packages.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
usage() { sed -n '2,15p' "$0"; exit 2; }
[[ $# -ge 1 ]] || usage
OUT="$1"; shift
DATE="" NOTES="docs/whats-new.txt" KEY="" BASE=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --archive-date) DATE="$2"; shift ;;
    --notes) NOTES="$2"; shift ;;
    --key) KEY="$2"; shift ;;
    --base-url) BASE="${2%/}"; shift ;;
    *) usage ;;
  esac
  shift
done
[[ "$DATE" =~ ^[0-9]{4}/[0-9]{2}/[0-9]{2}$ ]] || { echo "--archive-date YYYY/MM/DD" >&2; exit 2; }
[[ -f "$NOTES" && "$BASE" =~ ^https?:// ]] || usage
[[ -z "$(git status --porcelain --untracked-files=no)" ]] || { echo "uncommitted changes, commit first" >&2; exit 1; }
curl -fsI "https://archive.archlinux.org/repos/$DATE/core/os/x86_64/" >/dev/null \
  || { echo "no Arch Linux Archive snapshot for $DATE" >&2; exit 1; }

VERSION="$(tr -d '[:space:]' < VERSION)"
# TVs only take releases of their own edition (none for the original).
EDITION="$(sed -n 's/^edition *= *//p' target-root/etc/catostv/updates.conf)"
BINS=(catostv-shell catostv-overlay catostv-ctl catostv-diag catostv-inputd catostv-cecd catostv-castd catostv-remoted catostv-wlfilter catostv-versions)
CATOSTV_COMMIT="$(git rev-parse --short HEAD)" cargo build --release --workspace --bins

mkdir -p "$OUT"
STAGE="$(mktemp -d)"
trap 'rm -rf "$STAGE"' EXIT
mkdir -p "$STAGE/bin"
for b in "${BINS[@]}"; do install -m755 "target/release/$b" "$STAGE/bin/$b"; done
scripts/lay-out-root.sh "$STAGE/root" "$DATE"
# The commit in the name: a rebuilt package must never reuse an earlier name.
PKG="catostv-$VERSION-$(git rev-parse --short=8 HEAD).tar.zst"
tar --zstd -cf "$OUT/$PKG" -C "$STAGE" --owner=0 --group=0 bin root
SHA="$(sha256sum "$OUT/$PKG" | cut -d' ' -f1)"

python3 -I - "$OUT/manifest.json" "$VERSION" "$DATE" "$NOTES" "$BASE/$PKG" "$SHA" "$EDITION" <<'PY'
import json, sys
out, version, date, notes, url, sha, edition = sys.argv[1:]
lines = [l.strip() for l in open(notes) if l.strip() and not l.startswith("#")]
json.dump({"version": version, "edition": edition, "archive_date": date,
           "notes": lines, "package": {"url": url, "sha256": sha}},
          open(out, "w"), indent=2)
PY
if [[ -n "$KEY" ]]; then
  gpg --batch --yes --local-user "$KEY" --detach-sign -o "$OUT/manifest.json.sig" "$OUT/manifest.json"
fi
echo "Made $OUT/$PKG and manifest.json${KEY:+, signed}. They belong at $BASE/"
