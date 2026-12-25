# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardsTable
extends Node3D
## Neutral light, floor and camera for the card and sleeve labs.

## How far hanging cards are from the camera.
const DISTANCE := 8.0

@onready var camera: Camera3D = $Camera

func view(from: Vector3, to: Vector3, fov: float) -> void:
	camera.fov = fov
	camera.look_at_from_position(from, to)

## World units per pixel at the distance of hanging cards.
func unit() -> float:
	return 2 * tan(deg_to_rad(camera.fov) / 2) * DISTANCE / get_viewport().get_visible_rect().size.y

## Puts a card in front of the camera, `width` pixels wide, centred at a place on the screen.
func hang(card: Node3D, at: Vector2, width: float, turn := Vector3.ZERO) -> void:
	var middle := get_viewport().get_visible_rect().size / 2
	camera.add_child(card)
	card.position = Vector3(at.x - middle.x, middle.y - at.y, 0) * unit() + Vector3(0, 0, -DISTANCE)
	card.rotation_order = EULER_ORDER_XYZ
	card.rotation = turn
	card.scale = Vector3.ONE * width * unit()
