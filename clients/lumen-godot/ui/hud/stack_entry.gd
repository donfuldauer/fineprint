# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name StackEntry
extends UiButton
## One spell or ability on the stack.

const ART := Vector2(59, 56)

var item: UiTypes.StackItem
var _next: Variant = null
var _move_tween: Tween

func fill(next_item: UiTypes.StackItem, next: bool) -> void:
	var first := item == null
	item = next_item
	(%By as Label).text = ("Next · " if next else "") + item.controller
	(%Title as Label).text = item.title
	(%To as Label).text = "→  " + ", ".join(item.targets)
	UiKit.write(%Say, item.text, 13)
	(%Say as Control).tooltip_text = item.text
	accessibility_name = "%s, %s of %s%s%s" % [item.title, item.kind, item.controller, ": " + item.text if item.text else "", ", targets " + ", ".join(item.targets) if item.targets else ""]
	if first:
		(%Kind as UiIcon).symbol = item.kind
		var art := %Art as Control
		if item.face: art.add_child(CardPicture.new(item.face).crop(ART, 1.24, 0.25))
		else: art.add_child(UiIcon.new(item.kind, 24, UiKit.color(&"gold")))
		var rim := Panel.new()
		rim.theme_type_variation = &"RimThumb"
		rim.mouse_filter = MOUSE_FILTER_IGNORE
		art.add_child(rim)
	if _next != next:
		_next = next
		theme_type_variation = StringName(("StackMine" if item.mine else "StackTheirs") + ("Next" if next else ""))
		_tint()
	fit()

## The window decides the size, and can change while the entry waits.
func fit() -> void:
	var phone := UiKit.phone(self)
	var small := phone or UiKit.low(self)
	var art := Vector2(38.4, 38.4) if phone else Vector2(43.2, 41.6) if small else ART
	(%Art as Control).custom_minimum_size = art
	for child in %Art.get_children(): if child is CardPicture: (child as CardPicture).crop(art, 1.24, 0.25)
	least = Vector2(0, 46.4 if phone else 48.0 if small else 65.6)
	($Row as BoxContainer).add_theme_constant_override(&"separation", 8 if small else 11)
	if phone: (%Title as Label).add_theme_font_size_override(&"font_size", 13)
	else: (%Title as Label).remove_theme_font_size_override(&"font_size")
	(%Say as Control).visible = item.text != "" and not small
	(%To as Label).visible = not item.targets.is_empty() and not small

## Warms the left part with the color of the card.
func _tint() -> void:
	var tone := Color("#17131b").lerp(UiKit.hue(item.face.colors if item.face else PackedStringArray()), 0.3)
	for state: String in ["normal", "hover", "pressed", "hover_pressed"]:
		remove_theme_stylebox_override(state)
		var box := get_theme_stylebox(state).duplicate() as PlateBox
		var layers := box.layers.duplicate()
		for i in layers.size():
			var g := layers[i].texture as GradientTexture2D
			if g == null or g.gradient.get_point_count() != 3: continue
			layers[i] = layers[i].duplicate()
			g = g.duplicate()
			g.gradient = g.gradient.duplicate()
			g.gradient.set_color(0, tone if state == "normal" else tone.lightened(0.08))
			layers[i].texture = g
		box.layers = layers
		add_theme_stylebox_override(state, box)

func glide(to: Vector2, depth: int, fresh: bool) -> void:
	pivot_offset_ratio = Vector2(1, 0)
	var at := to + Vector2(minf(depth, 4) * 1.6, 0)
	var big := Vector2.ONE * (1.0 - minf(depth, 4) * 0.05)
	if _move_tween: _move_tween.kill()
	if _move_tween == null and not fresh and modulate.a == 1.0 and position == at and scale == big: return
	if UiKit.still:
		position = at
		scale = big
		modulate.a = 1.0
		return
	if fresh:
		position = at + Vector2(-144, 0)
		scale = Vector2.ONE * 1.25
		rotation = deg_to_rad(-4)
		modulate.a = 0.0
	_move_tween = create_tween().set_parallel().set_trans(Tween.TRANS_EXPO).set_ease(Tween.EASE_OUT)
	var time := 0.5 if fresh else 0.4
	_move_tween.tween_property(self, ^"position", at, time)
	_move_tween.tween_property(self, ^"scale", big, time)
	_move_tween.tween_property(self, ^"rotation", 0.0, time)
	_move_tween.tween_property(self, ^"modulate:a", 1.0, time)

## Flares up and goes.
func resolve() -> void:
	mouse_filter = MOUSE_FILTER_IGNORE
	focus_mode = FOCUS_NONE
	if UiKit.still: return queue_free()
	if _move_tween: _move_tween.kill()
	var t := create_tween().set_parallel()
	t.tween_property(self, ^"scale", scale * 1.12, 0.3)
	t.tween_property(self, ^"modulate", Color(2.4, 2.4, 2.4, 0), 0.3)
	t.chain().tween_callback(queue_free)
