# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name AskSheet
extends UiSheet
## A question before something that cannot be undone.

static func ask(host: Control, title: String, text: String, yes: String, run: Callable, danger := false) -> AskSheet:
	var sheet := (load("res://ui/sheets/ask.tscn") as PackedScene).instantiate() as AskSheet
	(sheet.get_node(^"%Title") as Label).text = title
	(sheet.get_node(^"%Text") as Label).text = text
	var button := sheet.get_node(^"%Yes") as UiButton
	button.text = yes
	button.accessibility_name = yes
	button.accessibility_description = text
	if danger: button.theme_type_variation = &"DangerButton"
	button.pressed.connect(func() -> void:
		sheet.dismiss()
		run.call())
	(sheet.get_node(^"%No") as UiButton).pressed.connect(sheet.dismiss)
	sheet.open(host)
	return sheet
