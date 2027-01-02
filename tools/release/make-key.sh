#!/usr/bin/env bash
# make-key.sh FILE
#
# Makes a key that signs the list of a release (Ed25519). The project needs two: run it once for the main key and once
# for the spare one. FILE gets the private half, locked with a passphrase that openssl asks for. The
# public half is printed: put that line into crates/rs3-launch/release-keys.txt.
#
# Run it yourself in a terminal of your own. FILE never goes into the repository, to CI or into a chat.
# Keep the spare key on another drive, in another place, with another passphrase: without one of the two,
# no launcher that is out there takes an update.
set -euo pipefail

die() {
  echo "make-key.sh: $*" >&2
  exit 1
}

[ $# -eq 1 ] || die "usage: make-key.sh FILE"
file=$1
[ ! -e "$file" ] && [ ! -L "$file" ] || die "$file is there already. It is not changed."
dir=$(cd "$(dirname "$file")" && pwd) || die "no folder for $file"
if git -C "$dir" rev-parse --git-dir >/dev/null 2>&1; then
  die "$dir is in a git repository. Choose a folder outside of it."
fi

umask 077
trap 'rm -f "$file"' ERR
echo "Choose a passphrase. openssl asks for it twice, and once more to read the key back." >&2
# The key without a passphrase goes through a pipe and never to the drive.
openssl pkcs8 -topk8 -scrypt -in <(openssl genpkey -algorithm ed25519) -out "$file"
chmod 600 "$file"
grep -q 'BEGIN ENCRYPTED PRIVATE KEY' "$file"
public=$(openssl pkey -in "$file" -pubout -outform DER | tail -c 32 | od -An -v -tx1 | tr -d ' \n')
[[ $public =~ ^[0-9a-f]{64}$ ]]
trap - ERR
echo "The private key is in $file. The public key, for crates/rs3-launch/release-keys.txt:" >&2
echo "$public"
