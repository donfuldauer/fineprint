# This Source Code Form is subject to the terms of the Mozilla Public License, v. 2.0.
# If a copy of the MPL was not distributed with this file, You can obtain one at
# https://mozilla.org/MPL/2.0/.
class_name LoadingScreen
extends ColorRect
## Covers the window until the game is ready, or tells why it cannot start.

@onready var _step: Label = %Step
@onready var _title: Label = %Title

func _ready() -> void: _fit()

func _notification(what: int) -> void: if what == NOTIFICATION_RESIZED and is_node_ready(): _fit()

func _fit() -> void:
	(material as ShaderMaterial).set_shader_parameter(&"room", size)
	var failed := not (%Ring as Control).visible
	_title.add_theme_font_size_override(&"font_size", roundi(clampf(size.x * (0.05 if failed else 0.08), 24.0 if failed else 35.2, 41.6 if failed else 73.6)))

func tell(step: String) -> void: _step.text = step

func fail(title: String, detail: String) -> void:
	(%Ring as Control).hide()
	_title.text = title
	_title.add_theme_font_override(&"font", preload("res://ui/fonts/title_bold.tres"))
	_step.text = detail
	_fit()

func leave() -> void:
	mouse_filter = MOUSE_FILTER_IGNORE
	var fade := create_tween()
	fade.tween_property(self, ^"modulate:a", 0.0, 0.9).set_trans(Tween.TRANS_SINE)
	fade.tween_callback(queue_free)
