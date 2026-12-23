#!/usr/bin/env bash
# Compiles SmartTarget.u with an UnrealScript compile environment (UCC.exe and its system folder)
# under the 1.60 compile set, running its UCC.exe through `rs3 run` (no Wine needed), or under
# Wine with RS3_UCC=wine (no rs3 binary needed; set WINEPREFIX). Our source only is read from this
# folder; the compile environment is the user's own copy and is never written to (a scratch copy is
# used).
#
#   RS3_SDK_ENV=<compile environment folder>  RS3_BIN=<path to rs3>  build.sh [out-dir]
#   RS3_SDK_ENV=<...>  RS3_UCC=wine  WINEPREFIX=<prefix>  build.sh [out-dir]
#
# Writes <out-dir>/SmartTarget.u and SmartTarget.int (default: ./out) and prints the compiler's last lines.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
sdk="${RS3_SDK_ENV:?set RS3_SDK_ENV to the UnrealScript compile environment folder}"
rs3="${RS3_BIN:-rs3}"
out="${1:-$here/out}"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/ce" "$out"
rsync -a "$sdk/" "$work/ce/"
cp "$work/ce/SDK160/"*.u "$work/ce/system/"            # the 1.60 compile set
sed 's/RSTSDKSAMPLEPACKAGE/SmartTarget/' "$work/ce/system/ravenshield.config" > "$work/ce/system/RavenShield.ini"
mkdir -p "$work/ce/SmartTarget/Classes" "$work/ov"
cp "$here/Classes/"*.uc "$work/ce/SmartTarget/Classes/"
# The command wheel's art (tools/gen-wheel-art.py), imported by SmartTargetWheelArt.uc's #exec lines.
[ -d "$here/Textures" ] && cp -r "$here/Textures" "$work/ce/SmartTarget/"
# The side rail of the backup irons (tools/gen-side-rail.py), imported by SmartTargetSideRail.uc's #exec lines.
[ -d "$here/StaticMeshes" ] && cp -r "$here/StaticMeshes" "$work/ce/SmartTarget/"

if [ "${RS3_UCC:-rs3}" = wine ]; then
    # Under Wine, UCC writes the package next to itself.
    : "${WINEPREFIX:?set WINEPREFIX for RS3_UCC=wine}"
    # UCC can crash in appPreExit after a good build (a GPF in PurgeGarbage), so its exit code is
    # ignored and the log's own result line decides.
    (cd "$work/ce/system" && WINEDEBUG=-all wine UCC.exe make </dev/null) >"$work/ucc.log" 2>&1 || true
    tr -d '\r' <"$work/ucc.log" | tail -15
    grep -aq 'Success - 0 error(s)' "$work/ucc.log" || { echo "ucc make failed" >&2; exit 1; }
    built="$work/ce/system/SmartTarget.u"
else
    (cd "$work" && "$rs3" run --game ce --overlay ov UCC.exe make) 2>&1 | grep -v '^\[win-api\]' | tail -15
    built="$work/ov/system/SmartTarget.u"
fi
test -f "$built"
cp "$built" "$out/SmartTarget.u"
# Our own strings (the breach orders' status words), read with Localize(..., "SmartTarget").
[ -f "$here/SmartTarget.int" ] && cp "$here/SmartTarget.int" "$out/SmartTarget.int"
echo "built $out/SmartTarget.u"
