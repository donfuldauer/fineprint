# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Card
extends CardNode
## A card of the table. One body serves the printed card and the compact tile, and morphs between
## them. Shaders draw the face, the sleeve and the light around it.

## Halo colors and how strong they are. A playable card glows in its own colors.
const HALOS := {
	"target": [Color("#1fd8ff"), 1.0], "selected": [Color("#ffb01f"), 0.95], "attacking": [Color("#ff3a1f"), 1.35],
	"blocking": [Color("#3a7bff"), 1.4], "source": [Color("#c78bff"), 1.1], "danger": [Color("#ff1f4a"), 1.35],
}
const HALO_KIND := {"none": 0, "playable": 1, "target": 2, "selected": 3, "attacking": 4, "blocking": 5, "source": 6, "danger": 7}

@export var fronts: Dictionary[String, ShaderMaterial] = {}
@export var sleeves: Dictionary[String, ShaderMaterial] = {}
@export var card_mesh: Mesh
@export var token_mesh: Mesh
@export_group("Motion")
@export var morph_seconds := 0.36
## Height of a flying tile, and of the hop between card and tile.
@export var flying_height := 0.3
@export var hop := 0.16
## Tilt toward the pointer, in radians.
@export var tilt := Vector2(0.24, 0.27)

# Set as soon as the scene is made, so that a card can be dressed before it enters the tree.
var _inner: Node3D
var _front: MeshInstance3D
var _back: MeshInstance3D
var _aura: MeshInstance3D
var _badge: Node3D
var _badge_number: Label3D
var _body: StaticBody3D
var _card_shape: CollisionShape3D
var _tile_shape: CollisionShape3D

static var _serial := 0

var _cards: CardFactory
## Shader values by name. Written only when they change.
var _values: Dictionary[StringName, Variant] = {}
var _style := ""
var _sleeve := ""
var _mode := "card"
var _morph := 0.0
var _hover := 0.0
var _pointer := Vector2.INF
var _held := Vector3.ZERO
var _halo := 0.0
var _halo_color := Vector3.ONE
var _tap := 0.0
var _marks: Array[Vector4] = [Vector4.ZERO, Vector4.ZERO, Vector4.ZERO]
var _age := 0.0
var _phase := 0.0
## Follows CardFactory.edition.
var _edition := -1
var _ticket := 0
var _printing := 0
## What the printed tile shows. The game may change a status in place.
var _tile_key := []

func _init() -> void:
	_phase = fmod(_serial * 0.6180339, 1)
	_serial += 1

func _notification(what: int) -> void:
	if what != NOTIFICATION_SCENE_INSTANTIATED: return
	_inner = $Inner
	_front = $Inner/Front
	_back = $Inner/Back
	_aura = $Inner/Aura
	_badge = $Inner/Badge
	_badge_number = $Inner/Badge/Number
	_body = $Hit
	_card_shape = $Hit/CardShape
	_tile_shape = $Hit/TileShape
	if Engine.is_editor_hint(): return
	_cards = CardFactory.main
	_aura.material_override = _aura.material_override.duplicate()
	_body.set_meta(&"card", self)
	_paint(&"seed", _phase)
	set_sleeve("gilded")
	_show_mode(true)

## Forgets the last use. The pool calls it.
func reset() -> void:
	face = null
	status = CardStatus.new()
	_ticket += 1
	_printing += 1
	_mode = "card"
	_morph = 0
	_hover = 0
	_pointer = Vector2.INF
	_held = Vector3.ZERO
	_halo = 0
	_tap = 0
	_age = 0
	_marks = [Vector4.ZERO, Vector4.ZERO, Vector4.ZERO]
	transform = Transform3D.IDENTITY
	visible = true
	for texture: StringName in [&"art_map", &"depth_map", &"cells_map", &"ink_map", &"tile_map"]: _paint(texture, null)
	_paint(&"printed", Vector2.ZERO)
	set_dissolve(0)
	set_flash(0)
	set_sleeve("gilded")
	_show_mode(true)
	_badge.visible = false

