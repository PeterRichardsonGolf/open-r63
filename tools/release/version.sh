#!/bin/sh
# version.sh [TAG]: print the version of rs3 (crates/rs3-tools/Cargo.toml). With TAG, fail unless
# TAG is `v` + that version (a `-pre.N` suffix, the only kind allowed, is part of the version).
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
version=$(awk -F'"' '/^\[/ { on = ($0 == "[package]") } on && /^version *= *"/ { print $2; exit }' \
  "$root/crates/rs3-tools/Cargo.toml")
if ! printf '%s\n' "$version" | grep -Eqx '[0-9]+\.[0-9]+\.[0-9]+(-pre\.[0-9]+)?'; then
  echo "version.sh: no usable version in crates/rs3-tools/Cargo.toml: '$version'" >&2
  exit 1
fi
if [ $# -gt 0 ] && [ "$1" != "v$version" ]; then
  echo "version.sh: the tag '$1' is not 'v$version' (the version in crates/rs3-tools/Cargo.toml)" >&2
  exit 1
fi
echo "$version"
