# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonPower
extends Node
## The mains of the roof. Every glowing thing belongs to a channel, whose brightness eases back to its
## level. Channel 0 is always on. The materials read it through shaders/power.gdshaderinc.

const CHANNELS := 24
const SIGN_LEFT := 1
const SIGN_RIGHT := 2
const SIGN_SMALL := 3
const ROBOT := 4
const DRONE := 5
const VENT := 6
const FAN := 7
const TANK := 8
const RIM := 9
const LANTERN := 10 # To 14.
const LIGHTNING := 17
## Channels that fail in a blackout: 1 up to this one, without it.
const FAILING := 17

## Materials whose shader has the uniform `power`.
@export var materials: Array[ShaderMaterial] = []

var value := PackedFloat32Array()
var level := PackedFloat32Array()
@onready var _place := Place.of(self)

func _init() -> void:
	value.resize(CHANNELS)
	value.fill(1.0)
	value[LIGHTNING] = 0.0
	level = value.duplicate()

func _process(delta: float) -> void:
	for i in CHANNELS: value[i] = NeonKit.damp(value[i], level[i], 30.0 if i == LIGHTNING else 3.2, delta)
	for material in materials: material.set_shader_parameter(&"power", value)

func flare(amount: float) -> void:
	for i in range(1, FAILING): value[i] = maxf(value[i], 1.0 + amount * 1.8)

func cut(seconds: float) -> void:
	for i in range(1, FAILING):
		value[i] = 0.02
		level[i] = 0.02
		_place.after(seconds + (i % 7) * 0.09, func() -> void:
			level[i] = 1.0
			value[i] = 2.6)
