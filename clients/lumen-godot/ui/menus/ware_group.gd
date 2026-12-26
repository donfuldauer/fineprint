# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name WareGroup
extends VBoxContainer
## A titled row of pictures, one of which is chosen.

@export var title := ""
@export var least_width := 104.0: set = _set_least
@export var most_width := 0.0

var _wares: Array[Ware] = []

func _ready() -> void:
	(%Title as Divider).text = title
	(%Grid as AutoGrid).accessibility_name = title
	resized.connect(_fit)
	_fit()

func fill(wares: Array[Ware], now: int, run: Callable) -> void:
	_wares = wares
	var buttons: Array[UiButton] = []
	buttons.assign(wares)
	for w in wares: %Grid.add_child(w)
	%Grid.add_child(Radio.new(buttons, now, func(i: int) -> void:
		_say(i)
		run.call(i)))
	_say(now)

func _say(i: int) -> void:
	var name_ := _wares[i].accessibility_name if i >= 0 and i < _wares.size() else ""
	var note := _wares[i].accessibility_description if name_ else ""
	(%Caption as Label).text = "%s. %s" % [name_, note] if note else name_

func _set_least(v: float) -> void:
	least_width = v
	if has_node(^"%Grid"): (%Grid as AutoGrid).least_width = v

func _fit() -> void:
	(%Grid as AutoGrid).least_width = least_width
	var side := int(maxf(0.0, (size.x - most_width) * 0.5)) if most_width > 0 else 0
	(%Pad as Control).add_theme_constant_override(&"margin_left", side)
	(%Pad as Control).add_theme_constant_override(&"margin_right", side)
