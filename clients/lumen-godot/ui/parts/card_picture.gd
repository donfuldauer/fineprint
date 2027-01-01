# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardPicture
extends Control
## A card as a flat picture. It keeps its shape while the game paints it, and leans toward the pointer.

const PAD := 32.0
static var _grid: ArrayMesh

## Width in layout pixels. 0 takes the width that the container gives, and sets the height.
@export var card_width := 0.0: set = _set_width
## Leans with this many degrees when `follow_pointer` was called.
@export var degrees := 9.0
## 0 for none.
@export var shadow := 0.55: set = _set_shadow
var face: CardFace
var chosen := false: set = _set_chosen

var _picture: Texture2D
var _ticket := 0
## Width of the painted picture, in screen pixels.
var _painted := 0
var _pointer := Vector2.ZERO
var _aim := Vector2.ZERO
var _over := 0.0
var _hovered := false
var _crop := false
var _zoom := 1.0
var _name: Label

func _init(card: CardFace = null, width := 0.0) -> void:
	mouse_filter = MOUSE_FILTER_IGNORE
	material = preload("res://ui/materials/card_picture.tres")
	card_width = width
	face = card
	set_process(false)

func _ready() -> void:
	_fit()
	show_face(face)

## Null shows a card back.
func show_face(card: CardFace) -> void:
	face = card
	_ticket += 1
	var ticket := _ticket
	accessibility_name = card.name if card else "Card"
	_painted = 0
	if not is_inside_tree(): return
	if _name: _name.queue_free()
	_name = null
	set_instance_shader_parameter(&"hue", UiKit.hue(card.colors) if card else UiKit.color(&"gold"))
	set_instance_shader_parameter(&"foil", 1.0 if card and card.foil else 0.0)
	set_instance_shader_parameter(&"blank", 0.0 if card else 1.0)
	set_instance_shader_parameter(&"ready", 0.0 if card and _picture == null else 1.0)
	queue_redraw()
	if card == null or not UiKit.portrait.is_valid(): return
	_painted = _wanted()
	# Before the first layout nobody knows the size. It is painted as soon as the size is there.
	if _painted == 0: return
	var painted: Texture2D = await UiKit.portrait.call(card, _painted)
	if ticket != _ticket or not is_inside_tree(): return
	if painted == null: return _fail()
	var fresh := _picture == null
	_picture = painted
	queue_redraw()
	if fresh and not UiKit.still:
		create_tween().tween_method(func(v: float) -> void: set_instance_shader_parameter(&"ready", v), 0.0, 1.0, 0.25)
	else: set_instance_shader_parameter(&"ready", 1.0)

## Width that makes the picture sharp, in screen pixels. A detail shows only a part of the card.
func _wanted() -> int:
	var width := card_width if card_width > 0 else size.x
	return 0 if width <= 0 else ceili(clampf(width * _zoom * UiKit.pixels(self), 60.0, 1024.0))

## Paints again when the card is shown larger than it was painted, once the size rests.
func _sharpen() -> void:
	if face == null or not is_inside_tree() or not UiKit.portrait.is_valid() or _wanted() <= _painted * 1.04: return
	if _painted == 0:
		show_face(face)
		return
	_ticket += 1
	var ticket := _ticket
	await get_tree().create_timer(0.12).timeout
	if ticket == _ticket and is_inside_tree(): show_face(face)

## A square detail for lists: the art, without the frame of the card.
func crop(square: Vector2, zoom := 1.22, top := 0.27) -> CardPicture:
	custom_minimum_size = square
	card_width = 0
	_crop = true
	_zoom = zoom
	shadow = 0.0
	set_instance_shader_parameter(&"region", Vector4((1.0 - 1.0 / zoom) * 0.5, top / (zoom * 1.4), 1.0 / zoom, square.y / square.x / (zoom * 1.4)))
	return self

## Leans while the pointer is over `source`, usually the button around the picture.
func follow_pointer(source: Control, by := 9.0) -> CardPicture:
	degrees = by
	source.gui_input.connect(func(event: InputEvent) -> void:
		if event is InputEventMouseMotion:
			_hovered = true
			_aim = Vector2.ZERO if UiKit.still else ((get_global_transform().affine_inverse() * (event as InputEventMouse).global_position) / size * 2.0 - Vector2.ONE).clampf(-1, 1)
			set_process(true))
	source.mouse_exited.connect(func() -> void:
		_hovered = false
		_aim = Vector2.ZERO
		set_process(true))
	return self