func hit_body() -> CollisionObject3D:
	return _body

# --- what it shows

## Shader values that follow from a face and its illustration.
static func face_parameters(of_face: CardFace, art: CardArt) -> Array[Array]:
	var hues := CardPalette.bands(of_face)
	var colors := PackedVector3Array()
	for i in 3:
		var c := CardPalette.shared().metal[hues[mini(i, hues.size() - 1)]].srgb_to_linear()
		colors.append(Vector3(c.r, c.g, c.b))
	var values: Array[Array] = [
		[&"hues", float(hues.size())], [&"tints", colors], [&"token", float(of_face.token)], [&"land", float("LAND" in of_face.types)], [&"foil", float(of_face.foil)],
		[&"relief_map", CardFactory.relief(of_face)],
	]
	if art != null: values.append_array([[&"art_map", art.picture], [&"depth_map", art.depth], [&"cells_map", art.cells], [&"cells_generic", art.generic_cells]])
	return values

func set_face(new_face: CardFace) -> void:
	# A table gets every face again with every moment.
	if new_face != null and face != null and CardFactory.same(face, new_face): return
	face = new_face.duplicate() if new_face != null else null
	_dress()

func _dress() -> void:
	_ticket += 1
	if face == null: return
	var style := face.style if face.style in fronts else "standard"
	if style != _style:
		_style = style
		_front.material_override = _own(fronts[style])
	var mesh := token_mesh if face.token else card_mesh
	_front.mesh = mesh
	_back.mesh = mesh
	var art := _cards.art_now(face)
	for pair in face_parameters(face, art): _paint(pair[0], pair[1])
	_print()
	if art != null and (style != "glass" or not art.generic_cells): return
	var ticket := _ticket
	art = await _cards.art(face)
	if ticket != _ticket: return
	for pair in face_parameters(face, art): _paint(pair[0], pair[1])
	if style != "glass" or not art.generic_cells: return
	await art.cut_glass()
	if ticket == _ticket: for pair in face_parameters(face, art): _paint(pair[0], pair[1])

## Asks for the printed layers that the current shape needs.
func _print() -> void:
	_printing += 1
	if face == null: return
	if _mode == "card" or _morph < 0.98: _print_ink(_printing)
	if _mode == "tile" or _morph > 0.02: _print_tile(_printing)

func _print_ink(ticket: int) -> void:
	var made := await _cards.ink(face)
	if ticket != _printing: return
	_paint(&"ink_map", made)
	_paint(&"printed", Vector2(1, (_values.get(&"printed", Vector2.ZERO) as Vector2).y))

func _print_tile(ticket: int) -> void:
	_tile_key = CardFactory.tile_key(face, status).duplicate(true)
	var made := await _cards.tile(face, status)
	if ticket != _printing: return
	_paint(&"tile_map", made)
	_paint(&"printed", Vector2((_values.get(&"printed", Vector2.ZERO) as Vector2).x, 1))

func set_sleeve(sleeve: String) -> void:
	if sleeve not in sleeves: sleeve = "gilded"
	if sleeve == _sleeve: return
	_sleeve = sleeve
	_back.material_override = _own(sleeves[sleeve])

## A copy of a material for this card, with everything the card has set so far.
func _own(material: ShaderMaterial) -> ShaderMaterial:
	var copy: ShaderMaterial = material.duplicate()
	for name in _values: copy.set_shader_parameter(name, _values[name])
	return copy

func _paint(name: StringName, value: Variant) -> void:
	if name in _values and is_same(_values[name], value): return
	_values[name] = value
	for mesh: MeshInstance3D in [_front, _back, _aura]:
		if mesh.material_override != null: (mesh.material_override as ShaderMaterial).set_shader_parameter(name, value)

func set_mode(mode: String, instant := false) -> void:
	var changed := mode != _mode
	_mode = mode
	if instant: _morph = 1.0 if mode == "tile" else 0.0
	_show_mode(instant)
	if changed and face != null: _print()

