# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Exhibit
extends Node3D
## One large card that floats beside the menu and leans toward the pointer.

@export var distance := 8.0
@export var wide_offset := Vector2(2.05, 0.05)
@export var wide_size := 2.5
@export var tall_offset := Vector2(0, 0.9)
@export var tall_size := 1.7

var _card: CardNode

## Null and "" remove the card. A sleeve alone shows the back.
func show_card(face: CardFace, sleeve := "") -> void:
	if face == null and sleeve == "":
		if _card: Cards.recycle(_card)
		_card = null
		return
	if _card == null:
		_card = Cards.create()
		add_child(_card)
		# Clicks go through to the scenery.
		_card.hit_body().collision_layer = 0
	if sleeve: _card.set_sleeve(sleeve)
	_card.set_face(face)
	_card.set_mode("card", true)

func _process(_delta: float) -> void:
	if _card == null: return
	var stage := Stage.of(self)
	var camera := stage.camera
	var room := get_viewport().get_visible_rect().size
	var aspect := room.x / room.y
	var wide := aspect > 1.2
	var pointer: Vector2 = stage.rig.pointer
	var time: float = stage.time
	var offset := wide_offset * Vector2(aspect / 1.78, 1) if wide else tall_offset
	var turn := camera.global_basis.get_rotation_quaternion() * Quaternion(Vector3.UP, pointer.x * 0.28 + sin(time * 0.6) * 0.1 - 0.16) * Quaternion(Vector3.RIGHT, -pointer.y * 0.18)
	CardPose.new(camera.global_transform * Vector3(offset.x, offset.y + sin(time * 0.9) * 0.05, -distance), turn, wide_size if wide else tall_size).apply(_card)
	_card.set_pointer(pointer)