func _process(delta: float) -> void:
	var k := 1.0 - exp(-delta * (18.0 if _hovered else 7.0))
	_pointer = _pointer.lerp(_aim, k)
	_over = lerpf(_over, 1.0 if _hovered else 0.0, k)
	if not _hovered and _over < 0.004:
		_over = 0.0
		_pointer = Vector2.ZERO
		set_process(false)
	set_instance_shader_parameter(&"pointer", _pointer)
	set_instance_shader_parameter(&"lean", _pointer * deg_to_rad(degrees))
	set_instance_shader_parameter(&"glare", _over)
	set_instance_shader_parameter(&"hover", _over)

func _fail() -> void:
	set_instance_shader_parameter(&"blank", 1.0)
	set_instance_shader_parameter(&"ready", 1.0)
	_name = UiKit.label(face.name, &"Name", true)
	_name.horizontal_alignment = HORIZONTAL_ALIGNMENT_CENTER
	_name.vertical_alignment = VERTICAL_ALIGNMENT_CENTER
	_name.add_theme_font_size_override(&"font_size", 12)
	_name.set_anchors_and_offsets_preset(PRESET_FULL_RECT, PRESET_MODE_MINSIZE, 8)
	add_child(_name)

func _set_width(v: float) -> void:
	card_width = v
	_fit()
func _set_shadow(v: float) -> void:
	shadow = v
	set_instance_shader_parameter(&"shadow", v)
func _set_chosen(v: bool) -> void:
	chosen = v
	set_instance_shader_parameter(&"chosen", 1.0 if v else 0.0)

func _fit() -> void:
	if _crop: return
	if card_width > 0: custom_minimum_size = Vector2(card_width, roundf(card_width * 1.4))
	elif size.x > 0: custom_minimum_size = Vector2(0, roundf(size.x * 1.4))

func _notification(what: int) -> void:
	if what == NOTIFICATION_RESIZED:
		_fit()
		set_instance_shader_parameter(&"size", size)
		_sharpen()

func _draw() -> void:
	set_instance_shader_parameter(&"size", size)
	var pad := 0.0 if _crop else PAD
	draw_mesh(_mesh(), _picture if _picture else preload("res://ui/shapes/white.tres"), Transform2D(0, size + Vector2.ONE * PAD * 2.0, 0, -Vector2.ONE * PAD))
	if face == null:
		var icon := UiKit.icon("lens", roundi(size.x * 0.38))
		draw_texture_rect(preload("res://ui/shapes/white.tres"), Rect2(), false)
		if icon and pad > 0: _emblem(icon)

## The lens on a card back is a child, because this node's material paints cards only.
func _emblem(icon: Texture2D) -> void:
	if get_node_or_null(^"Emblem"): return
	var mark := TextureRect.new()
	mark.name = "Emblem"
	mark.texture = icon
	mark.modulate = UiKit.color(&"gold")
	mark.mouse_filter = MOUSE_FILTER_IGNORE
	mark.stretch_mode = TextureRect.STRETCH_KEEP_CENTERED
	mark.set_anchors_preset(PRESET_FULL_RECT)
	add_child.call_deferred(mark)

## A unit square of 6 x 6 cells, so that a leaning picture shows no seam.
static func _mesh() -> ArrayMesh:
	if _grid: return _grid
	const N := 6
	var points := PackedVector2Array()
	var indices := PackedInt32Array()
	for y in N + 1: for x in N + 1: points.append(Vector2(x, y) / N)
	for y in N: for x in N:
		var i := y * (N + 1) + x
		indices.append_array([i, i + 1, i + N + 2, i, i + N + 2, i + N + 1])
	var arrays := []
	arrays.resize(Mesh.ARRAY_MAX)
	arrays[Mesh.ARRAY_VERTEX] = points
	arrays[Mesh.ARRAY_TEX_UV] = points
	arrays[Mesh.ARRAY_INDEX] = indices
	_grid = ArrayMesh.new()
	_grid.add_surface_from_arrays(Mesh.PRIMITIVE_TRIANGLES, arrays)
	return _grid
