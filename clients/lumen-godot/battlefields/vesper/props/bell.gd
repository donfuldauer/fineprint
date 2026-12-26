# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Bell
extends Prop
## The passing bell in its cote. It speaks at the end of a swing.

signal rung

var _sway := Pendulum.new(13.0, 0.38, 1.0)
var _tongue := Pendulum.new(20.0, 0.3, 0.6)
var _last := 0.0
var _tolls := 0
@onready var _swing: Node3D = $Model/Cote/Swing
@onready var _clapper: Node3D = $Model/Cote/Swing/Clapper

func poke(_point: Vector3) -> void:
	toll(1.0)
	rung.emit()

func toll(power: float) -> void:
	_sway.kick(Vector2(4.6 * power, 0.0))
	_tolls = maxi(_tolls, roundi(2.0 + power * 2.0))

func _process(delta: float) -> void:
	var time := place.time
	var before := _sway.v.x
	_sway.step(delta, Vector2(sin(time * 0.8) * 0.06 + place.gust * 0.5, 0.0))
	_tongue.step(delta, Vector2(-_sway.angle.x * 9.0, 0.0))
	_swing.rotation.x = _sway.angle.x
	_clapper.rotation.x = _tongue.angle.x * 0.6
	if _tolls > 0 and signf(before) != signf(_sway.v.x) and absf(_sway.angle.x) > 0.24 and time - _last > 0.45:
		_last = time
		_tolls -= 1
		place.sfx("prop.bell", $Ring.global_position, {"pitch": 0.75, "gain": minf(1.0, absf(_sway.angle.x) * 1.3)})
		$Ring.fire()
