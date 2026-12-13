#!/bin/sh
# TEST RUN: plays every test list in test-runs/ that has a test not done, with the latest
# installed build (target/release/rs3), from the repository root. Logs to .run/test-run.log.
# Arguments go to `rs3 testrun --pending` (for example `--profile overhaul`). See docs/devenv.md.
cd "$(dirname "$0")/.." || exit 1
mkdir -p .run
exec ./target/release/rs3 testrun --pending "$@" > .run/test-run.log 2>&1
