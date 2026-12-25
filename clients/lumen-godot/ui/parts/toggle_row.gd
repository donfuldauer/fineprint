# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name ToggleRow
extends UiButton
## A setting that is on or off, with a line of help.

@export var title := "": set = _set_title
@export var hint := "": set = _set_hint

func _ready() -> void:
	super()
	_set_title(title)
	_set_hint(hint)
	toggled.connect(func(on: bool) -> void: (%Switch as UiSwitch).on = on)
	(%Switch as UiSwitch).on = button_pressed

func setup(title_: String, hint_: String, on: bool, change: Callable) -> ToggleRow:
	title = title_
	hint = hint_
	button_pressed = on
	toggled.connect(change)
	return self

func _set_title(v: String) -> void:
	title = v
	accessibility_name = v
	if is_node_ready() or has_node(^"%Title"): (%Title as Label).text = v
func _set_hint(v: String) -> void:
	hint = v
	accessibility_description = v
	if has_node(^"%Hint"):
		(%Hint as Label).text = v
		(%Hint as Label).visible = v != ""
