# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name FileRow
extends UiButton
## Picks a file from the device.

signal picked(path: String)

@export var title := ""
@export var hint := ""
@export var filters := PackedStringArray()
var path := ""

func _ready() -> void:
	super()
	(%Title as Label).text = title
	(%Hint as Label).text = hint
	accessibility_name = title
	accessibility_description = hint
	pressed.connect(_ask)

func _ask() -> void:
	var dialog := FileDialog.new()
	dialog.use_native_dialog = true
	dialog.access = FileDialog.ACCESS_FILESYSTEM
	dialog.file_mode = FileDialog.FILE_MODE_OPEN_FILE
	dialog.filters = filters
	dialog.title = title
	add_child(dialog)
	dialog.file_selected.connect(func(p: String) -> void:
		path = p
		(%Hint as Label).text = p.get_file()
		accessibility_description = p.get_file()
		picked.emit(p))
	dialog.visibility_changed.connect(func() -> void: if not dialog.visible: dialog.queue_free.call_deferred())
	dialog.popup_centered_ratio(0.7)
