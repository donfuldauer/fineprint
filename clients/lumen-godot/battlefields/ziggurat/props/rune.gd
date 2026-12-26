# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Rune
extends Prop
## One of the five sun runes.

signal poked(rune: Rune)

@export var sign_seed := 4.0
@export var pitch := 1.0

## Light in the sign.
var level := 0.0:
	set(value):
		level = value
		_face.set_instance_shader_parameter(&"level", value)
## Seconds until it goes out. Negative when it is asleep.
var left := -1.0

@onready var _face: MeshInstance3D = $Face
@onready var _halo: Halo = $Halo

func _ready() -> void: _face.set_instance_shader_parameter(&"sign_seed", sign_seed)

func poke(_point: Vector3) -> void:
	place.sfx("prop.stone", global_position, {"pitch": pitch})
	$Dust.fire()
	poked.emit(self)

func wake() -> void:
	place.glide(0.5, func(k: float) -> void: level = 0.0 if left < 0.0 else 4.0 - 3.0 * k)
	_halo.level = 1.0
	$Motes.fire()
	$Ring.fire()

func sleep() -> void:
	left = -1.0
	var from := level
	place.glide(1.2, func(k: float) -> void:
		level = from * (1.0 - k)
		_halo.level = 1.0 - k)

## Glows for a moment without waking.
func glimmer(seconds: float, strength: float) -> void:
	place.glide(seconds, func(k: float) -> void: if left < 0.0: level = sin(k * PI) * strength)
