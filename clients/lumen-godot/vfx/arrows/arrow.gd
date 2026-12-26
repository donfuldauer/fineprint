# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxArrow
extends Node3D
## Curved arrow with a reticle where it lands. Drawn over the table, so that a link is never hidden.
## Set the ends as often as needed. After `release` it fades and frees itself.

const FADE := 0.2

@export var look: VfxArrowLook
@export var shaft: MeshInstance3D
@export var mark: MeshInstance3D

var _age := 0.0
var _leaving := 0.0
var _released := false
var _placed := false

func _ready() -> void:
	for part: MeshInstance3D in [shaft, mark]:
		part.visible = false
		part.set_instance_shader_parameter(&"color_a", VfxMath.rgb(look.color_a))
		part.set_instance_shader_parameter(&"color_b", VfxMath.rgb(look.color_b))
		part.set_instance_shader_parameter(&"pattern", look.pattern)
	shaft.set_instance_shader_parameter(&"width", look.width)
func set_ends(from: Vector3, to: Vector3) -> void:
	_placed = true
	# Cubic whose handles stand above the ends: leaves steeply, lands at a readable angle.
	var top := minf(2.4, 0.25 + Vector2(to.x - from.x, to.z - from.z).length() * look.lift)
	var b := VfxMath.at_height(from.lerp(to, 0.2), maxf(from.y, to.y) + top * 1.35)
	var c := VfxMath.at_height(from.lerp(to, 0.66), to.y + top * 0.42)
	var total := 0.0
	var last := from
	for i in 16:
		var p := from.bezier_interpolate(b, c, to, (i + 1) / 16.0)
		total += last.distance_to(p)
		last = p
	shaft.set_instance_shader_parameter(&"point_a", from)
	shaft.set_instance_shader_parameter(&"point_b", b)
	shaft.set_instance_shader_parameter(&"point_c", c)
	shaft.set_instance_shader_parameter(&"point_d", to)
	shaft.set_instance_shader_parameter(&"total", maxf(total, 0.01))
	mark.global_position = to + Vector3.UP * 0.04
func release() -> void:
	_released = true
func _process(dt: float) -> void:
	if _released:
		_leaving += dt
		if _leaving > FADE or not _placed: return queue_free()
	if not _placed: return
	_age += dt
	var stage := Stage.of(self)
	var calm := stage != null and stage.reduced_motion
	var stay := 1.0 - minf(_leaving / FADE, 1.0)
	var fade := minf(_age / 0.1, 1.0) * stay
	var land := clampf((_age - (0.0 if calm else 0.16)) / 0.26, 0.0, 1.0)
	shaft.visible = fade > 0.0
	shaft.set_instance_shader_parameter(&"fade", fade)
	shaft.set_instance_shader_parameter(&"grow", 1.0 if calm else VfxMath.out_cubic(minf(_age / 0.24, 1.0)))
	mark.visible = fade > 0.0
	mark.set_instance_shader_parameter(&"fade", minf(land * 3.0, 1.0) * stay)
	mark.scale = Vector3.ONE * look.reticle * (1.0 if calm else 1.7 - 0.7 * VfxMath.out_back(land)) * (1.0 + _leaving * 1.5)
