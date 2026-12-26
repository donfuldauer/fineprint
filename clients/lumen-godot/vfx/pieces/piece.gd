# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name VfxPiece
extends MeshInstance3D
## One large shape in use: a ring, seal, pillar, ghost. Set the fields each step, then give it back.
## The uniforms of piece.gdshaderinc can also be animated as instance shader parameters.

var progress := 0.0:
	set(v):
		progress = v
		set_instance_shader_parameter(&"progress", v)
## Below 0.002 it is not drawn.
var fade := 0.0:
	set(v):
		fade = v
		visible = v > 0.002
		if visible: set_instance_shader_parameter(&"fade", v)
var seed := 0.0:
	set(v):
		seed = v
		set_instance_shader_parameter(&"seed", v)
var params := Vector4.ZERO:
	set(v):
		params = v
		set_instance_shader_parameter(&"params", v)

func colors(a: Color, b := a, strength := 1.0) -> void:
	set_instance_shader_parameter(&"color_a", VfxMath.rgb(a) * strength)
	set_instance_shader_parameter(&"color_b", VfxMath.rgb(b) * strength)
func grow(factor: float) -> void:
	scale = Vector3.ONE * maxf(factor, 0.001)
func reset(new_seed: float) -> void:
	transform = Transform3D.IDENTITY
	fade = 0.0
	progress = 0.0
	params = Vector4.ZERO
	seed = new_seed
