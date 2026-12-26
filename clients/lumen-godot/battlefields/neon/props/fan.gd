# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonFan
extends Prop
## An air mover. Touched, it races and blows old handbills out of its housing.

const CALM := 2.2

var _speed := CALM
@onready var _blades: Node3D = $Blades
@onready var _height := _blades.position.y

func poke(_point: Vector3) -> void:
	place.sfx("prop.robot", global_position, {"pan": 0.65, "pitch": 0.55})
	_speed = minf(60.0, _speed + 26.0)
	(place as Neon).power.value[NeonPower.FAN] = 7.0
	($Handbills as Burst).fire()
	($Dust as Burst).fire()

func _process(delta: float) -> void:
	_speed = NeonKit.damp(_speed, CALM, 0.7, delta)
	_blades.rotation.y = fposmod(_blades.rotation.y - _speed * delta, TAU)
	_blades.position.y = _height + (sin(place.time * 90.0) * 0.004 if _speed > 12.0 else 0.0)
