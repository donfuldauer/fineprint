# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonLantern
extends Prop
## A paper lantern on a string with others, which carries a knock along.

## Its place on the string, which is also its channel of the mains.
@export_range(0, 4) var index := 0

var _x := Spring.new(0.0, 34.0, 1.1)
var _z := Spring.new(0.0, 34.0, 1.1)
@onready var _neon := place as Neon
@onready var _hang: Node3D = $Hang

func poke(point: Vector3) -> void:
	place.sfx("prop.lantern", global_position, {"pitch": 0.85 + index * 0.12})
	_z.v += -7.0 if point.x > global_position.x else 7.0
	_x.v -= 5.0
	_neon.power.value[NeonPower.LANTERN + index] = 3.6
	($Motes as Burst).fire()
	for other: NeonLantern in get_parent().get_children():
		var away := other.index - index
		if away != 0: place.after(absf(away) * 0.09, other.knock.bind(3.2 / away))

func knock(push: float) -> void:
	_z.v += push
	_neon.power.value[NeonPower.LANTERN + index] = maxf(_neon.power.value[NeonPower.LANTERN + index], 1.7)

func _process(delta: float) -> void:
	_z.target = sin(place.time * 1.1 + index * 0.9) * 0.09
	_x.target = sin(place.time * 0.8 + index * 1.7) * 0.06
	_hang.rotation = Vector3(_x.step(delta), 0.0, _z.step(delta))
