# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Ware
extends UiButton
## A picture with a name that can be chosen: a place, a companion, a sleeve or a portrait.

## Height of the picture as a part of its width.
@export var ratio := 0.5625
## Widest picture. 0 fills the cell.
@export var most := 0.0
@export var round_shape := false
## Fades the ones that are not chosen.
@export var dims := false

func fill(label: String, note := "") -> Ware:
	(%Name as Label).text = label
	named(label)
	accessibility_description = note
	tooltip_text = note
	return self

func shaped(ratio_: float, most_ := 0.0, round_ := false, dims_ := false) -> Ware:
	ratio = ratio_
	most = most_
	round_shape = round_
	dims = dims_
	return self

func with_texture(texture: Texture2D) -> Ware:
	(%Picture as ArtPicture).texture = texture
	(%Picture as ArtPicture).focus = Vector2(0.5, 0.5)
	return self

func with_art(slug: String) -> Ware:
	(%Picture as ArtPicture).slug = slug
	(%Picture as ArtPicture).portrait()
	return self

## A token in one color with an icon.
func with_token(icon_name: String, hue: Color) -> Ware:
	(%Picture as Control).hide()
	(%Token as Control).show()
	(%Token as Control).set_instance_shader_parameter(&"hue", hue)
	(%Icon as UiIcon).pixels = 32
	(%Icon as UiIcon).symbol = icon_name
	(%Icon as Control).modulate = hue.lerp(Color.WHITE, 0.35)
	return self

func with_icon(icon_name: String) -> Ware:
	(%Icon as UiIcon).symbol = icon_name
	return self

func _ready() -> void:
	super()
	if round_shape: (%Picture as ArtPicture).radius = 9999
	resized.connect(_shape)
	toggled.connect(_light.unbind(1))
	mouse_entered.connect(_light)
	mouse_exited.connect(_light)
	_shape()
	_light()

func _shape() -> void:
	# A full picture must not ask for its own width, or the cell could never shrink again.
	var width := minf(floorf(size.x), most) if most > 0 else size.x
	(%View as Control).custom_minimum_size = Vector2(width if most > 0 and most < size.x else 0.0, roundf(width * ratio))
	(%View as Control).size_flags_horizontal = SIZE_SHRINK_CENTER if most > 0 and most < size.x else SIZE_FILL

func _light() -> void:
	(%Rim as Control).theme_type_variation = StringName("Rim" + ("Round" if round_shape else "") + ("On" if button_pressed else ""))
	(%Name as Label).add_theme_color_override(&"font_color", UiKit.color(&"gold_hi" if button_pressed else &"dim"))
	if dims: (%Picture as ArtPicture).grade = Vector2.ONE if button_pressed or is_hovered() else Vector2(0.8, 0.75)
