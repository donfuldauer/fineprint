# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Gong
extends Prop
## The sun gong: a heavy swing, a visible wave and a long note.

var _swing := Pendulum.new(20.0, 0.55, 0.7)
var _ring := 0.0
@onready var _hang: Node3D = $Model/Frame/Hang
@onready var _halo: Halo = $Halo

func poke(_point: Vector3) -> void: strike(1.0)

func strike(power: float) -> void:
	_swing.kick(Vector2(3.4, 0.5) * power)
	_ring = minf(1.4, _ring + power)
	place.sfx("prop.bell", _halo.global_position, {"pitch": 0.62, "gain": power})
	$Ring0.fire()
	place.after(0.16, $Ring1.fire)
	place.after(0.32, $Ring2.fire)
	$Sparks.fire()
	var ziggurat := place as Ziggurat
	ziggurat.water.ripple(10.1, -5.2, 0.8)
	ziggurat.water.ripple(9.2, -7.8, 0.8)
	ziggurat.table.pulse(Vector3(9, 0, -6), Color(1, 0.6, 0.2), 0.55)
	place.blow(0.25 * power)

func _process(delta: float) -> void:
	_swing.step(delta, Vector2(sin(place.time * 0.9) * 0.12 + place.gust * 1.2, 0.0))
	_ring = maxf(0.0, _ring - delta * 0.55)
	_hang.rotation = Vector3(_swing.angle.x, 0.0, _swing.angle.y * 0.4 + (sin(place.time * 70.0) * 0.006 * _ring if _ring > 0.05 else 0.0))
	_halo.level = _ring * 0.7
