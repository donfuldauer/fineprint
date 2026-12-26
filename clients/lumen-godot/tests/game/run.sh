#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
#
# Runs the tests of the game without a window. With names it runs only those: run.sh keyboard mouse
# Needs Godot 4.7 as `godot` or in $GODOT, the engine library, and the data of tools/sync.mjs.
set -uo pipefail
cd "$(dirname "$0")/../.."
tests=("$@")
[ $# -gt 0 ] || tests=(files keyboard mouse handoff scenery "computers ante 3 2,0" "computers short-leader 4 3,1" "computers raid-boss 3 2,0" "autopilot 8 3,0 7")
failed=0
for test in "${tests[@]}"; do
  # shellcheck disable=SC2086 # a name with its arguments
  timeout "${PATIENCE:-240}" "${GODOT:-godot}" --headless --path . --fixed-fps 60 --script res://tests/game/run.gd -- $test || { echo "FAILED: $test"; failed=1; }
done
exit $failed
