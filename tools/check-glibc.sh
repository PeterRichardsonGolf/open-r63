#!/bin/sh
# check-glibc.sh BINARY [MAX]: fail if BINARY needs a glibc symbol version newer than MAX
# (default 2.43, the oldest host we run on), or if its glibc versions cannot be read. Run it on
# every binary built on a newer host.
set -eu
bin=${1:?usage: check-glibc.sh BINARY [MAX_VERSION]}
max=${2:-2.43}
# On its own, not in a pipe: sh would hide its failure there.
symbols=$(objdump -T "$bin") || {
  echo "FAIL: objdump cannot read the symbols of $bin" >&2
  exit 1
}
versions=$(printf '%s\n' "$symbols" | grep -o 'GLIBC_[0-9][0-9.]*' | sort -u | sed 's/GLIBC_//')
if [ -z "$versions" ]; then
  echo "FAIL: $bin names no glibc version" >&2
  exit 1
fi
bad=$(for v in $versions; do
  [ "$(printf '%s\n%s\n' "$v" "$max" | sort -V | tail -n1)" = "$max" ] || echo "$v"
done)
if [ -n "$bad" ]; then
  echo "FAIL: $bin needs glibc newer than $max:" >&2
  for v in $bad; do
    echo "  GLIBC_$v: $(printf '%s\n' "$symbols" | grep "GLIBC_$v" | awk '{print $NF}' | tr '\n' ' ')" >&2
  done
  exit 1
fi
echo "ok: $bin needs at most glibc $max"
