# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
class_name Divider
extends HBoxContainer
## Two engraved lines around a word, or around a small gem.

@export var text := "": set = _set_text

func _ready() -> void: _set_text(text)

func _set_text(v: String) -> void:
	text = v
	if not has_node(^"%Text"): return
	(%Text as Label).text = v
	(%Text as Label).visible = v != ""
	(%Gem as Control).visible = v == ""
