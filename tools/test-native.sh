#!/usr/bin/env bash
# Runs the game tests with the guest code running natively (RS3_EXEC=native), the second half of
# the both-mode feature matrix (docs/native-matrix.md). The tests are the normal suite's; only the
# backend differs.
#
#   tools/test-native.sh                  every rs3-launch test, natively
#   tools/test-native.sh [cargo args...]  e.g. -p rs3-launch --test game_mission
#
# RS3_EXEC_REQUIRE=1 turns a refused native start into a failure (never a silent JIT pass), and
# the smart-target env is the normal suite's: RS3_SMART_TARGET_LAYER must be set and
# RS3_REQUIRE_SMARTTARGET=1 makes a missing layer a failure instead of a skip.
set -euo pipefail
: "${RS3_SMART_TARGET_LAYER:?set RS3_SMART_TARGET_LAYER to the compiled smart-target layer, as for the normal suite}"
export RS3_EXEC=native RS3_EXEC_REQUIRE=1 RS3_REQUIRE_SMARTTARGET=1
export RS3_SKIP_MOVIES="${RS3_SKIP_MOVIES:-1}"
# A hung native test fails (with a crash bundle) instead of hanging the suite: 300 s of CPU per
# outermost guest call, far above any boot or frame.
export RS3_NATIVE_WATCHDOG="${RS3_NATIVE_WATCHDOG:-300}"
if [[ $# -eq 0 ]]; then
    set -- -p rs3-launch --no-fail-fast
fi
exec cargo test "$@"
