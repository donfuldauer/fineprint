# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PortraitLane
extends SubViewport
## Photographs one card at a time, straight on and evenly lit.

@export var looks: Dictionary[String, ShaderMaterial] = {}

@onready var _card: ColorRect = $Card

var _turn := 0
var _served := 0

func shoot(face: CardFace, width: int, art: CardArt, ink: Texture2D) -> Texture2D:
	var ticket := _turn
	_turn += 1
	while _served != ticket: await RenderingServer.frame_post_draw
	size = Vector2i(width, roundi(width * 1.4))
	var look: ShaderMaterial = looks.get(face.style, looks["standard"])
	_card.material = look
	for pair: Array in Card.face_parameters(face, art): look.set_shader_parameter(pair[0], pair[1])
	look.set_shader_parameter(&"ink_map", ink)
	look.set_shader_parameter(&"printed", Vector2(1, 0))
	render_target_update_mode = UPDATE_ONCE
	await RenderingServer.frame_post_draw
	var made := PrintedTexture.copy(get_texture())
	_served += 1
	return made
