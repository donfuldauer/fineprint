# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name PrintSheet
extends Control
## The printed face of one style. Its children are the frame and the parts on it.

## Drawings by layout: "unit" has numbers, "land" has no text, "spell" is everything else.
@export var frames: Dictionary[String, Texture2D] = {}
## How much of each tint a frame takes, see cards/shaders/frame.gdshader.
@export var tints: Dictionary[String, Texture2D] = {}
@export_group("Tints")
## Tables of CardPalette.
@export var band_r := "metal"
@export var band_g := "glass"
## Taken by the first color of the card, and by the last one.
@export var first_b := "glass"
@export var last_a := "glass"
@export_group("Layout")
@export var only_land: Array[CanvasItem] = []
@export var never_land: Array[CanvasItem] = []
## Shown in the editor.
@export var preview: CardFace:
	set(value):
		preview = value
		if preview != null and is_node_ready(): show_face(preview)

@onready var frame: TextureRect = $Frame

func _ready() -> void:
	if preview != null and Engine.is_editor_hint(): show_face(preview)

static func layout_of(face: CardFace) -> String:
	return "land" if "LAND" in face.types else "unit" if face.has_stats or face.loyalty >= 0 else "spell"

func show_face(face: CardFace, status := CardStatus.new()) -> void:
	var layout := layout_of(face)
	for item in only_land: item.visible = layout == "land"
	for item in never_land: item.visible = layout != "land"
	_show_frame(layout, face)
	for part: PrintPart in find_children("*", "PrintPart"): part.show_face(face, status)

func _show_frame(drawing: String, face: CardFace) -> void:
	var hues := CardPalette.bands(face)
	var paint := frame.material as ShaderMaterial
	frame.texture = frames[drawing]
	paint.set_shader_parameter(&"tint_map", tints.get(drawing))
	paint.set_shader_parameter(&"count", hues.size())
	paint.set_shader_parameter(&"band_r", _band(band_r, hues, face))
	paint.set_shader_parameter(&"band_g", _band(band_g, hues, face))
	paint.set_shader_parameter(&"tint_b", _tint(first_b, hues[0], face))
	paint.set_shader_parameter(&"tint_a", _tint(last_a, hues[-1], face))

func _tint(table: String, hue: String, face: CardFace) -> Vector3:
	if table.is_empty(): return Vector3.ZERO
	var key := face.rarity if table.begins_with("rarity") else hue
	var colors: Dictionary[String, Color] = CardPalette.shared().get(table)
	var c: Color = colors.get(key, colors.values()[0])
	return Vector3(c.r, c.g, c.b)

func _band(table: String, hues: PackedStringArray, face: CardFace) -> PackedVector3Array:
	var band := PackedVector3Array()
	for i in 3: band.append(_tint(table, hues[mini(i, hues.size() - 1)], face))
	return band