func _show_mode(instant: bool) -> void:
	_card_shape.disabled = _mode == "tile"
	_tile_shape.disabled = _mode != "tile"
	if instant: _shape()

func set_status(new_status: CardStatus) -> void:
	status = new_status
	if face != null and _mode == "tile" and CardFactory.tile_key(face, status) != _tile_key: _print()

func set_pointer(at: Vector2) -> void:
	_pointer = at.clampf(-1, 1)

func clear_pointer() -> void:
	_pointer = Vector2.INF

func set_dissolve(amount: float, color := Color.WHITE) -> void:
	_paint(&"dissolve", clampf(amount, 0, 1))
	if color != Color.WHITE: _paint(&"burn_color", _light(color))
	var shadow := GeometryInstance3D.SHADOW_CASTING_SETTING_ON if amount < 0.4 else GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
	_front.cast_shadow = shadow
	_back.cast_shadow = shadow

func set_flash(amount: float, color := Color.WHITE) -> void:
	var c := _light(color)
	_paint(&"flash", Vector4(c.x, c.y, c.z, clampf(amount, 0, 1) * (0.35 if _cards.reduced_motion else 1.0)))

static func _light(color: Color) -> Vector3:
	var c := color.srgb_to_linear()
	return Vector3(c.r, c.g, c.b)

# --- motion

## Frame-rate independent approach.
static func _ease(from: float, to: float, speed: float, delta: float) -> float:
	var next := lerpf(to, from, exp(-speed * delta))
	return to if absf(next - to) < 0.0005 else next

func _shape() -> float:
	var m := smoothstep(0, 1, _morph)
	_paint(&"morph", m)
	_paint(&"half_size", Vector2(0.5, 0.7 - 0.2 * m))
	_paint(&"thickness", 1 + m * (0.25 if face != null and "LAND" in face.types else 0.9))
	return m

func _process(delta: float) -> void:
	var fresh := _age < 0.05
	_age += delta
	if _edition != _cards.edition:
		_edition = _cards.edition
		_paint(&"depth_steps", _cards.depth_steps)
		_print()
	var t := _cards.time
	var still := _cards.reduced_motion
	var goal := 1.0 if _mode == "tile" else 0.0
	if _morph != goal:
		_morph = move_toward(_morph, goal, delta / morph_seconds)
		if _morph == 1:
			_paint(&"ink_map", null)
			_paint(&"printed", Vector2(0, (_values.get(&"printed", Vector2.ZERO) as Vector2).y))
	var m := _shape()
	_show_marks(m, 1e4 if fresh else 7.0, delta)

	# Height, bob and tilt.
	var flying := m if "FLYING" in status.keywords else 0.0
	_hover = _ease(_hover, flying * flying_height, 1e4 if fresh else 5.0, delta)
	var bob := 0.0 if still else sin(t * 1.6 + _phase * 20) * 0.035 * _hover / flying_height
	var lift := _hover + bob + sin(_morph * PI) * hop
	_inner.position.z = lift
	_paint(&"hover", lift + 0.02)
	var held := _pointer.is_finite()
	_held.x = _ease(_held.x, _pointer.x if held else 0.0, 11, delta)
	_held.y = _ease(_held.y, _pointer.y if held else 0.0, 11, delta)
	_held.z = _ease(_held.z, 1.0 if held else 0.0, 9, delta)
	_paint(&"pointer", _held)
	var lean := (1 - 0.45 * m) * (0.3 if still else 1.0) * _held.z
	var sway := 0.0 if still else 1 - m
	_inner.rotation = Vector3(
		-_held.y * tilt.x * lean + sin(t * 0.8 + _phase * 13) * 0.014 * sway + bob * 0.5,
		_held.x * tilt.y * lean + sin(t * 0.63 + _phase * 7) * 0.018 * sway + (0.0 if still or _hover < 0.01 else sin(t * 1.1 + _phase * 9) * 0.035 * flying), 0)
	_show_halo(delta)
	_show_side()

