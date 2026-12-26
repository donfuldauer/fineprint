# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name FitScroll
extends ScrollContainer
## Scrolling content that is as tall as it needs to be, up to `most`.

@export var most := 480.0: set = _set_most

func _set_most(v: float) -> void:
	most = v
	_fit()

func _ready() -> void:
	for child in get_children(): if child is Control: (child as Control).minimum_size_changed.connect(_fit)
	_fit()

func _fit() -> void:
	for child in get_children():
		if child is Control: custom_minimum_size.y = minf((child as Control).get_combined_minimum_size().y, most)
