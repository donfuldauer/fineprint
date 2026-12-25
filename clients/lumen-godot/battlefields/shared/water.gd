# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Water
extends MeshInstance3D
## Water that remembers its last four ripples. The material uses shared/shaders/water.gdshader.

@export var height := 0.0

var _ripples: Array[Vector4] = [Vector4(0, 0, -100, 0), Vector4(0, 0, -100, 0), Vector4(0, 0, -100, 0), Vector4(0, 0, -100, 0)]
var _next := 0
@onready var _place := Place.of(self)

func ripple(x: float, z: float, strength := 1.0) -> void:
	_ripples[_next] = Vector4(x, z, _place.time, strength)
	_next = (_next + 1) % 4
	(material_override as ShaderMaterial).set_shader_parameter(&"ripples", _ripples)