func _show_marks(m: float, speed: float, delta: float) -> void:
	_tap = _ease(_tap, 1.0 if status.tapped else 0.0, speed, delta)
	_paint(&"tap", _tap)
	if m == 0: return
	var has := func(word: String) -> float: return 1.0 if word in status.keywords else 0.0
	var toughness := maxi(1, face.toughness) if face != null else 1
	var goals: Array[Vector4] = [
		Vector4(has.call("DEATHTOUCH"), has.call("LIFELINK"), has.call("INDESTRUCTIBLE"), maxf(has.call("HEXPROOF"), has.call("SHROUD"))),
		Vector4(2.0 if "DOUBLE_STRIKE" in status.keywords else has.call("FIRST_STRIKE"), has.call("TRAMPLE"), has.call("HASTE"), has.call("MENACE")),
		Vector4(float(status.summoning_sick), clampf(float(status.damage) / toughness, 0.3, 1) if status.damage > 0 else 0.0, 0, has.call("VIGILANCE")),
	]
	for i in 3:
		if _marks[i] != goals[i]:
			var next := goals[i] + (_marks[i] - goals[i]) * exp(-speed * delta)
			_marks[i] = goals[i] if next.distance_squared_to(goals[i]) < 1e-6 else next
		_paint([&"state_a", &"state_b", &"state_c"][i], _marks[i])

func _show_halo(delta: float) -> void:
	var halo := status.halo
	if halo != "none":
		var one := Vector3.ONE
		var two := Vector3.ONE
		if halo == "playable":
			var hues := CardPalette.bands(face) if face != null else PackedStringArray(["C"])
			one = _level(hues[0], 1)
			two = _level(hues[-1], 1)
		else:
			one = _balance(HALOS[halo][0], HALOS[halo][1])
			two = one
		_halo_color = one
		_paint(&"halo_b", Vector4(two.x, two.y, two.z, 1))
		_paint(&"halo_kind", float(HALO_KIND[halo]))
	_halo = _ease(_halo, 0.0 if halo == "none" else 1.0, 14, delta)
	_paint(&"halo_a", Vector4(_halo_color.x, _halo_color.y, _halo_color.z, _halo))
	_paint(&"halo_tint", Vector4(_halo_color.x, _halo_color.y, _halo_color.z, _halo * 0.75))

## White reads as sunlight, or its halo would only look overexposed.
static func _level(hue: String, power: float) -> Vector3:
	return _balance(Color("#ffd27a") if hue == "W" else CardPalette.shared().mana[hue], power)

## Pale hues carry more light, so level them: a halo colors the edge and never fogs the card.
static func _balance(color: Color, power: float) -> Vector3:
	var c := _light(color)
	return c * power / (0.7 + 0.9 * c.dot(Vector3(0.21, 0.72, 0.07)))

## Only the side that faces the camera is drawn.
func _show_side() -> void:
	var camera := get_viewport().get_camera_3d()
	if camera == null: return
	var above := _inner.to_local(camera.global_position).z >= 0
	_front.visible = above and face != null and not status.face_down
	_back.visible = not _front.visible
	var turn := 0.0 if above else PI
	_back.rotation.y = turn
	_aura.rotation.y = turn
	_aura.position.z = (-0.026 if above else 0.026) * float(_values[&"thickness"])
	_aura.visible = float(_values.get(&"dissolve", 0.0)) < 0.8
	_badge.visible = status.badge > 0
	if _badge.visible:
		_badge_number.text = str(status.badge)
		_badge_number.font_size = 40 if status.badge > 99 else 54 if status.badge > 9 else 68
		_badge.position = Vector3(0, (_values[&"half_size"] as Vector2).y + 0.06, (0.045 * float(_values[&"thickness"]) + 0.02) * (1 if above else -1))
		_badge.rotation.y = turn
