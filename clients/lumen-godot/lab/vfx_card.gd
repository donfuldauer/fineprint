# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends CardNode
## Stand-in for a card: a square tile that can burn and flash.

@export var tile: MeshInstance3D

func set_face(new_face: CardFace) -> void:
	face = new_face
	var path := "res://shared/art/%s.webp" % face.art
	if ResourceLoader.exists(path): (tile.material_override as ShaderMaterial).set_shader_parameter(&"art", load(path))
func set_dissolve(amount: float, color := Color.WHITE) -> void:
	tile.visible = amount < 1.0
	tile.set_instance_shader_parameter(&"dissolve", amount)
	tile.set_instance_shader_parameter(&"ember", VfxMath.rgb(color.srgb_to_linear()))
func set_flash(amount: float, color := Color.WHITE) -> void:
	var c := color.srgb_to_linear()
	tile.set_instance_shader_parameter(&"flash", Vector4(c.r, c.g, c.b, amount))
