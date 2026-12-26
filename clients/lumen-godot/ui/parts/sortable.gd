# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name Sortable
extends RefCounted
## Ordering by drag or keys across one or more lanes. Nodes are moved, never rebuilt, so the focus
## and the pictures survive. `lanes` is the state.

signal changed

## One list of items for each lane.
var lanes: Array[Array] = []
var _boxes: Array[Container] = []
## Item to control.
var _nodes: Dictionary = {}
var _vertical := false
var _held: Variant = null
var _from := Vector2.ZERO
var _grip := Vector2.ZERO
var _live := false

func _init(boxes: Array[Container], items: Array[Array], nodes: Dictionary, vertical: bool) -> void:
	_boxes = boxes
	lanes = items
	_nodes = nodes
	_vertical = vertical
	for item: Variant in nodes:
		var n: Control = nodes[item]
		n.focus_mode = Control.FOCUS_ALL
		n.gui_input.connect(_input.bind(item))
	_place()

func where(item: Variant) -> Vector2i:
	for lane in lanes.size():
		var at := lanes[lane].find(item)
		if at >= 0: return Vector2i(lane, at)
	return Vector2i.ZERO

func move(item: Variant, lane: int, at: int, quiet := false) -> void:
	var from := where(item)
	lanes[from.x].remove_at(from.y)
	lanes[lane].insert(clampi(at, 0, lanes[lane].size()), item)
	var node: Control = _nodes[item]
	var focused := node.get_viewport().gui_get_focus_owner() if node.is_inside_tree() else null
	_place()
	if focused and focused.is_inside_tree() and not focused.has_focus(): focused.grab_focus()
	if not quiet or from != Vector2i(lane, at): changed.emit()

func step(item: Variant, by: int) -> void:
	var at := where(item)
	if at.y + by >= 0 and at.y + by < lanes[at.x].size(): move(item, at.x, at.y + by)

func hop(item: Variant, by: int) -> void:
	var lane := where(item).x + by
	if lane >= 0 and lane < lanes.size(): move(item, lane, lanes[lane].size())

func _place() -> void:
	for lane in lanes.size():
		for i in lanes[lane].size():
			var n: Control = _nodes[lanes[lane][i]]
			if n.get_parent() != _boxes[lane]:
				if n.get_parent(): n.get_parent().remove_child(n)
				_boxes[lane].add_child(n)
			if n.get_index() != i: _boxes[lane].move_child(n, i)

func _input(event: InputEvent, item: Variant) -> void:
	var n: Control = _nodes[item]
	if event is InputEventMouseButton and (event as InputEventMouseButton).button_index == MOUSE_BUTTON_LEFT:
		if event.is_pressed():
			_held = item
			_live = false
			_from = (event as InputEventMouse).global_position
			_grip = (event as InputEventMouse).global_position - n.global_position
		elif _held != null: _drop(n)
		n.accept_event()
	elif event is InputEventMouseMotion and _held == item: _drag((event as InputEventMouse).global_position, n, item)
	else:
		for way: Array in [[&"ui_up", -1, false], [&"ui_down", 1, false], [&"ui_left", -1, true], [&"ui_right", 1, true]]:
			if not event.is_action_pressed(way[0], true): continue
			if way[2] != _vertical: step(item, way[1])
			elif not _vertical and lanes.size() > 1: hop(item, way[1])
			else: continue
			n.accept_event()

func _drag(at: Vector2, n: Control, item: Variant) -> void:
	if not _live and at.distance_to(_from) < 7.0: return
	_live = true
	n.z_index = 5
	var lane := 0
	var nearest := INF
	for i in _boxes.size():
		var box := _boxes[i].get_global_rect()
		var away := at.distance_to(at.clamp(box.position, box.end))
		if away < nearest:
			nearest = away
			lane = i
	var others := lanes[lane].filter(func(x: Variant) -> bool: return x != item)
	var to := others.size()
	for i in others.size():
		var r: Rect2 = (_nodes[others[i]] as Control).get_global_rect()
		if at.y < r.get_center().y if _vertical else at.y < r.end.y and at.x < r.get_center().x:
			to = i
			break
	if where(item) != Vector2i(lane, to): move(item, lane, to, true)
	n.offset_transform_enabled = true
	n.offset_transform_position = Vector2(0.0 if _vertical else at.x - _grip.x - n.global_position.x, at.y - _grip.y - n.global_position.y)
	n.offset_transform_rotation = 0.0 if _vertical or UiKit.still else deg_to_rad(2)

func _drop(n: Control) -> void:
	_held = null
	_live = false
	n.z_index = 0
	n.offset_transform_position = Vector2.ZERO
	n.offset_transform_rotation = 0.0
