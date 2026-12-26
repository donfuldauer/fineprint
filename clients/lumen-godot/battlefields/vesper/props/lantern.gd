# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Lantern
extends Prop
## An iron lantern on a hook: a real swing, and light that swings with it.

## Two lanterns with different numbers don't swing alike.
@export var phase := 4.0
## Intensity of the lamp when calm.
@export var light := 2.86

var _sway := Pendulum.new(9.5, 0.42, 0.95)
var _flare := 0.0
@onready var _swing: Node3D = $Swing
@onready var _flame: Flame = $Swing/Flame
@onready var _halo: Flame = $Swing/Halo
@onready var _lamp: OmniLight3D = $Swing/Lamp

func poke(point: Vector3) -> void:
	var push := -1.0 if point.x > global_position.x else 1.0
	_sway.kick(Vector2(1.6, push * 4.4))
	_flare = 1.0
	var at := _flame.global_position
	place.sfx("prop.lantern", at)
	place.after(0.12, func() -> void: place.sfx("prop.bell", at, {"pitch": 1.9, "gain": 0.25}))
	($SparksRight if push > 0.0 else $SparksLeft).fire(at)

func swing(power: float) -> void:
	_sway.kick(Vector2(power * 0.5, power))
	_flare = maxf(_flare, power * 0.2)

func _process(delta: float) -> void:
	var time := place.time
	_sway.step(delta, Vector2(sin(time * 0.7 + phase) * 0.16, (0.12 + place.gust * 2.6) * sin(time * 1.1 + phase * 2.0)))
	_swing.rotation = Vector3(_sway.angle.x, 0.0, _sway.angle.y)
	_flare = maxf(0.0, _flare - delta * 0.7)
	var strength := 1.0 + _flare * 1.1 + place.surge * 0.6
	_lamp.light_energy = _flame.burn(strength, time) * light / PI
	_halo.burn(strength, time)
