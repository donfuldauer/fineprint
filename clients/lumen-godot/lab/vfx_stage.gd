# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends Stage
## Stand-in for the real stage: camera, shake and flash only.

@export var eye: Camera3D
## Adds light to the whole picture.
@export var pulse: MeshInstance3D

var _trauma := 0.0
var _flash := 0.0
var _tint := Vector3.ONE
var _time := 0.0
var _home: Vector3

func _enter_tree() -> void:
	add_to_group(&"stage")
	camera = eye
func _ready() -> void:
	_home = eye.position
func shake(trauma: float) -> void:
	if not reduced_motion: _trauma = minf(1.0, _trauma + trauma)
func flash(amount: float, color := Color.WHITE) -> void:
	_flash = maxf(_flash, amount * (0.15 if reduced_motion else 1.0))
	_tint = Vector3(color.r, color.g, color.b)
func _process(dt: float) -> void:
	_time += dt
	_flash = maxf(0.0, _flash - dt * 3.2)
	pulse.visible = _flash > 0.0
	pulse.set_instance_shader_parameter(&"light", _tint * _flash * 0.22)
	_trauma = maxf(0.0, _trauma - dt * 1.5)
	eye.position = _home + Vector3(sin(_time * 57.0) * 0.28, sin(_time * 71.0) * 0.22, 0.0) * _trauma * _trauma
