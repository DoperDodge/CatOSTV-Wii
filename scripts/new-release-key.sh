#!/usr/bin/env bash
# Make the key that releases are signed with. Needed once (docs/UPDATES.md).
#
#   ./scripts/new-release-key.sh [--replace]
#
# The public half goes into target-root/usr/share/catostv/releases.gpg, to
# be committed: a TV takes only updates that fit it. The secret half is
# printed, to be put into the repository's secrets, and is kept nowhere.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PUBLIC="$ROOT/target-root/usr/share/catostv/releases.gpg"
if [[ -e "$PUBLIC" && "${1:-}" != --replace ]]; then
  cat >&2 <<TEXT
There is a key already: target-root/usr/share/catostv/releases.gpg
TVs that have it take no update that is signed with another one, and would
need the USB stick once. If you want that: $0 --replace
TEXT
  exit 1
fi
GNUPGHOME="$(mktemp -d)"
export GNUPGHOME
trap 'gpgconf --kill all; rm -rf "$GNUPGHOME"' EXIT
gpg --batch --quiet --passphrase '' --quick-generate-key "CatosTV Wii releases" ed25519 sign never
gpg --batch --quiet --export > "$PUBLIC"
SECRET="$(gpg --batch --quiet --export-secret-keys | base64 -w0)"
REPO="$(git -C "$ROOT" remote get-url origin 2>/dev/null | sed -E 's#^.*[/:]([^/:]+/[^/]+)$#\1#; s#\.git$##' || true)"
cat <<TEXT

1. Open https://github.com/${REPO:-OWNER/REPOSITORY}/settings/secrets/actions/new
   Name:    RELEASE_KEY
   Secret:  the one long line below
   Keep a copy of it in a safe place, for example a password manager: it
   can't be read from GitHub again. Show it to nobody, and put it into no
   file or chat.

$SECRET

2. Commit the public half:

   git add target-root/usr/share/catostv/releases.gpg
   git commit -m "The key releases are signed with"
   git push

From then on, a published release brings TVs an update.
TEXT
