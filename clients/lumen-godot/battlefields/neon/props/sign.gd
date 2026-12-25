# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name NeonSign
extends Prop
## A sign at the deck. Touched, it dies, stutters and comes back with another picture.

signal answered(sign: NeonSign)

const STUTTER: PackedFloat32Array = [0.0, 1.7, 0.1, 0.0, 1.3, 0.2, 0.0, 0.0, 2.4, 1.0]
const CALM: PackedFloat32Array = [0.05, 1.0]

## Its number in the multimesh of the city, whose shader draws the tubes.
@export_range(0, 2) var index := 0
@export_range(0, 15) var picture := 5
@export var color := NeonKit.PINK
## Where on the deck its light spills.
@export var pulse_at := Vector3.ZERO

var _sway := Spring.new(0.0, 260.0, 9.0)
@onready var _neon := place as Neon
@onready var _housing: Node3D = $Housing

func poke(point: Vector3) -> void:
	place.sfx("prop.neon", global_position, {"pitch": 1.0 - index * 0.08})
	_sway.v += 2.6
	($Sparks as Burst).fire(point)
	($Smoke as Burst).fire(point)
	var beats := CALM if NeonKit.is_calm(self) else STUTTER
	for i in beats.size(): place.after(i * 0.055, _beat.bind(beats, i))
	answered.emit(self)

func show_picture(next: int) -> void:
	picture = next % 16
	_neon.city.show_picture(index, picture)

func _beat(beats: PackedFloat32Array, i: int) -> void:
	_neon.power.value[NeonPower.SIGN_LEFT + index] = beats[i]
	if i == mini(4, beats.size() - 1): show_picture(picture + 3 + index)
	if i == beats.size() - 2: _neon.deck.pulse(pulse_at, NeonKit.light(color), 0.8)

func _process(delta: float) -> void: _housing.rotation.x = _sway.step(delta) * 0.05
