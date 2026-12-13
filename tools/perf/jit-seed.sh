#!/usr/bin/env bash
# Rebuilds data/jit-seed-1.60.gz on a test machine from scripted Embassy runs (cold, seedless):
# the stand scene (the menus, the load, the first seconds), the fight (first contact) and the
# kill scene (contact, deaths, ragdolls). Usage, from the tree on a test machine:
#   tools/perf/jit-seed.sh BIN OUT.gz
# BIN is a release rs3. The lists are merged in the order given. The seed never carries a hash:
# the lists the runs save do (the player's own file), and the merge reads them only to drop
# duplicates; the seed gets entries, ranges and the modules the run loaded (RS3_JIT_MODULES).
set -euo pipefail
bin="$1"; out="$2"
here="$(cd "$(dirname "$0")" && pwd)"
dir="$HOME/wj/seed-lists"
rm -rf "$dir"
python3 "$here/warmjit-ab.py" record "$bin" "$dir" fight 4850
python3 "$here/warmjit-ab.py" record "$bin" "$dir" fight 7600
python3 "$here/warmjit-ab.py" record "$bin" "$dir" kill 9600
python3 "$here/jit-seed-merge.py" "$out" "$dir/modules.txt" "$dir/fight-4850.txt" "$dir/fight-7600.txt" "$dir/kill-9600.txt"
