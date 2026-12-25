# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Orrery
extends Prop
## Three brass rings, each with a world, around a small sun. Clicks spin them up.

const FASTEST := 26.0

## Radians per second at rest, from the outer ring to the inner one.
@export var rates: PackedFloat32Array = [0.35, -0.6, 1.0]

var _speed := 1.0
@onready var _model: Node3D = $Model
@onready var _rest := _model.position.y
@onready var _frames: Array[Node3D] = [$Model/Orrery/Frame0, $Model/Orrery/Frame1, $Model/Orrery/Frame2]
@onready var _rings: Array[Node3D] = [$Model/Orrery/Frame0/Ring0, $Model/Orrery/Frame1/Ring1, $Model/Orrery/Frame2/Ring2]
@onready var _edge: Node3D = $Edge
@onready var _thrown: GPUParticles3D = $Edge/Thrown

func _ready() -> void: for frame in _frames: frame.rotation_order = EULER_ORDER_XYZ

func poke(point: Vector3) -> void:
	place.sfx("prop.bell", global_position, {"pan": 0.65, "pitch": 0.75 + minf(1.0, _speed / 24.0) * 0.6, "gain": 0.7})
	_speed = minf(FASTEST, _speed + 9.0)
	var meridian := place as Meridian
	meridian.power[Meridian.Power.ORRERY] = 2.6
	$Sparks.fire(point)
	if _speed > 24.0: meridian.table.pulse(global_position * Vector3(0.9, 0, 1), Meridian.PEACH, 1.2)

func _process(delta: float) -> void:
	_speed = Meridian.damp(_speed, 1.0, 0.42, delta)
	for i in 3:
		_rings[i].rotation.y += rates[i] * _speed * delta
		_frames[i].rotation.y += rates[i] * 0.24 * _speed * delta
	_model.position.y = _rest + sin(place.time * 0.9) * 0.02
	# Fast spin throws light off the rings.
	_thrown.emitting = _speed > 6.0
	if not _thrown.emitting: return
	var a := place.time * 17.0
	_edge.transform = Transform3D(Basis(Vector3.UP, -a), _model.position + Vector3(cos(a) * 0.55, sin(a * 0.7) * 0.3, sin(a) * 0.55))
