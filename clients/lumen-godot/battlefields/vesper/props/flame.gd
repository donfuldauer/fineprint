# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name Flame
extends Halo
## A flame that flickers, or the light around it.

## How deep the light dips.
@export_range(0.0, 1.0) var flicker := 0.22
## 0..1. Flames with different numbers move differently.
@export_range(0.0, 1.0) var rhythm := 0.0

func _ready() -> void:
	super()
	set_instance_shader_parameter(&"seed_offset", rhythm)

## Shows the flame at a strength, 1 is calm and 0 is out. Returns how bright it is right now.
func burn(strength: float, time: float) -> float:
	var p := rhythm * 60.0
	var light := strength * (1.0 - flicker * (0.5 + 0.28 * sin(time * 9.1 + p) + 0.22 * sin(time * 17.3 + p * 2.1)))
	visible = strength > 0.002
	if visible:
		scale = Vector3.ONE * size * (0.75 + 0.25 * minf(1.5, strength))
		set_instance_shader_parameter(&"tint", Vector4(color.r * light, color.g * light, color.b * light, minf(1.0, strength * 1.5)))
	return light
