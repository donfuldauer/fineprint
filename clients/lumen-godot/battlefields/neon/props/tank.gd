# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonTank
extends Prop
## A wooden rain tank. Its staves weep, and jet when it is shaken.

var _tilt_x := Spring.new(0.0, 130.0, 4.0)
var _tilt_z := Spring.new(0.0, 130.0, 4.0)
@onready var _body: Node3D = $Body

func poke(point: Vector3) -> void:
	place.sfx("prop.water", global_position, {"pan": -0.65})
	place.sfx("prop.bell", global_position, {"pan": -0.65, "pitch": 0.45, "gain": 0.4})
	_tilt_x.v += (place as Neon).random.randf_range(-4.0, 4.0) + 3.0
	_tilt_z.v += 5.0 if point.x > global_position.x else -5.0
	(place as Neon).power.value[NeonPower.TANK] = 3.5
	($Splash as Burst).fire()
	($Leak as Burst).fire()

func _process(delta: float) -> void:
	_body.rotation = Vector3(_tilt_x.step(delta) * 0.035, 0.0, -_tilt_z.step(delta) * 0.035)
