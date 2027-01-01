#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
#
# Runs all checks that need no display. Run tools/build.sh --prepare first.
#   tools/check.sh          everything, which takes an hour
#   tools/check.sh rust     format, lints and tests of the extension
#   tools/check.sh parts    the engine inside Godot, the interface, the cards
#   tools/check.sh places   the battlefields and companions
#   tools/check.sh game     the real game with mouse and keyboard, its secrets, leaving and closing it
#   tools/check.sh matches  whole matches between computer players
# The parts do not depend on each other. Needs Godot 4.7.2 as `godot` or in $GODOT.
set -euo pipefail
cd "$(dirname "$0")/.."
godot="${GODOT:-godot}"
parts=(rust parts places game matches)
if [ $# -gt 0 ]; then
  [[ " ${parts[*]} " = *" $1 "* ]] || { echo "Usage: tools/check.sh [${parts[*]}]" >&2; exit 2; }
  parts=("$1")
fi

log="$(mktemp)"
trap 'rm -f "$log"' EXIT
# A test whose coroutine breaks off never ends by itself. macOS has no `timeout`.
limit=()
if command -v timeout > /dev/null; then limit=(timeout 1500); fi
failed=()
run() { # name, then the command
  local name="$1" code=0
  shift
  printf '\n== %s\n' "$name"
  ${limit[@]+"${limit[@]}"} "$@" < /dev/null 2>&1 | tee "$log" || code=$?
  # A script error ends a function, but not the program.
  if [ "$code" != 0 ] || grep -q 'SCRIPT ERROR' "$log"; then failed+=("$name"); fi
}
script() { run "$1" "$godot" --headless --path . ${2:+--fixed-fps "$2"} --script "res://$1"; }
game() { for name in "$@"; do run "game: $name" env PATIENCE=1500 tests/game/run.sh "$name"; done; }

check_rust() {
  (
    cd rust
    cargo fmt --check
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked
  )
}
check_parts() {
  local test
  while IFS= read -r test; do script "$test"; done < <(
    grep -rl '^extends SceneTree' --include='*_test.gd' --include=smoke.gd --include='check_*.gd' tests cards/tools | sort)
}
check_places() {
  script lab/clearance_test.gd 60
  script lab/meridian_check.gd 60
  script lab/neon_smoke.gd
  script lab/vesper_test.gd 30
  script lab/pip_umbra_test.gd
  run lab/ember_tock_test.tscn "$godot" --headless --path . --fixed-fps 60 res://lab/ember_tock_test.tscn
}
check_game() {
  game files cards keyboard mouse handoff series scenery newplace "autopilot 8 3,0 7" secrets repeat
  run "closing the window" tests/game/quit.sh
}
check_matches() {
  game computers "computers multiplayer 3 0,1,2" "computers multiplayer 4 3,2,1,0" "computers ante 3 2,0" \
    "computers short-leader 4 3,1" "computers raid-boss 3 2,0"
}
for part in "${parts[@]}"; do "check_$part"; done

if [ "${#failed[@]}" != 0 ]; then
  printf '\nFailed:\n'
  printf '  %s\n' "${failed[@]}"
  exit 1
fi
printf '\nAll checks passed.\n'
