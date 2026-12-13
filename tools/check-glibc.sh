#!/bin/sh
# check-glibc.sh BINARY [MAX]: fail if BINARY needs a glibc symbol version newer than MAX
# (default 2.43, the oldest host we run on). Run it on every binary built on a newer host.
set -eu
bin=${1:?usage: check-glibc.sh BINARY [MAX_VERSION]}
max=${2:-2.43}
bad=$(objdump -T "$bin" | grep -o 'GLIBC_[0-9][0-9.]*' | sort -u | sed 's/GLIBC_//' |
  while read -r v; do
    [ "$(printf '%s\n%s\n' "$v" "$max" | sort -V | tail -n1)" = "$max" ] || echo "$v"
  done)
if [ -n "$bad" ]; then
  echo "FAIL: $bin needs glibc newer than $max:" >&2
  for v in $bad; do
    echo "  GLIBC_$v: $(objdump -T "$bin" | grep "GLIBC_$v" | awk '{print $NF}' | tr '\n' ' ')" >&2
  done
  exit 1
fi
echo "ok: $bin needs at most glibc $max"
