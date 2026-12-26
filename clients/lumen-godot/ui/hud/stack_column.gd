# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name StackColumn
extends Control
## Spells and abilities that wait, the next one on top. Entries glide to their places.

signal hovered(key: String)
signal opened(item: UiTypes.StackItem)

const ENTRY := preload("res://ui/hud/stack_entry.tscn")
var _order: Array[String] = []
var _waiting := false
var _entries: Dictionary[String, StackEntry] = {}

func show_items(items: Array[UiTypes.StackItem]) -> void:
	for key: String in _entries.keys():
		if items.any(func(i: UiTypes.StackItem) -> bool: return i.key == key): continue
		var gone := _entries[key]
		_entries.erase(key)
		gone.resolve()
	_order.clear()
	for i in items.size():
		var item := items[i]
		var fresh := item.key not in _entries
		_order.append(item.key)
		if fresh:
			var e := ENTRY.instantiate() as StackEntry
			_entries[item.key] = e
			add_child(e)
			e.modulate.a = 0.0
			e.set_meta(&"fresh", true)
			e.minimum_size_changed.connect(_later)
			e.pressed.connect(func() -> void: opened.emit(e.item))
			for on: Array in [[e.mouse_entered, item.key], [e.mouse_exited, ""], [e.focus_entered, item.key], [e.focus_exited, ""]]: (on[0] as Signal).connect(hovered.emit.bind(on[1]))
		var entry := _entries[item.key]
		entry.fill(item, i == 0)
		entry.size.x = size.x
		# Later entries lie below.
		move_child(entry, 0)
	_later()

func _later() -> void:
	if _waiting: return
	_waiting = true
	_arrange.call_deferred()

func _arrange() -> void:
	_waiting = false
	var y := 0.0
	for i in _order.size():
		var entry := _entries[_order[i]]
		var height := entry.get_combined_minimum_size().y
		entry.size = Vector2(size.x, height)
		entry.glide(Vector2(0, y - (3.2 if i else 0.0)), i, entry.get_meta(&"fresh"))
		entry.set_meta(&"fresh", false)
		y += height - (3.2 if i else 0.0)
	custom_minimum_size.y = y

func _notification(what: int) -> void:
	if what != NOTIFICATION_RESIZED: return
	for entry: StackEntry in _entries.values(): entry.fit()
	_later()
