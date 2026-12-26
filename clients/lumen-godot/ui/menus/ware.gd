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

var _shines := false
var _pointer := Vector3.ZERO
var _aim := Vector3.ZERO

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
	if dims: (%Name as Label).add_theme_font_size_override(&"font_size", 12)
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
	(%Token as Control).set_instance_shader_parameter(&"hue", Vector4(hue.r, hue.g, hue.b, 1.0))
	(%Icon as UiIcon).pixels = 40
	(%Icon as UiIcon).symbol = icon_name
	(%Icon as Control).modulate = hue.lerp(Color.WHITE, 0.35)
	return self

## A sleeve: light wanders over it, and it leans toward the pointer.
func shining() -> Ware:
	_shines = true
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
	if _shines:
		mouse_exited.connect(_turn.bind(Vector3.ZERO))
		(%Picture as Control).set_instance_shader_parameter(&"sheen", 0.0 if UiKit.still else 1.0)
	set_process(false)
	_shape()
	_light()

func _gui_input(event: InputEvent) -> void:
	if not _shines or UiKit.still or not event is InputEventMouseMotion: return
	var view := (%View as Control).get_global_rect()
	var at := (((event as InputEventMouse).global_position - view.position) / view.size * 2.0 - Vector2.ONE).clampf(-1, 1)
	_turn(Vector3(at.x, at.y, 1.0))

func _turn(to: Vector3) -> void:
	_aim = to
	set_process(true)

func _process(delta: float) -> void:
	_pointer = _pointer.lerp(_aim, 1.0 - exp(-delta * 12.0))
	(%Picture as ArtPicture).lean = Vector2(_pointer.x, _pointer.y) * _pointer.z * deg_to_rad(14)
	(%Picture as Control).set_instance_shader_parameter(&"glare", _pointer)
	if _pointer.distance_to(_aim) < 0.002: set_process(false)

func _shape() -> void:
	# A full picture must not ask for its own width, or the cell could never shrink again.
	var width := minf(floorf(size.x), most) if most > 0 else size.x
	(%View as Control).custom_minimum_size = Vector2(width if most > 0 and most < size.x else 0.0, roundf(width * ratio))
	(%View as Control).size_flags_horizontal = SIZE_SHRINK_CENTER if most > 0 and most < size.x else SIZE_FILL

func _light() -> void:
	(%Rim as Control).theme_type_variation = StringName("Rim" + ("Round" if round_shape else "") + ("On" if button_pressed else ""))
	(%Name as Label).add_theme_color_override(&"font_color", UiKit.color(&"gold_hi" if button_pressed else &"dim"))
	if dims: (%Picture as ArtPicture).grade = Vector2.ONE if button_pressed or is_hovered() else Vector2(0.8, 0.75)
