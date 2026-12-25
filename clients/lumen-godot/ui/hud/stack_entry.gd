# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name StackEntry
extends UiButton
## One spell or ability on the stack.

var item: UiTypes.StackItem
var _next: Variant = null
var _move_tween: Tween

func fill(next_item: UiTypes.StackItem, next: bool, small: bool) -> void:
	var first := item == null
	item = next_item
	(%By as Label).text = ("Next · " if next else "") + item.controller
	(%Title as Label).text = item.title
	(%To as Label).text = "→ " + ", ".join(item.targets)
	(%To as Label).visible = not item.targets.is_empty() and not small
	accessibility_name = "%s, %s of %s%s" % [item.title, item.kind, item.controller, ", targets " + ", ".join(item.targets) if item.targets else ""]
	if first:
		(%Kind as UiIcon).symbol = item.kind
		var art := %Art as Control
		if small: art.custom_minimum_size = Vector2(41, 41)
		least = Vector2(0, 46 if small else 65.6)
		if small: (%Title as Label).add_theme_font_size_override(&"font_size", 13)
		if item.face: art.add_child(CardPicture.new(item.face).crop(art.custom_minimum_size, 1.24, 0.25))
		else: art.add_child(UiIcon.new(item.kind, 24, UiKit.color(&"gold")))
		var rim := Panel.new()
		rim.theme_type_variation = &"RimThumb"
		rim.mouse_filter = MOUSE_FILTER_IGNORE
		art.add_child(rim)
	if _next != next:
		_next = next
		theme_type_variation = StringName(("StackMine" if item.mine else "StackTheirs") + ("Next" if next else ""))
		_tint()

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
