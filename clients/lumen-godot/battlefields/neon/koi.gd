# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonKoi
extends Path3D
## The secret of the three signs: a small fish of light swims once around the deck.

## It passes this point of the rim.
signal surfaced(at: Vector3)

@export var seconds := 9.0

var _run := 0.0
var _wave := 0
var _swimming := false
@onready var _place := Place.of(self)
@onready var _follow: PathFollow3D = $Follow
@onready var _fish: MeshInstance3D = $Follow/Model/Fish
@onready var _trail: GPUParticles3D = $Follow/Trail

func swim() -> void:
	_place.sfx("signature.rise", Vector3.ZERO, {"gain": 0.6, "pitch": 1.3})
	_run = 0.0
	_wave = 0
	_swimming = true
	_trail.emitting = true
	_swim(0.0)
	_fish.visible = true

func _process(delta: float) -> void:
	if _swimming: _swim(delta)

func _swim(delta: float) -> void:
	_run = minf(1.0, _run + delta / seconds)
	_follow.progress_ratio = _run
	_fish.set_instance_shader_parameter(&"fade", 1.5 * minf(1.0, minf(_run * 8.0, (1.0 - _run) * 8.0)))
	if int(_run * 10.0) > _wave:
		_wave = int(_run * 10.0)
		surfaced.emit(_follow.global_position * Vector3(0.85, 1, 1))
	if _run < 1.0: return
	_swimming = false
	_trail.emitting = false
	_fish.visible = false
