# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
@tool
extends HBoxContainer

@export var number := 1
@export var title := ""
## "{G}" and friends become symbols.
@export_multiline var text := ""

func _ready() -> void:
	(%Number as Label).text = str(number)
	(%Title as Label).text = title
	if Engine.is_editor_hint(): (%Text as RichTextLabel).text = text
	else: UiKit.write(%Text, text, 18)
