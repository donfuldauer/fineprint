# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name UiSheet
extends Control
## A sheet over everything else. It keeps the focus inside, closes with Escape or a click beside it,
## and gives the focus back.

signal closed

## Stays until `dismiss`.
@export var sticky := false
## Starts at the first control even for a mouse user. Otherwise keys start there on first use.
@export var focus_target: NodePath

var _before: Control
var _silenced: Dictionary[Control, int] = {}
var _done := false

func open(host: Control) -> void:
	_before = host.get_viewport().gui_get_focus_owner() if host.is_inside_tree() else null
	for child in host.get_children():
		var other := child as Control
		if other:
			_silenced[other] = other.focus_behavior_recursive
			other.focus_behavior_recursive = Control.FOCUS_BEHAVIOR_DISABLED
	set_anchors_preset(PRESET_FULL_RECT)
	host.add_child(self)
	UiKit.sfx("ui.open")
	if not UiKit.still:
		modulate.a = 0.0
		create_tween().tween_property(self, ^"modulate:a", 1.0, 0.3)
	_focus.call_deferred()

func _focus() -> void:
	if not is_inside_tree(): return
	if get_viewport().gui_get_focus_owner(): get_viewport().gui_release_focus()
	var target := get_node_or_null(focus_target) as Control
	if target: target.grab_focus()
	else: UiKit.focus_first(self)

func _gui_input(event: InputEvent) -> void:
	if event is InputEventMouseButton and event.is_pressed() and (event as InputEventMouseButton).button_index == MOUSE_BUTTON_LEFT and not sticky:
		accept_event()
		UiKit.sfx("ui.back")
		dismiss()

func _unhandled_input(event: InputEvent) -> void:
	if not (event is InputEventKey or event is InputEventJoypadButton or event is InputEventJoypadMotion): return
	if event.is_action_pressed(&"ui_cancel") and not sticky:
		UiKit.sfx("ui.back")
		dismiss()
	elif not get_viewport().gui_get_focus_owner() and (event.is_action_pressed(&"ui_focus_next") or event.is_action_pressed(&"ui_down") or event.is_action_pressed(&"ui_accept")): _focus()
	# Keys belong to the sheet while it is open, not to the table behind it.
	if is_inside_tree(): get_viewport().set_input_as_handled()

func dismiss() -> void:
	if _done: return
	_done = true
	for other in _silenced: if is_instance_valid(other): other.focus_behavior_recursive = _silenced[other]
	get_parent().remove_child(self)
	if is_instance_valid(_before) and _before.is_visible_in_tree() and UiKit.by_keyboard: _before.grab_focus()
	closed.emit()
	queue_free()
