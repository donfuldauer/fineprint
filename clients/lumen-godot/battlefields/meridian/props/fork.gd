# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Fork
extends Prop
## A tuning crystal. It rings one note of a pentatonic row.

## It was played by hand.
signal played

@export var body: Node3D
@export var stone: GeometryInstance3D
@export var tint := Color("6f8cff")
## Multiplier of the pitch.
@export var note := 1.0
@export var phase := 0.0

var _glow := 0.0
var _ring := 0.0
@onready var _rest := body.position.y

func _ready() -> void:
	var c := tint.srgb_to_linear()
	for burst: Burst in [$Rings, $Motes]: burst.set_instance_shader_parameter(&"tint", Vector3(c.r, c.g, c.b))

func poke(_point: Vector3) -> void:
	strike()
	played.emit()

func strike(power := 1.0) -> void:
	_ring = 1.0
	_glow = 0.85 * power
	place.sfx("prop.bell", global_position, {"pitch": note, "gain": power * 0.8})
	place.sfx("prop.crystal", global_position, {"pitch": note * 1.5, "gain": 0.3 * power})
	$Rings.fire()
	$Motes.fire()
	(place as Meridian).table.pulse(Vector3(global_position.x, 0, -6.6), tint.srgb_to_linear(), 0.55 * power)

func _process(delta: float) -> void:
	_ring = Meridian.damp(_ring, 0.0, 1.5, delta)
	_glow = Meridian.damp(_glow, 0.12 + 0.06 * sin(place.time * 1.1 + phase), 1.8, delta)
	stone.set_instance_shader_parameter(&"glow", _glow)
	stone.scale.x = 1.0 + sin(place.time * 70.0 * note) * 0.13 * _ring
	body.position.y = _rest + absf(sin(place.time * 9.0)) * _ring * 0.03
