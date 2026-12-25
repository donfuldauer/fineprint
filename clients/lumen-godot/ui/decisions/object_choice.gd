# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name ObjectChoice
extends ChoicePanel
## A choice of cards or permanents, as rows on the dock or as large cards in a sheet.

var sel: Selection
var numbered := false
var _keys: Array[String] = []
var _nodes: Array[Control] = []
var _box: Container

## `sub` is func(id: int) -> String, or empty.
func objects(label: String, sub := Callable()) -> void:
	_keys = keys_of(sel.items)
	var named := names(_keys)
	_box = list(label) if layout == "dock" else card_box(label)
	for i in _keys.size():
		var o := option(named[_keys[i]], _press.bind(i), _keys[i])
		if sub.is_valid(): o.sub = sub.call(sel.items[i])
		var node: Control = row(o) if layout == "dock" else card(o)
		_box.add_child(node)
		_nodes.append(node)
	if layout == "wide" and _keys.size() > 14: search("Find a card", "Find a card", _nodes, _keys.map(func(k: String) -> String: return named[k]))
	watch(func() -> void: for i in _nodes.size(): _nodes[i].call(&"mark", sel.order(i), numbered))

## Cards side by side, as large as the window allows.
func card_box(label: String) -> Container:
	var margin := MarginContainer.new()
	for side: Array in [["left", 8], ["top", 22], ["right", 8], ["bottom", 10]]: margin.add_theme_constant_override("margin_" + side[0], side[1])
	var box := HFlowContainer.new()
	box.alignment = FlowContainer.ALIGNMENT_CENTER
	box.accessibility_name = label
	margin.add_child(box)
	body.add_child(margin)
	return box

func _fit() -> void:
	super()
	if layout != "wide" or _box == null: return
	var room := get_viewport_rect().size
	var gap := Vector2(13, 16)
	var n := mini(maxi(_box.get_child_count(), 1), 8)
	var width := maxf(minf(minf(200.0, (room.x - 80.0) / n - 13.0), room.y * 0.42), 118.0)
	if UiKit.phone(self):
		width = (room.x - 64.0) / 3.0
		gap = Vector2(9, 14)
	elif UiKit.low(self):
		width = maxf(minf((room.x - 80.0) / n - 10.0, room.y * 0.38), 90.0)
		gap = Vector2(10, 10)
	_box.add_theme_constant_override(&"h_separation", int(gap.x))
	_box.add_theme_constant_override(&"v_separation", int(gap.y))
	for node: PickCard in _box.get_children(): node.set_width(floorf(width))

func _press(i: int) -> void:
	var did := sel.toggle(i)
	if did == "full": return fail(span(sel.low, sel.high) + ". Put one back first.")
	UiKit.sfx("card.lift" if did == "added" else "ui.toggle", {"gain": 0.6})
	refresh()

func _on_pick(key: String) -> bool:
	var i := _keys.find(key)
	if i < 0 or _nodes.is_empty(): return false
	_press(i)
	return true

func _halos() -> Dictionary:
	var out := {}
	for i in _nodes.size(): out[_keys[i]] = "selected" if sel.order(i) else "target"
	return out

func badges() -> Dictionary:
	var out := {}
	if numbered: for n in sel.chosen.size(): out[_keys[sel.chosen[n]]] = n + 1
	return out
