# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Control
## Three gems that light up one after the other while somebody thinks.

func _process(_delta: float) -> void: if is_visible_in_tree() and not UiKit.still: queue_redraw()
func _draw() -> void:
	for i in 3:
		var t := fposmod(Time.get_ticks_msec() / 1000.0 - i * 0.16, 1.3) / 1.3
		var k := 0.0 if UiKit.still else smoothstep(0.0, 0.3, t) * (1.0 - smoothstep(0.3, 0.6, t))
		var r := 4.5 * lerpf(0.8, 1.25, k)
		var c := Vector2(5 + i * 12, size.y * 0.5)
		draw_colored_polygon([c + Vector2(0, -r), c + Vector2(r, 0), c + Vector2(0, r), c + Vector2(-r, 0)], Color(UiKit.color(&"gold"), lerpf(0.25, 1.0, k)))
