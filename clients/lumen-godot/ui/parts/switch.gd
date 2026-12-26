# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name UiSwitch
extends Control
## The moving part of a toggle row.

@export var on := false: set = _set_on
@export var track_off: StyleBox
@export var track_on: StyleBox
@export var knob_off: Texture2D
@export var knob_on: Texture2D

var _at := 0.0: set = _set_at

func _set_on(v: bool) -> void:
	if on == v: return
	on = v
	if not is_inside_tree() or UiKit.still or Engine.is_editor_hint(): _at = 1.0 if v else 0.0
	else: create_tween().set_trans(Tween.TRANS_BACK).set_ease(Tween.EASE_OUT).tween_property(self, ^"_at", 1.0 if v else 0.0, 0.3)
func _set_at(v: float) -> void:
	_at = v
	queue_redraw()
func _draw() -> void:
	var box := Rect2(Vector2.ZERO, size)
	if track_off: draw_style_box(track_off, box)
	if on and track_on: draw_style_box(track_on, box)
	var knob := knob_on if on else knob_off
	if knob: draw_texture_rect(knob, Rect2(Vector2(12.0 + _at * 22.4 - 20.0, size.y * 0.5 - 20.0), Vector2(40, 40)), false)
