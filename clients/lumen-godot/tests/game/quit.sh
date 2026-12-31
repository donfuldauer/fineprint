#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
#
# Closes the window while the game loads, shows its menu, plays, and ends a match: every time it has to
# end without an error and with nothing left in memory. With an argument it tests that program, not the
# project.
set -uo pipefail
cd "$(dirname "$0")/../.." || exit
game=("${GODOT:-godot}" --path .)
[ $# -eq 0 ] || game=("$1")
log="$(mktemp)"
trap 'rm -f "$log"' EXIT
failed=0
for options in "quit=0" "quit=0.6" "quit=1.2" "quit=5" "watch quit=1.5" "watch quit=2.5" "watch quit=6" "watch steps=4 quit=11" "watch steps=20 quit=end"; do
  code=0
  # shellcheck disable=SC2086 # several options
  "${game[@]}" --headless --verbose --max-fps 60 -- seed=7 $options < /dev/null > "$log" 2>&1 || code=$?
  # Godot itself loses an empty object (0 references) whenever two threads load the same file.
  left="$(grep -E '^(ERROR|SCRIPT ERROR|USER|Leaked|Resource still)' "$log" | grep -v 'Reference count: 0')"
  if [ "$code" = 0 ] && [ -z "$left" ]; then echo "  ok   $options"; continue; fi
  printf '  FAIL %s, exit code %s\n%s\n' "$options" "$code" "$(head -20 <<< "$left")"
  failed=1
done
exit "$failed"
