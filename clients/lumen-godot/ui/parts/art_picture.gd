# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name ArtPicture
extends Control
## A cropped illustration, by slug or as a texture. Fills its rectangle like a CSS cover image.

enum Shade { NONE, TEXT, PORTRAIT }

## Slug of an illustration in shared/art.
@export var slug := "": set = _set_slug
@export var texture: Texture2D: set = _set_texture
## Point of the picture that stays in view.
@export var focus := Vector2(0.5, 0.26): set = _set_focus
@export var zoom := 1.0: set = _set_zoom
## Corner radius. Half the size makes a circle.
@export var radius := 4.0: set = _set_radius
@export var shade := Shade.NONE: set = _set_shade
## Saturation and brightness.
@export var grade := Vector2.ONE: set = _set_grade
@export var hue := Color(0.79, 0.82, 0.86): set = _set_hue
var lean := Vector2.ZERO: set = _set_lean
## Shifts the picture inside its frame, as a part of its size.
var drift := Vector2.ZERO: set = _set_drift

func _init() -> void:
	mouse_filter = MOUSE_FILTER_IGNORE
	material = preload("res://ui/materials/art_picture.tres")

## The round portrait of a player: closer on the face.
func portrait() -> ArtPicture:
	focus = Vector2(0.5, 0.3)
	zoom = 1.25
	radius = 9999
	return self

## The front of a deck: its illustration, or a detail of its leading card.
func show_front(deck: UiTypes.DeckListing, card: CardFace = null) -> void:
	slug = deck.hero if deck else ""
	if texture or card == null or not UiKit.portrait.is_valid(): return
	var painted: Texture2D = await UiKit.portrait.call(card, 640)
	if painted == null or slug != (deck.hero if deck else ""): return
	focus = Vector2(0.5, 0.21)
	zoom = 1.3
	texture = painted

func _set_slug(v: String) -> void:
	slug = v
	if v: texture = UiKit.art.call(v) if UiKit.art.is_valid() else null
	else: texture = null
func _set_texture(v: Texture2D) -> void:
	texture = v
	_place()
	queue_redraw()
func _set_focus(v: Vector2) -> void: focus = v; _place()
func _set_zoom(v: float) -> void: zoom = v; _place()
func _set_radius(v: float) -> void: radius = v; _place()
func _set_drift(v: Vector2) -> void: drift = v; _place()
func _set_shade(v: Shade) -> void: shade = v; set_instance_shader_parameter(&"shade", float(v))
func _set_grade(v: Vector2) -> void: grade = v; set_instance_shader_parameter(&"grade", v)
func _set_hue(v: Color) -> void: hue = v; set_instance_shader_parameter(&"hue", v)
func _set_lean(v: Vector2) -> void: lean = v; set_instance_shader_parameter(&"lean", v)

func _place() -> void:
	set_instance_shader_parameter(&"size", size)
	set_instance_shader_parameter(&"radius", minf(radius, minf(size.x, size.y) * 0.5))
	set_instance_shader_parameter(&"has_art", 1.0 if texture else 0.0)
	if texture == null or size.x <= 0 or size.y <= 0: return
	var art := texture.get_size()
	var shown := size / (maxf(size.x / art.x, size.y / art.y) * zoom) / art
	var at := (Vector2.ONE - shown) * focus - drift * shown
	set_instance_shader_parameter(&"region", Vector4(at.x, at.y, shown.x, shown.y))

func _notification(what: int) -> void:
	if what == NOTIFICATION_RESIZED or what == NOTIFICATION_READY: _place()

func _draw() -> void: draw_texture_rect(texture if texture else preload("res://ui/shapes/white.tres"), Rect2(Vector2.ZERO, size), false)
