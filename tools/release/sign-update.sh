#!/usr/bin/env bash
# sign-update.sh KEY FOLDER
#
# Signs a release, so that the launchers that are out there can install it. Run it yourself in a terminal
# of your own, after the workflow made the draft. KEY is the main private key from make-key.sh, or the spare
# one when the main one is lost; openssl asks for its passphrase. FOLDER has the three files of the draft, and nothing else of a release:
#
#   gh release download TAG --dir FOLDER
#
# It checks the archives against SHA256SUMS, writes updates.json and updates.json.sig into FOLDER, and checks
# the signature with the public keys in crates/rs3-launch/release-keys.txt, as the launcher does. It
# sends nothing: the last lines say how to add the two files to the draft.
set -euo pipefail

die() {
  echo "sign-update.sh: $*" >&2
  exit 1
}

[ $# -eq 2 ] || die "usage: sign-update.sh KEY FOLDER"
here=$(cd "$(dirname "$0")" && pwd)
[ -f "$1" ] || die "no key at $1"
key=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
folder=$(cd "$2" && pwd) || die "no folder $2"
"$here/check-keys.sh" >/dev/null

cd "$folder"
archives=(open-r63-v*-linux-x64.tar.gz)
[ ${#archives[@]} -eq 1 ] && [ -f "${archives[0]}" ] || die "$folder needs the Linux archive of one release"
tag=${archives[0]#open-r63-}
tag=${tag%-linux-x64.tar.gz}
[ -f SHA256SUMS ] || die "$folder has no SHA256SUMS"
sha256sum --strict -c SHA256SUMS >&2 || die "a file is not the one that SHA256SUMS names. Nothing is signed."
for f in "open-r63-$tag-linux-x64.tar.gz" "open-r63-$tag-windows-x64.zip"; do
  # The whole name: sha256sum checked only the files that are named.
  awk -v f="$f" '{ sub(/^[0-9a-f]+ [ *]/, "") } $0 == f { n++ } END { exit n != 1 }' SHA256SUMS ||
    die "SHA256SUMS does not name $f"
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
python3 "$here/update-list.py" "$folder" "$tag" >"$work/updates.json"
openssl pkeyutl -sign -rawin -inkey "$key" -in "$work/updates.json" -out "$work/updates.json.sig" ||
  die "nothing is signed"

# The start of every Ed25519 public key in the DER form, before its 32 bytes.
start=302a300506032b6570032100
good=
while read -r public; do
  python3 -c 'import sys; sys.stdout.buffer.write(bytes.fromhex(sys.argv[1]))' "$start$public" >"$work/public.der"
  if openssl pkeyutl -verify -pubin -keyform DER -inkey "$work/public.der" -rawin \
    -in "$work/updates.json" -sigfile "$work/updates.json.sig" >/dev/null 2>&1; then
    good=$public
  fi
done < <(sed 's/#.*//; s/[[:space:]]//g; /^$/d' "$here/../../crates/rs3-launch/release-keys.txt")
[ -n "$good" ] || die "this key is not one of those in crates/rs3-launch/release-keys.txt. Nothing is written."

mv -f "$work/updates.json" "$work/updates.json.sig" "$folder/"
cat "$folder/updates.json"
cat <<TEXT

Signed for $tag, and checked with the public key $good.
Add both files to the draft, then publish it:

  $(printf '%q ' gh release upload "$tag" "$folder/updates.json" "$folder/updates.json.sig")
TEXT
