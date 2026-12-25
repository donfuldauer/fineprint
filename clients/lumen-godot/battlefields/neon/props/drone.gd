# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonDrone
extends Prop
## A courier drone that patrols the back rail and peeks at the table. Touched, it flips.

## Middle of its patrol.
@export var anchor := Vector3(0.6, 0.36, -7.1)

var _at := Vector3.ZERO
var _wobble := Spring.new(0.0, 90.0, 3.2)
var _pitch := Spring.new(0.0, 90.0, 3.4)
var _lift := Spring.new(0.0, 40.0, 4.0)
var _flip := 0.0
var _spin := 0.0
@onready var _body: Node3D = $Body

func _ready() -> void: _at = anchor

func poke(_point: Vector3) -> void:
	place.sfx("prop.robot", _at, {"pitch": 1.5})
	_wobble.v += 9.0
	_pitch.v -= 5.0
	_lift.v += 5.0
	_flip += TAU
	(place as Neon).power.value[NeonPower.DRONE] = 3.0
	($Sparks as Burst).fire(_body.global_position)

func _process(delta: float) -> void:
	var t := place.time
	var before := _at.x
	_at = Vector3(
		NeonKit.damp(_at.x, anchor.x + sin(t * 0.23) * 2.3, 1.6, delta),
		anchor.y + sin(t * 1.9) * 0.05 + _lift.step(delta) * 0.35,
		anchor.z + sin(t * 0.37) * 0.2)
	var turned := minf(_flip, delta * (6.0 + _flip * 2.2))
	_flip -= turned
	_spin += turned
	var drift := (_at.x - before) / delta if delta > 0.0 else 0.0
	_body.position = _at
	_body.rotation = Vector3(0.24 + _pitch.step(delta) * 0.12, sin(t * 0.3) * 0.5, -drift * 0.22 + _wobble.step(delta) * 0.08 + _spin)
