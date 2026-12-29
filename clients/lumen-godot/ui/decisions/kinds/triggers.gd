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
	note("They resolve from top to bottom. Drag a row, or use the arrows.")
	_box = list("Triggers")
	_box.size_flags_horizontal = SIZE_SHRINK_CENTER
	_box.add_theme_constant_override(&"separation", 10)
	var nodes: Dictionary = {}
	var infos: Array = payload.triggers.map(trigger)
	var lines := infos.map(func(info: UiTypes.TriggerInfo) -> String: return info.line())
	for i in infos.size():
		# Equal ones get a number, so that they stay distinct.
		if lines.count(lines[i]) > 1: infos[i].name += " · %d" % (lines.slice(0, i + 1).count(lines[i]))
		var n := (preload("res://ui/decisions/trigger_row.tscn").instantiate() as TriggerRow).fill(infos[i])
		(n.get_node(^"%Up") as UiButton).pressed.connect(func() -> void: _sort.step(i, -1))
		(n.get_node(^"%Down") as UiButton).pressed.connect(func() -> void: _sort.step(i, 1))
		nodes[i] = n
	# The engine puts the first of its order on the stack first, so its last one resolves first. The
	# rows show the resolving order, which is the other way round.
	var resolving := range(infos.size())
	resolving.reverse()
	_sort = Sortable.new([_box], [resolving], nodes, true)
	_sort.changed.connect(func() -> void:
		UiKit.sfx("ui.toggle")
		refresh())
	watch(func() -> void: for at in _sort.lanes[0].size(): (nodes[_sort.lanes[0][at]] as TriggerRow).place(at, _sort.lanes[0].size()))

func _fit() -> void:
	super()
	_box.custom_minimum_size.x = minf(588.0, get_viewport_rect().size.x - 52.0)

func _main() -> Dictionary: return {"text": "Confirm order", "ready": true}
func _submit() -> void:
	var order := _sort.lanes[0].duplicate()
	order.reverse()
	submit({"orderTriggers": {"order": order}})
