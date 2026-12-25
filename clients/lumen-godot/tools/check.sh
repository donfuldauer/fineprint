#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
#
# Runs all checks that need no display. Run tools/build.sh --prepare first.
#   tools/check.sh          the extension, then the project
#   tools/check.sh rust     format, lints and tests of the extension
#   tools/check.sh godot    the headless tests of the host, the interface, the cards and the game
# Needs Godot 4.7.2 as `godot` or in $GODOT.
set -euo pipefail
cd "$(dirname "$0")/.."
godot="${GODOT:-godot}"
part="${1:-all}"
case "$part" in
  all | rust | godot) ;;
  *) echo "Usage: tools/check.sh [rust|godot]" >&2; exit 2 ;;
esac

if [ "$part" != godot ]; then
  (
    cd rust
    cargo fmt --check
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked
  )
fi
if [ "$part" = rust ]; then exit; fi

log="$(mktemp)"
trap 'rm -f "$log"' EXIT
# A test whose coroutine breaks off never ends by itself. macOS has no `timeout`.
limit=()
if command -v timeout > /dev/null; then limit=(timeout 1500); fi
failed=()
run() { # name, then arguments for Godot
  local name="$1" code=0
  shift
  printf '\n== %s\n' "$name"
  ${limit[@]+"${limit[@]}"} "$godot" --headless --path . "$@" < /dev/null 2>&1 | tee "$log" || code=$?
  # A script error ends a function, but not the program.
  if [ "$code" != 0 ] || grep -q 'SCRIPT ERROR' "$log"; then failed+=("$name"); fi
}
while IFS= read -r test; do
  run "$test" --script "res://$test"
done < <(grep -rl '^extends SceneTree' --include='*_test.gd' --include=smoke.gd --include='check_*.gd' tests cards/tools | sort)
# Tests that play the whole game.
while IFS= read -r test; do
  run "$test" --fixed-fps 60 --script res://tests/game/run.gd -- "$(basename "$test" .gd)"
done < <(grep -rl '^extends GameTest' --include='*.gd' tests | sort)

if [ "${#failed[@]}" != 0 ]; then
  printf '\nFailed:\n'
  printf '  %s\n' "${failed[@]}"
  exit 1
fi
printf '\nAll checks passed.\n'
