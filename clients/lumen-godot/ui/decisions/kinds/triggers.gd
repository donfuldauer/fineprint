# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
extends ChoicePanel
## The order in which triggers that happened together go on the stack.

var _sort: Sortable
var _box: VBoxContainer

func _layout() -> String: return "wide"

func _build() -> void:
	title("Order your triggers")
	note("The first goes on the stack first. The last one resolves first.")
	_box = list("Triggers")
	_box.size_flags_horizontal = SIZE_SHRINK_CENTER
	_box.add_theme_constant_override(&"separation", 10)
	var nodes: Dictionary = {}
	for i: int in payload.triggers.size():
		var n := (preload("res://ui/decisions/trigger_row.tscn").instantiate() as TriggerRow).fill(payload.triggers[i])
		(n.get_node(^"%Up") as UiButton).pressed.connect(func() -> void: _sort.step(i, -1))
		(n.get_node(^"%Down") as UiButton).pressed.connect(func() -> void: _sort.step(i, 1))
		nodes[i] = n
	_sort = Sortable.new([_box], [range(payload.triggers.size())], nodes, true)
	_sort.changed.connect(func() -> void:
		UiKit.sfx("ui.toggle")
		refresh())
	watch(func() -> void: for at in _sort.lanes[0].size(): (nodes[_sort.lanes[0][at]] as TriggerRow).place(at, _sort.lanes[0].size()))

func _fit() -> void:
	super()
	_box.custom_minimum_size.x = minf(588.0, get_viewport_rect().size.x - 52.0)

func _main() -> Dictionary: return {"text": "Confirm order", "ready": true}
func _submit() -> void: submit({"orderTriggers": {"order": _sort.lanes[0].duplicate()}})
