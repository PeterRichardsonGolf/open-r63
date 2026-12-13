#!/usr/bin/env bash
# Compiles ECTFix.u with an UnrealScript compile environment (UCC.exe and its system folder) under
# the 1.60 compile set (UCC.exe through `rs3 run`, no Wine). ECTFix extends Elite Counter-Terror's
# classes. ECT is third-party and its packages carry no sources, so UCC cannot be given them; it is
# given declaration-only stubs of the classes we extend (stubs/), compiled as same-named packages
# ahead of ours. Only ECTFix.u is kept: at run time its imports resolve, by name, to the player's
# real ECT packages.
#
#   RS3_SDK_ENV=<compile environment folder>  RS3_BIN=<path to rs3>  build.sh [out-dir]
#
# Writes <out-dir>/ECTFix.u (default: ./out). Fails on any compiler warning.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
sdk="${RS3_SDK_ENV:?set RS3_SDK_ENV to the UnrealScript compile environment folder}"
rs3="${RS3_BIN:-rs3}"
out="${1:-$here/out}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/ce" "$out" "$work/ov"
rsync -a "$sdk/" "$work/ce/"
cp "$work/ce/SDK160/"*.u "$work/ce/system/"
sed 's/RSTSDKSAMPLEPACKAGE/ECT_Main\nEditPackages=ECTPerformance\nEditPackages=ECTFix/' \
    "$work/ce/system/ravenshield.config" > "$work/ce/system/RavenShield.ini"
for p in ECT_Main ECTPerformance; do
    mkdir -p "$work/ce/$p/Classes"
    cp "$here/stubs/$p/Classes/"*.uc "$work/ce/$p/Classes/"
done
mkdir -p "$work/ce/ECTFix/Classes"
cp "$here/Classes/"*.uc "$work/ce/ECTFix/Classes/"

(cd "$work" && "$rs3" run --game ce --overlay ov UCC.exe make) 2>&1 | grep -v '^\[win-api\]' | tail -40 | tee "$work/ucc.txt"
built="$work/ov/system/ECTFix.u"
test -f "$built"
grep -q 'Success - 0 error(s), 0 warnings' "$work/ucc.txt" || { echo "ucc: errors or warnings" >&2; exit 1; }
cp "$built" "$out/ECTFix.u"
echo "built $out/ECTFix.u"
