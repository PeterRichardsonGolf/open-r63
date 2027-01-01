#!/usr/bin/env bash
# check-keys.sh: how many keys crates/rs3-launch/release-keys.txt has. Fails when it has fewer than two (the main
# one and the spare one, docs/releasing.md), or when a line is no key. A launcher that is built without a key
# never updates itself.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
lines=$(sed 's/#.*//; s/[[:space:]]//g; /^$/d' "$root/crates/rs3-launch/release-keys.txt")
if [ -z "$lines" ]; then
  echo "check-keys.sh: crates/rs3-launch/release-keys.txt has no key (tools/release/make-key.sh makes one)" >&2
  exit 1
fi
if grep -Evq '^[0-9a-f]{64}$' <<<"$lines"; then
  echo "check-keys.sh: a line in crates/rs3-launch/release-keys.txt is no key" >&2
  exit 1
fi
count=$(sort -u <<<"$lines" | wc -l)
if [ "$count" -lt 2 ]; then
  echo "check-keys.sh: crates/rs3-launch/release-keys.txt needs two different keys, the main one and a spare one" >&2
  exit 1
fi
echo "$count"
