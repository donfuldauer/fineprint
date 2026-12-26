#!/usr/bin/env bash
# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
#
# Photographs a scene on a virtual display.
#   tools/shot.sh res://lab/cards.tscn /tmp/out.png 0.5,1.2 "style=glass&hover=1" [1280x720]
# Needs Godot 4.7 as `godot` or in $GODOT, xvfb-run and a Vulkan driver (Mesa's lavapipe will do).
set -euo pipefail
cd "$(dirname "$0")/.."
size="${5:-1280x720}"
exec xvfb-run -a -s "-screen 0 ${size}x24" "${GODOT:-godot}" --path . --audio-driver Dummy --fixed-fps 60 \
  --resolution "$size" --script res://tools/shot.gd -- "$1" "$2" "${3:-1}" "${4:-}"
