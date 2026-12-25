# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name SearchField
extends PanelContainer
## A line of text with an icon. The frame lights up while it has the focus.

signal typed(text: String)
signal submitted

## Icon in front. "" for none.
@export var symbol := "search"
var text: String:
	get: return (%Edit as LineEdit).text
	set(v): (%Edit as LineEdit).text = v

func setup(label: String, placeholder: String) -> SearchField:
	(%Edit as LineEdit).accessibility_name = label
	(%Edit as LineEdit).placeholder_text = placeholder
	return self

func _ready() -> void:
	var icon: UiIcon = $Row/Icon
	icon.symbol = symbol
	icon.visible = symbol != ""
	var edit := %Edit as LineEdit
	edit.text_changed.connect(typed.emit)
	edit.text_submitted.connect(func(_t: String) -> void: submitted.emit())
	edit.focus_entered.connect(func() -> void: theme_type_variation = &"FieldBoxOn")
	edit.focus_exited.connect(func() -> void: theme_type_variation = &"FieldBox")
