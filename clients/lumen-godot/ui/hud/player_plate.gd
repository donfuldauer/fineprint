# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name PlayerPlate
extends Container
## One player at the edge of the table. Built once and then updated, so that numbers can roll.

signal pressed
signal zone_pressed(zone: String)

## Mana and counters are drawn with these.
const GEM := preload("res://ui/hud/gem.tscn")
const TAG := preload("res://ui/hud/tag.tscn")
const ZONES: Dictionary[String, String] = {"hand": "Cards in hand", "library": "Library", "graveyard": "Graveyard", "exile": "Exile", "command": "Command zone"}

@export var face_size := 94.4: set = _set_face_size
var home := false: set = _set_home
## A small plate shows fewer zones.
var crowded := false: set = _set_crowded
var seat: UiTypes.SeatState

var _shown: Variant = null
var _signature := ""
var _roll: Tween

func _ready() -> void:
	(%Face as UiButton).pressed.connect(pressed.emit)
	for zone in ZONES: if zone != "hand": _count(zone).pressed.connect(zone_pressed.emit.bind(zone))
	(%Pic as ArtPicture).portrait()
	(%Pic as ArtPicture).shade = ArtPicture.Shade.PORTRAIT

func _count(zone: String) -> UiButton: return get_node("%" + zone.capitalize())

func update(s: UiTypes.SeatState) -> void:
	# The seat may be the same object with new numbers, so its content decides.
	var signature := str([s.name, s.avatar, s.mine, s.human, s.life, s.hand, s.library, s.graveyard, s.exile, s.command, s.mana, s.counters, s.marks, s.active, s.priority, s.lost, s.halo])
	seat = s
	if signature == _signature: return
	_signature = signature
	accessibility_name = s.name
	(%Name as Label).text = s.name
	(%Bot as Control).visible = not s.human
	(%Face as UiButton).named("%s, %d life%s" % [s.name, s.life, ", out of the game" if s.lost else ", taking their turn" if s.active else ""])
	if (%Pic as ArtPicture).slug != s.avatar: (%Pic as ArtPicture).slug = s.avatar
	(%Pic as ArtPicture).grade = Vector2(0.0, 0.6) if s.lost else Vector2.ONE
	modulate = Color(0.65, 0.65, 0.65) if s.lost else Color.WHITE
	_paint_counts(s)
	_paint_ring(s)
	UiKit.clear(%Mana)
	for m in s.mana: if m.amount > 0:
		var gem := GEM.instantiate()
		(gem.get_node(^"%Symbol") as TextureRect).texture = UiKit.symbol(m.color, 20, self)
		(gem.get_node(^"%Glow") as Control).modulate = UiKit.hue([m.color])
		(gem.get_node(^"%Amount") as Label).text = str(m.amount)
		(gem.get_node(^"%Amount") as Label).visible = m.amount > 1
		(gem as Control).accessibility_name = "%d mana %s" % [m.amount, UiKit.symbol_name(m.color)]
		if m.get("restricted", false):
			gem.add_child(UiKit.label("restricted", &"TagText"))
			(gem as Control).accessibility_name += ", restricted"
			(gem as Control).tooltip_text = "Pays for certain things only"
			(gem as Control).mouse_filter = MOUSE_FILTER_PASS
		%Mana.add_child(gem)
	UiKit.clear(%Marks)
	for kind: String in s.counters: if s.counters[kind] > 0:
		var tag := TAG.instantiate()
		(tag.get_node(^"%Text") as Label).text = "%s %d" % [UiKit.words(kind), s.counters[kind]]
		%Marks.add_child(tag)
	for text in s.marks:
		var tag := TAG.instantiate()
		(tag.get_node(^"%Text") as Label).text = text
		%Marks.add_child(tag)
	# Several marks take more lines instead of a wide plate.
	(%Marks as Control).custom_minimum_size.x = 210.0 if %Marks.get_child_count() > 2 else 0.0
	(%Marks as Control).visible = %Marks.get_child_count() > 0
	_set_life(s.life)
	queue_sort()

func _paint_counts(s: UiTypes.SeatState) -> void:
	for zone in ZONES:
		var node := _count(zone)
		var n: int = s.get(zone)
		if node.text != str(n):
			if node.text and not UiKit.still: _bump(node)
			node.text = str(n)
		node.named(UiKit.plural(n, "card") + " in hand" if zone == "hand" else "%s, %s" % [ZONES[zone], UiKit.plural(n, "card")])
		node.tooltip_text = ZONES[zone]
		node.modulate.a = 0.5 if n == 0 else 1.0
	_count("command").visible = s.command > 0
	_count("exile").visible = s.exile > 0 or s.mine
	_count("library").visible = not crowded
	fit()

## A phone shows the hand itself, so its number would only take room.
func fit() -> void:
	_count("hand").visible = not (home and is_inside_tree() and UiKit.phone(self))
	if crowded and is_inside_tree() and UiKit.phone(self): for zone: String in ["graveyard", "exile", "command"]: _count(zone).hide()

func _paint_ring(s: UiTypes.SeatState) -> void:
	var ring := %Ring as Control
	ring.set_instance_shader_parameter(&"mine", 1.0 if home else 0.0)
	ring.set_instance_shader_parameter(&"active", 1.0 if s.active else 0.0)
	ring.set_instance_shader_parameter(&"priority", 1.0 if s.priority else 0.0)
	ring.set_instance_shader_parameter(&"mark", maxi(0, ["", "target", "selected", "danger"].find(s.halo)))
	ring.set_instance_shader_parameter(&"moving", 0.0 if UiKit.still else 1.0)
	(%Crest as Control).theme_type_variation = &"CrestLit" if s.active else &"Crest"
	var low := s.life <= 5 and not s.lost
	(%Life as Control).theme_type_variation = StringName(("LifeLow" if low else "Life") + ("Mine" if home else "Theirs"))

