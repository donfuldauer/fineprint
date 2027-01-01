# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name CardPeek
extends Node
## Shows the card of a row beside the row while the pointer rests on it. Add it to the page.

const WAIT := 0.14
var _box: CardPicture
var _over: Control
var _timer := Timer.new()

func _init() -> void:
	_timer.one_shot = true
	add_child(_timer)
	_timer.timeout.connect(_open)

func watch(row: Control, face: CardFace) -> void:
	if face == null: return
	row.set_meta(&"peek", face)
	row.mouse_entered.connect(_enter.bind(row))
	row.mouse_exited.connect(_leave.bind(row))
	row.tree_exiting.connect(_leave.bind(row))

func _enter(row: Control) -> void:
	if UiKit.touch or get_viewport().gui_is_dragging(): return
	_over = row
	if _box: _open()
	else: _timer.start(WAIT)

func _leave(row: Control) -> void:
	if _over != row: return
	_over = null
	# The next row takes the card over.
	(func() -> void: if _over == null: close()).call_deferred()

func close() -> void:
	_over = null
	_timer.stop()
	if _box: _box.queue_free()
	_box = null

func _open() -> void:
	if _box: _box.queue_free()
	_box = null
	if _over == null or not _over.is_inside_tree() or get_viewport().gui_is_dragging(): return
	var page := get_parent() as Control
	var room := page.size
	var width := floorf(minf(minf(320.0, room.x * 0.4), (room.y - 24.0) / 1.4))
	_box = CardPicture.new(_over.get_meta(&"peek"), width)
	_box.z_index = 40
	page.add_child(_box)
	var at := page.get_global_transform().affine_inverse() * _over.get_global_rect()
	var left := at.position.x - width - 16.0
	_box.size = Vector2(width, roundf(width * 1.4))
	_box.position = Vector2(left if left > 8.0 else minf(at.end.x + 16.0, room.x - width - 8.0),
		clampf(at.get_center().y - width * 0.7, 12.0, maxf(12.0, room.y - width * 1.4 - 12.0)))

func _notification(what: int) -> void: if what == NOTIFICATION_DRAG_BEGIN: close()
