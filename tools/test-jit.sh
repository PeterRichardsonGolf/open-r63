#!/usr/bin/env bash
# Runs the game tests with the guest code translated by the JIT (RS3_EXEC=jit). On Linux and
# Windows x86-64 the default backend is native; the JIT is the way back there and all that macOS will have, so its half of the
# both-mode feature matrix (docs/native-matrix.md) runs here. The tests are the normal suite's;
# only the backend differs.
#
#   tools/test-jit.sh                  every rs3-launch test, on the JIT
#   tools/test-jit.sh [cargo args...]  e.g. -p rs3-launch --test game_mission
#
# The smart-target env is the normal suite's: RS3_SMART_TARGET_LAYER must be set and
# RS3_REQUIRE_SMARTTARGET=1 makes a missing layer a failure instead of a skip.
set -euo pipefail
: "${RS3_SMART_TARGET_LAYER:?set RS3_SMART_TARGET_LAYER to the compiled smart-target layer, as for the normal suite}"
export RS3_EXEC=jit RS3_REQUIRE_SMARTTARGET=1
export RS3_SKIP_MOVIES="${RS3_SKIP_MOVIES:-1}"
if [[ $# -eq 0 ]]; then
    set -- -p rs3-launch --no-fail-fast
fi
exec cargo test "$@"