func _bump(node: Control) -> void:
	node.offset_transform_enabled = true
	var t := node.create_tween().set_trans(Tween.TRANS_BACK).set_ease(Tween.EASE_OUT)
	t.tween_property(node, ^"offset_transform_scale", Vector2.ONE * 1.35, 0.13)
	t.tween_property(node, ^"offset_transform_scale", Vector2.ONE, 0.32)

func _set_life(next: int) -> void:
	var text := %LifeText as Label
	var before: Variant = _shown
	_shown = next
	if _roll: _roll.kill()
	if before == null or before == next or UiKit.still: text.text = str(next)
	_fit_life(next)
	if before == null or before == next: return
	var gain: bool = next > before
	var delta := UiKit.label(("+" if gain else "−") + str(absi(next - before)), &"Gain" if gain else &"Loss")
	%Face.add_child(delta)
	var at := Vector2((%Face as Control).size.x * 0.5 - delta.get_combined_minimum_size().x * 0.5, (%Face as Control).size.y * 0.2)
	delta.position = at
	delta.pivot_offset_ratio = Vector2(0.5, 0.5)
	var float_up := delta.create_tween()
	if UiKit.still: float_up.tween_interval(1.2)
	else:
		delta.scale = Vector2.ONE * 0.5
		delta.modulate.a = 0.0
		float_up.set_parallel()
		float_up.tween_property(delta, ^"position:y", at.y - 62.0, 1.3).set_trans(Tween.TRANS_EXPO).set_ease(Tween.EASE_OUT)
		float_up.tween_property(delta, ^"modulate:a", 1.0, 0.2)
		float_up.tween_property(delta, ^"scale", Vector2.ONE * 1.15, 0.3)
		float_up.tween_property(delta, ^"modulate:a", 0.0, 0.7).set_delay(0.6)
	float_up.chain().tween_callback(delta.queue_free)
	if UiKit.still: return
	var span := minf(0.7, 0.18 + absi(next - before) * 0.06)
	_roll = create_tween().set_trans(Tween.TRANS_CUBIC).set_ease(Tween.EASE_OUT)
	_roll.tween_method(func(v: float) -> void: text.text = str(roundi(v)), float(before), float(next), span)
	text.add_theme_color_override(&"font_color", Color("#c9ffcb") if gain else Color("#ffb3a1"))
	var life := %Life as Control
	life.offset_transform_enabled = true
	life.offset_transform_pivot_ratio = Vector2(0.5, 0.5)
	var jolt := life.create_tween()
	jolt.tween_property(life, ^"offset_transform_scale", Vector2.ONE * (1.45 if gain else 1.35), 0.12)
	if not gain: for x: float in [-9.0, 7.0, -4.0, 0.0]: jolt.tween_property(life, ^"offset_transform_position:x", x, 0.08)
	jolt.tween_property(life, ^"offset_transform_scale", Vector2.ONE, 0.25).set_trans(Tween.TRANS_BACK).set_ease(Tween.EASE_OUT)
	jolt.tween_callback(text.remove_theme_color_override.bind(&"font_color"))
	if not gain:
		var hurt := func(v: float) -> void: (%Pic as Control).set_instance_shader_parameter(&"hurt", v)
		var flash := create_tween()
		flash.tween_method(hurt, 0.0, 1.0, 0.12)
		flash.tween_method(hurt, 1.0, 0.0, 0.48)

func _fit_life(value: int) -> void:
	var font := face_size * (0.314 if home else 0.32)
	(%LifeText as Label).add_theme_font_size_override(&"font_size", roundi(font * (0.76 if str(value).length() > 2 else 1.0)))

func _set_face_size(v: float) -> void:
	if face_size == v: return
	face_size = v
	if seat: _fit_life(seat.life)
	queue_sort()
	update_minimum_size()
func _set_home(v: bool) -> void:
	if home == v: return
	home = v
	_signature = ""
func _set_crowded(v: bool) -> void:
	if crowded == v: return
	crowded = v
	_signature = ""
	(%Name as Control).theme_type_variation = &"SmallPlateName" if v else &"PlateName"
	for zone in ZONES: _count(zone).add_theme_font_size_override(&"font_size", 12 if v else 14)

## Middle of the portrait, in viewport units.
func center() -> Vector2: return (%Face as Control).get_global_rect().get_center()

func _get_minimum_size() -> Vector2:
	if not has_node(^"%Side"): return Vector2.ZERO
	var side := (%Side as Control).get_combined_minimum_size()
	return Vector2(face_size - 10.0 + side.x, maxf(face_size, side.y))

func _notification(what: int) -> void:
	if what != NOTIFICATION_SORT_CHILDREN: return
	var side := (%Side as Control).get_combined_minimum_size()
	fit_child_in_rect(%Face, Rect2(0, (size.y - face_size) * 0.5, face_size, face_size))
	fit_child_in_rect(%Side, Rect2(face_size - 10.0, (size.y - side.y) * 0.5, side.x, side.y))
	var mana := %Mana as Control
	mana.size = mana.get_combined_minimum_size()
	mana.position = Vector2(face_size + 11.0, (size.y - side.y) * 0.5 - mana.size.y - 5.0 if home else (size.y + side.y) * 0.5 + 5.0)
